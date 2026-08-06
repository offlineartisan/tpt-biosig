//! Packet persistence primitives.
//!
//! # Why this mirrors the gateway
//!
//! The dashboard's DB layer is intentionally *the same contract* as
//! `tpt_biosig_gateway::storage::StorageBackend`: `write_packet(device_id,
//! packet)`, a `(device_id, from_us, to_us)` range query returning
//! [`StoredPacket`] records, plus `count` / `flush` / `name`.
//!
//! It is declared here rather than imported for two reasons:
//!
//! 1. **Build independence.** The default dashboard build (and therefore
//!    `cargo test -p tpt-biosig-dashboard`) must not depend on the gateway
//!    daemon's compile state or on its optional `rusqlite` tree. The gateway
//!    is an *optional* dependency, pulled in by the `gateway`, `sqlite` and
//!    `influxdb` features.
//! 2. **Session scoping.** The dashboard keys everything by session; it maps a
//!    session id onto the backend's `device_id` column, and layers session
//!    metadata (label, subject, modality set) on top — see [`crate::store`].
//!
//! When a DB feature is enabled, [`crate::gateway_backend::GatewayBackend`]
//! adapts a real gateway backend (SQLite / InfluxDB) to this trait, so no
//! storage code is duplicated for the persistent backends.

use std::fmt;

use tpt_biosig_core::raw::BiometricPacket;

/// Errors that can occur during persistence or query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageError {
    /// A write failed.
    Write(String),
    /// A query failed.
    Query(String),
    /// Postcard encode/decode failed.
    Codec(String),
    /// The backend is not reachable or not compiled in.
    Unavailable(String),
    /// The backend does not support the requested operation.
    Unsupported(String),
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StorageError::Write(m) => write!(f, "storage write failed: {m}"),
            StorageError::Query(m) => write!(f, "storage query failed: {m}"),
            StorageError::Codec(m) => write!(f, "packet codec failure: {m}"),
            StorageError::Unavailable(m) => write!(f, "storage backend unavailable: {m}"),
            StorageError::Unsupported(m) => write!(f, "operation unsupported: {m}"),
        }
    }
}

impl std::error::Error for StorageError {}

/// A packet as held by (and returned from) a backend.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredPacket {
    /// Device — or, dashboard-side, session — that produced the packet.
    pub device_id: String,
    /// Packet timestamp in microseconds (see [`packet_timestamp`]).
    pub timestamp_us: u64,
    /// The decoded packet itself.
    pub packet: BiometricPacket,
}

impl StoredPacket {
    /// Build a record, deriving the timestamp from the packet.
    #[must_use]
    pub fn new(device_id: impl Into<String>, packet: BiometricPacket) -> Self {
        let timestamp_us = packet_timestamp(&packet);
        Self {
            device_id: device_id.into(),
            timestamp_us,
            packet,
        }
    }

    /// Canonical modality tag of the wrapped packet.
    #[must_use]
    pub fn modality(&self) -> &'static str {
        modality_name(&self.packet)
    }
}

/// Abstraction over the time-series store used by the dashboard.
///
/// Mirrors `tpt_biosig_gateway::storage::StorageBackend`.
pub trait StorageBackend: Send {
    /// Persist one packet received from `device_id`.
    ///
    /// # Errors
    /// [`StorageError::Write`] or [`StorageError::Codec`].
    fn write_packet(
        &mut self,
        device_id: &str,
        packet: &BiometricPacket,
    ) -> Result<(), StorageError>;

    /// Return packets whose timestamp falls in `[from_us, to_us]`, optionally
    /// restricted to one `device_id`, ordered by ascending timestamp.
    ///
    /// # Errors
    /// [`StorageError::Query`] or [`StorageError::Codec`].
    fn query_range(
        &self,
        device_id: Option<&str>,
        from_us: u64,
        to_us: u64,
    ) -> Result<Vec<StoredPacket>, StorageError>;

    /// Total number of packets stored (diagnostics).
    fn count(&self) -> usize;

    /// Flush buffered writes. Defaults to a no-op.
    ///
    /// # Errors
    /// Backend specific.
    fn flush(&mut self) -> Result<(), StorageError> {
        Ok(())
    }

    /// Short backend name used in logs and `/api/health`.
    fn name(&self) -> &'static str;
}

/// Best-effort timestamp extraction across packet modalities.
///
/// Matches the gateway helper of the same name: impedance measurements carry
/// no clock (reported as `0`) and NIR frames report a packed
/// `width | height << 16` surrogate.
#[must_use]
pub fn packet_timestamp(p: &BiometricPacket) -> u64 {
    match p {
        BiometricPacket::Ppg(s) => s.timestamp_us,
        BiometricPacket::Imu(s) => s.timestamp_us,
        BiometricPacket::Pupil(s) => s.timestamp_us,
        BiometricPacket::Impedance(_) => 0,
        BiometricPacket::Ultrasound(s) => s.timestamp_us,
        BiometricPacket::Nir(s) => u64::from(s.width) | (u64::from(s.height) << 16),
    }
}

/// Canonical lowercase modality name for a packet.
///
/// These are the values accepted by the `?modality=` query parameter.
#[must_use]
pub fn modality_name(p: &BiometricPacket) -> &'static str {
    match p {
        BiometricPacket::Ppg(_) => "ppg",
        BiometricPacket::Imu(_) => "imu",
        BiometricPacket::Pupil(_) => "pupil",
        BiometricPacket::Impedance(_) => "impedance",
        BiometricPacket::Ultrasound(_) => "ultrasound",
        BiometricPacket::Nir(_) => "nir",
    }
}

/// Every modality name accepted by the REST API.
pub const MODALITIES: [&str; 6] = ["ppg", "imu", "pupil", "impedance", "ultrasound", "nir"];

/// Upper bound on a heap-side encoded packet.
///
/// [`tpt_biosig_link::MAX_PACKET_BYTES`] is the *transport* budget for a single
/// BLE/MQTT frame. Gateway- and dashboard-side, imaging payloads (a full
/// ultrasound I/Q frame or NIR image) legitimately exceed it, so the encoder
/// grows its buffer up to this limit.
pub const MAX_STORED_PACKET_BYTES: usize = 64 * 1024;

/// Postcard-encode a packet using [`tpt_biosig_link::encode`].
///
/// The scratch buffer starts at [`tpt_biosig_link::MAX_PACKET_BYTES`] and grows
/// (up to [`MAX_STORED_PACKET_BYTES`]) for large imaging frames.
///
/// # Errors
/// [`StorageError::Codec`] when the packet cannot be encoded within
/// [`MAX_STORED_PACKET_BYTES`].
pub fn encode_packet(p: &BiometricPacket) -> Result<Vec<u8>, StorageError> {
    let mut cap = tpt_biosig_link::MAX_PACKET_BYTES;
    loop {
        let mut buf = vec![0u8; cap];
        match tpt_biosig_link::encode(p, &mut buf) {
            Ok(n) => {
                buf.truncate(n);
                return Ok(buf);
            }
            Err(postcard::Error::SerializeBufferFull) if cap < MAX_STORED_PACKET_BYTES => {
                cap = (cap * 4).min(MAX_STORED_PACKET_BYTES);
            }
            Err(e) => return Err(StorageError::Codec(e.to_string())),
        }
    }
}

/// Decode a postcard-encoded packet using [`tpt_biosig_link`].
///
/// # Errors
/// [`StorageError::Codec`] when the bytes are not a valid packet.
pub fn decode_packet(bytes: &[u8]) -> Result<BiometricPacket, StorageError> {
    tpt_biosig_link::decode(bytes).map_err(|e| StorageError::Codec(e.to_string()))
}

/// In-memory backend used by default and by tests.
#[derive(Default, Debug)]
pub struct InMemoryBackend {
    store: Vec<StoredPacket>,
}

impl InMemoryBackend {
    /// Create an empty store.
    #[must_use]
    pub fn new() -> Self {
        Self { store: Vec::new() }
    }

    /// All records in insertion order.
    #[must_use]
    pub fn records(&self) -> &[StoredPacket] {
        &self.store
    }

    /// Remove every record.
    pub fn clear(&mut self) {
        self.store.clear();
    }
}

impl StorageBackend for InMemoryBackend {
    fn write_packet(
        &mut self,
        device_id: &str,
        packet: &BiometricPacket,
    ) -> Result<(), StorageError> {
        // Round-trip through the wire codec so the in-memory backend exercises
        // exactly the bytes a real transport would carry.
        let bytes = encode_packet(packet)?;
        let decoded = decode_packet(&bytes)?;
        self.store.push(StoredPacket::new(device_id, decoded));
        Ok(())
    }

    fn query_range(
        &self,
        device_id: Option<&str>,
        from_us: u64,
        to_us: u64,
    ) -> Result<Vec<StoredPacket>, StorageError> {
        let mut out: Vec<StoredPacket> = self
            .store
            .iter()
            .filter(|r| r.timestamp_us >= from_us && r.timestamp_us <= to_us)
            .filter(|r| match device_id {
                Some(d) => r.device_id == d,
                None => true,
            })
            .cloned()
            .collect();
        // Stable sort: records sharing a timestamp keep insertion order.
        out.sort_by_key(|r| r.timestamp_us);
        Ok(out)
    }

    fn count(&self) -> usize {
        self.store.len()
    }

    fn name(&self) -> &'static str {
        "memory"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tpt_biosig_core::raw::{ImpedanceMeasurement, PpgRawSample};

    fn ppg(ts: u64) -> BiometricPacket {
        BiometricPacket::Ppg(PpgRawSample::new(1, 2, ts))
    }

    #[test]
    fn write_and_query() {
        let mut b = InMemoryBackend::new();
        b.write_packet("s1", &ppg(30)).expect("write");
        b.write_packet("s1", &ppg(10)).expect("write");
        b.write_packet("s2", &ppg(20)).expect("write");
        assert_eq!(b.count(), 3);
        assert_eq!(b.name(), "memory");

        let all = b.query_range(None, 0, u64::MAX).expect("query");
        assert_eq!(
            all.iter().map(|r| r.timestamp_us).collect::<Vec<_>>(),
            vec![10, 20, 30]
        );

        let s1 = b.query_range(Some("s1"), 0, u64::MAX).expect("query");
        assert_eq!(s1.len(), 2);
        assert!(s1.iter().all(|r| r.device_id == "s1"));

        let ranged = b.query_range(Some("s1"), 20, 40).expect("query");
        assert_eq!(ranged.len(), 1);
        assert_eq!(ranged[0].timestamp_us, 30);
    }

    #[test]
    fn timestamps_and_modalities() {
        assert_eq!(packet_timestamp(&ppg(7)), 7);
        let imp = BiometricPacket::Impedance(ImpedanceMeasurement {
            freq_hz: 1.0,
            magnitude: 2.0,
            phase_deg: 3.0,
            electrode_pair: (0, 1),
        });
        assert_eq!(packet_timestamp(&imp), 0);
        assert_eq!(modality_name(&imp), "impedance");
        assert_eq!(StoredPacket::new("d", ppg(5)).modality(), "ppg");
    }

    #[test]
    fn codec_roundtrip() {
        let p = ppg(42);
        let bytes = encode_packet(&p).expect("encode");
        assert_eq!(decode_packet(&bytes).expect("decode"), p);
        assert!(matches!(
            decode_packet(&[0xff]),
            Err(StorageError::Codec(_))
        ));
    }

    #[test]
    fn codec_grows_for_imaging_frames() {
        use tpt_biosig_core::raw::UltrasoundFrame;
        use tpt_biosig_math::complex::Complex32;

        let mut iq = heapless::Vec::<Complex32, { tpt_biosig_core::raw::MAX_SAMPLES }>::new();
        for i in 0..tpt_biosig_core::raw::MAX_SAMPLES {
            let _ = iq.push(Complex32::new(i as f32, -(i as f32)));
        }
        let frame = BiometricPacket::Ultrasound(UltrasoundFrame {
            iq_data: iq,
            timestamp_us: 1,
        });
        // Far larger than the 512-byte transport budget.
        let bytes = encode_packet(&frame).expect("encode large frame");
        assert!(bytes.len() > tpt_biosig_link::MAX_PACKET_BYTES);
        assert_eq!(decode_packet(&bytes).expect("decode"), frame);
    }

    #[test]
    fn error_display() {
        assert!(StorageError::Write("x".into())
            .to_string()
            .contains("write"));
    }
}
