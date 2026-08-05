//! InfluxDB line protocol, imaging blob strategy, and the feature-gated
//! `influxdb` storage backend.
//!
//! # Transport
//!
//! Numeric measurements are rendered as line protocol and handed to a
//! [`LineSink`]. This crate deliberately ships **no HTTP client** so the
//! workspace keeps a small, host-portable dependency set: the default sink
//! ([`StubHttpSink`]) formats the exact `POST {url}/api/v2/write?org=..&bucket=..`
//! request body and logs it through `tracing` instead of sending it. Swapping in
//! a real client (`reqwest`, `ureq`, ...) only requires implementing
//! [`LineSink`] and passing it to [`InfluxBackend::with_sink`].
//!
//! # Imaging data
//!
//! Ultrasound/NIR frames are not numeric, so they follow the documented
//! "blob + reference" strategy: the postcard payload is written to a local file
//! by [`BlobStore`] and a `imaging` line-protocol point records the path, size
//! and dimensions (see [`imaging_reference_line`]).

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tpt_biosig_core::raw::BiometricPacket;

use crate::storage::{imaging_dimensions, modality_name};

/// Errors from line-protocol transmission or blob storage.
#[derive(Debug)]
#[non_exhaustive]
pub enum InfluxError {
    /// Blob file I/O failed.
    Io(String),
    /// The sink could not deliver the payload.
    Transport(String),
}

impl fmt::Display for InfluxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InfluxError::Io(m) => write!(f, "influx blob i/o error: {m}"),
            InfluxError::Transport(m) => write!(f, "influx transport error: {m}"),
        }
    }
}

impl std::error::Error for InfluxError {}

impl From<io::Error> for InfluxError {
    fn from(e: io::Error) -> Self {
        InfluxError::Io(e.to_string())
    }
}

/// Escape a tag key/value per the line-protocol rules (`,`, `=`, space).
pub fn escape_tag(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            ',' | '=' | ' ' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

/// Escape a string field value (`"` and `\`).
pub fn escape_field_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

/// Render a packet as an InfluxDB line-protocol line, e.g.
/// `ppg,device=dev01 red=123,ir=456 <timestamp_ns>`. Returns `None` for imaging
/// frames (binary; handled by [`imaging_reference_line`]).
pub fn to_line_protocol(p: &BiometricPacket, device: &str, timestamp_ns: i64) -> Option<String> {
    let device = escape_tag(device);
    match p {
        BiometricPacket::Ppg(s) => Some(format!(
            "ppg,device={} red={},ir={} {}",
            device, s.red, s.ir, timestamp_ns
        )),
        BiometricPacket::Imu(s) => Some(format!(
            "imu,device={} ax={},ay={},az={},gx={},gy={},gz={} {}",
            device, s.ax, s.ay, s.az, s.gx, s.gy, s.gz, timestamp_ns
        )),
        BiometricPacket::Impedance(s) => Some(format!(
            "impedance,device={},pair={}-{} freq_hz={},magnitude={},phase_deg={} {}",
            device,
            s.electrode_pair.0,
            s.electrode_pair.1,
            s.freq_hz,
            s.magnitude,
            s.phase_deg,
            timestamp_ns
        )),
        BiometricPacket::Pupil(s) => Some(format!(
            "pupil,device={} centroid_x={},centroid_y={},radius={} {}",
            device, s.centroid_x, s.centroid_y, s.radius, timestamp_ns
        )),
        // Imaging frames are stored as binary blobs, not line protocol.
        BiometricPacket::Ultrasound(_) | BiometricPacket::Nir(_) => None,
    }
}

/// Line-protocol point referencing an imaging blob stored on local disk.
///
/// `imaging,device=dev01,modality=nir path="...",size_bytes=1024i,width=32i,height=32i,samples=1024i <ts>`
pub fn imaging_reference_line(
    p: &BiometricPacket,
    device: &str,
    timestamp_ns: i64,
    blob_path: &Path,
    size_bytes: usize,
) -> String {
    let (width, height, samples) = imaging_dimensions(p).unwrap_or((None, None, 0));
    let mut fields = format!(
        "path=\"{}\",size_bytes={}i,samples={}i",
        escape_field_string(&blob_path.display().to_string()),
        size_bytes,
        samples
    );
    if let Some(w) = width {
        fields.push_str(&format!(",width={w}i"));
    }
    if let Some(h) = height {
        fields.push_str(&format!(",height={h}i"));
    }
    format!(
        "imaging,device={},modality={} {} {}",
        escape_tag(device),
        escape_tag(modality_name(p)),
        fields,
        timestamp_ns
    )
}

/// An accumulating batch of line-protocol points.
#[derive(Debug, Default, Clone)]
pub struct LineBatch {
    lines: Vec<String>,
}

impl LineBatch {
    /// Create an empty batch.
    pub fn new() -> Self {
        Self::default()
    }

    /// Append one line.
    pub fn push(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }

    /// Number of buffered points.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Whether the batch is empty.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Newline-joined request body.
    pub fn payload(&self) -> String {
        self.lines.join("\n")
    }

    /// Drop all buffered points.
    pub fn clear(&mut self) {
        self.lines.clear();
    }

    /// Buffered lines.
    pub fn lines(&self) -> &[String] {
        &self.lines
    }
}

/// Destination for rendered line protocol.
pub trait LineSink {
    /// Deliver a newline-separated batch of points.
    fn write_lines(&mut self, payload: &str) -> Result<(), InfluxError>;

    /// Flush any buffering inside the sink.
    fn flush(&mut self) -> Result<(), InfluxError> {
        Ok(())
    }

    /// Number of points delivered so far.
    fn delivered(&self) -> usize;
}

/// Sink that formats the write request but does not perform network I/O.
///
/// The rendered request line and body are logged at `debug` level. Replace this
/// with an HTTP-backed [`LineSink`] to talk to a real InfluxDB instance.
#[derive(Debug, Clone)]
pub struct StubHttpSink {
    url: String,
    org: Option<String>,
    bucket: Option<String>,
    delivered: usize,
}

impl StubHttpSink {
    /// Create a stub sink targeting `url`.
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            org: None,
            bucket: None,
            delivered: 0,
        }
    }

    /// Set the target organisation.
    pub fn with_org(mut self, org: impl Into<String>) -> Self {
        self.org = Some(org.into());
        self
    }

    /// Set the target bucket.
    pub fn with_bucket(mut self, bucket: impl Into<String>) -> Self {
        self.bucket = Some(bucket.into());
        self
    }

    /// The `POST` URL that a real client would use.
    pub fn write_url(&self) -> String {
        format!(
            "{}/api/v2/write?org={}&bucket={}&precision=ns",
            self.url.trim_end_matches('/'),
            self.org.as_deref().unwrap_or("tpt"),
            self.bucket.as_deref().unwrap_or("biosig")
        )
    }
}

impl LineSink for StubHttpSink {
    fn write_lines(&mut self, payload: &str) -> Result<(), InfluxError> {
        let points = payload.lines().filter(|l| !l.is_empty()).count();
        self.delivered += points;
        tracing::debug!(
            url = %self.write_url(),
            points,
            body = %payload,
            "influx write (stubbed transport)"
        );
        Ok(())
    }

    fn delivered(&self) -> usize {
        self.delivered
    }
}

/// Sink that keeps every payload in memory; used by tests.
#[derive(Debug, Clone, Default)]
pub struct MemorySink {
    lines: Arc<Mutex<Vec<String>>>,
}

impl MemorySink {
    /// Create an empty sink.
    pub fn new() -> Self {
        Self::default()
    }

    /// Shared handle to the captured lines.
    pub fn handle(&self) -> Arc<Mutex<Vec<String>>> {
        Arc::clone(&self.lines)
    }

    /// Snapshot of captured lines.
    pub fn lines(&self) -> Vec<String> {
        self.lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl LineSink for MemorySink {
    fn write_lines(&mut self, payload: &str) -> Result<(), InfluxError> {
        let mut guard = self.lines.lock().unwrap_or_else(|e| e.into_inner());
        for line in payload.lines().filter(|l| !l.is_empty()) {
            guard.push(line.to_string());
        }
        Ok(())
    }

    fn delivered(&self) -> usize {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

/// Local filesystem store for imaging payloads referenced from InfluxDB.
#[derive(Debug, Clone)]
pub struct BlobStore {
    root: PathBuf,
}

impl BlobStore {
    /// Create a store rooted at `root` (created lazily on first write).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Write `bytes` to `root/device_id/modality-<ts>.postcard` and return the path.
    pub fn store(
        &self,
        device_id: &str,
        modality: &str,
        timestamp_us: u64,
        bytes: &[u8],
    ) -> Result<PathBuf, InfluxError> {
        let safe_device: String = device_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let dir = self.root.join(safe_device);
        fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{modality}-{timestamp_us}.postcard"));
        fs::write(&path, bytes)?;
        Ok(path)
    }
}

#[cfg(feature = "influxdb")]
mod backend {
    use super::*;
    use crate::storage::{
        encode_packet, is_imaging, packet_timestamp, StorageBackend, StorageError, StoredPacket,
    };

    /// InfluxDB storage backend: line protocol for numeric modalities, local
    /// blob files plus reference points for imaging frames.
    ///
    /// Reads are not implemented: querying requires the InfluxDB HTTP query API
    /// which this build stubs out, so [`StorageBackend::query_range`] returns
    /// [`StorageError::Unsupported`].
    pub struct InfluxBackend {
        url: String,
        sink: Box<dyn LineSink + Send>,
        blobs: BlobStore,
        written: usize,
    }

    impl InfluxBackend {
        /// Create a backend posting to `url` through [`StubHttpSink`], storing
        /// imaging blobs under `./blobs`.
        pub fn new(url: String) -> Self {
            let sink = Box::new(StubHttpSink::new(url.clone()));
            Self {
                url,
                sink,
                blobs: BlobStore::new("blobs"),
                written: 0,
            }
        }

        /// Replace the line sink (e.g. with a real HTTP client or a test sink).
        pub fn with_sink(mut self, sink: Box<dyn LineSink + Send>) -> Self {
            self.sink = sink;
            self
        }

        /// Replace the imaging blob directory.
        pub fn with_blob_dir(mut self, dir: impl Into<PathBuf>) -> Self {
            self.blobs = BlobStore::new(dir);
            self
        }

        /// Configured base URL.
        pub fn url(&self) -> &str {
            &self.url
        }

        /// Blob store used for imaging frames.
        pub fn blobs(&self) -> &BlobStore {
            &self.blobs
        }

        /// Render the line(s) a packet would produce, storing imaging blobs as
        /// a side effect. Exposed for tests and dry runs.
        pub fn render(
            &self,
            device_id: &str,
            packet: &BiometricPacket,
        ) -> Result<String, StorageError> {
            let ts_us = packet_timestamp(packet);
            let ts_ns = ts_us.saturating_mul(1_000) as i64;
            if is_imaging(packet) {
                let bytes = encode_packet(packet)?;
                let path = self
                    .blobs
                    .store(device_id, modality_name(packet), ts_us, &bytes)
                    .map_err(|e| StorageError::Write(e.to_string()))?;
                Ok(imaging_reference_line(
                    packet,
                    device_id,
                    ts_ns,
                    &path,
                    bytes.len(),
                ))
            } else {
                to_line_protocol(packet, device_id, ts_ns).ok_or(StorageError::Unsupported(
                    "packet has no line-protocol representation",
                ))
            }
        }
    }

    impl StorageBackend for InfluxBackend {
        fn write_packet(
            &mut self,
            device_id: &str,
            packet: &BiometricPacket,
        ) -> Result<(), StorageError> {
            let line = self.render(device_id, packet)?;
            self.sink
                .write_lines(&line)
                .map_err(|e| StorageError::Write(e.to_string()))?;
            self.written += 1;
            Ok(())
        }

        fn query_range(
            &self,
            _device_id: Option<&str>,
            _from_us: u64,
            _to_us: u64,
        ) -> Result<Vec<StoredPacket>, StorageError> {
            Err(StorageError::Unsupported(
                "InfluxDB reads require the HTTP query API, which is stubbed in this build",
            ))
        }

        fn count(&self) -> usize {
            self.written
        }

        fn flush(&mut self) -> Result<(), StorageError> {
            self.sink
                .flush()
                .map_err(|e| StorageError::Write(e.to_string()))
        }

        fn name(&self) -> &'static str {
            "influxdb"
        }
    }
}

#[cfg(feature = "influxdb")]
pub use backend::InfluxBackend;

#[cfg(test)]
mod tests {
    use super::*;
    use tpt_biosig_core::raw::{NirImage, PpgRawSample};

    #[test]
    fn formats_ppg() {
        let p = BiometricPacket::Ppg(PpgRawSample::new(1, 2, 0));
        let line = to_line_protocol(&p, "dev01", 123456).unwrap();
        assert!(line.starts_with("ppg,device=dev01 red=1,ir=2 123456"));
    }

    #[test]
    fn escapes_tags() {
        assert_eq!(escape_tag("a b,c=d"), "a\\ b\\,c\\=d");
        assert_eq!(escape_field_string("say \"hi\""), "say \\\"hi\\\"");
    }

    #[test]
    fn imaging_has_no_line_protocol() {
        let img = BiometricPacket::Nir(NirImage {
            pixels: heapless::Vec::new(),
            width: 4,
            height: 4,
        });
        assert!(to_line_protocol(&img, "d", 1).is_none());
        let line = imaging_reference_line(&img, "d", 1_000, Path::new("blobs/d/nir-0.postcard"), 42);
        assert!(line.starts_with("imaging,device=d,modality=nir "));
        assert!(line.contains("size_bytes=42i"));
        assert!(line.contains("width=4i"));
        assert!(line.ends_with(" 1000"));
    }

    #[test]
    fn batch_and_memory_sink() {
        let mut batch = LineBatch::new();
        assert!(batch.is_empty());
        batch.push("a f=1 1");
        batch.push("b f=2 2");
        assert_eq!(batch.len(), 2);
        let mut sink = MemorySink::new();
        sink.write_lines(&batch.payload()).unwrap();
        assert_eq!(sink.lines().len(), 2);
        assert_eq!(sink.delivered(), 2);
        batch.clear();
        assert!(batch.is_empty());
    }

    #[test]
    fn stub_sink_builds_write_url() {
        let mut sink = StubHttpSink::new("http://localhost:8086/")
            .with_org("acme")
            .with_bucket("vitals");
        assert_eq!(
            sink.write_url(),
            "http://localhost:8086/api/v2/write?org=acme&bucket=vitals&precision=ns"
        );
        sink.write_lines("ppg,device=d red=1 1").unwrap();
        assert_eq!(sink.delivered(), 1);
    }

    #[test]
    fn blob_store_writes_file() {
        let root = std::env::temp_dir().join(format!("tpt-blobs-{}", std::process::id()));
        let store = BlobStore::new(&root);
        let path = store.store("dev 01", "nir", 42, &[1, 2, 3]).unwrap();
        assert!(path.exists());
        assert_eq!(fs::read(&path).unwrap(), vec![1, 2, 3]);
        let _ = fs::remove_dir_all(&root);
    }
}
