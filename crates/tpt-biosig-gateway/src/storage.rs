//! Storage backends for the gateway.
//!
//! Every ingested [`BiometricPacket`] is persisted through the
//! [`StorageBackend`] trait, which is implemented by:
//!
//! * [`InMemoryBackend`] — always available, used for tests and ephemeral runs.
//! * [`SqliteBackend`] — feature `sqlite`, migrating schema, time-series tables
//!   plus a JSON blob fallback for imaging frames.
//! * [`crate::influx::InfluxBackend`] — feature `influxdb`, line protocol plus
//!   local blob files for imaging frames.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use tpt_biosig_core::raw::BiometricPacket;

use crate::config::{BackendKind, StorageConfig};

/// Errors that can occur during persistence/query.
#[derive(Debug)]
#[non_exhaustive]
pub enum StorageError {
    /// A write (insert/transmit) failed.
    Write(String),
    /// A query failed.
    Query(String),
    /// Packet (de)serialization failed.
    Codec(String),
    /// The backend could not be opened or reached.
    Unavailable(String),
    /// The backend does not implement this operation in this build.
    Unsupported(&'static str),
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

/// A packet as it is held by (and returned from) a backend.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredPacket {
    /// Device that produced the packet.
    pub device_id: String,
    /// Packet timestamp in microseconds (see [`packet_timestamp`]).
    pub timestamp_us: u64,
    /// The decoded packet itself.
    pub packet: BiometricPacket,
}

impl StoredPacket {
    /// Build a record, deriving the timestamp from the packet.
    pub fn new(device_id: impl Into<String>, packet: BiometricPacket) -> Self {
        let timestamp_us = packet_timestamp(&packet);
        Self {
            device_id: device_id.into(),
            timestamp_us,
            packet,
        }
    }

    /// Modality tag of the wrapped packet.
    pub fn modality(&self) -> &'static str {
        modality_name(&self.packet)
    }
}

/// Abstraction over the time-series store used by the gateway.
pub trait StorageBackend {
    /// Persist one packet received from `device_id`.
    fn write_packet(
        &mut self,
        device_id: &str,
        packet: &BiometricPacket,
    ) -> Result<(), StorageError>;

    /// Return packets whose timestamp falls in `[from_us, to_us]`, optionally
    /// restricted to a single `device_id`, ordered by ascending timestamp.
    fn query_range(
        &self,
        device_id: Option<&str>,
        from_us: u64,
        to_us: u64,
    ) -> Result<Vec<StoredPacket>, StorageError>;

    /// Total number of packets stored (for diagnostics).
    fn count(&self) -> usize;

    /// Flush any buffered writes. The default implementation is a no-op.
    fn flush(&mut self) -> Result<(), StorageError> {
        Ok(())
    }

    /// Short backend name used in logs.
    fn name(&self) -> &'static str;
}

/// A [`StorageBackend`] shared between the BLE/TCP/UDP listener threads.
pub type SharedStorage = Arc<Mutex<Box<dyn StorageBackend + Send>>>;

/// Wrap a backend so listener threads can share it.
pub fn shared_storage<B: StorageBackend + Send + 'static>(backend: B) -> SharedStorage {
    Arc::new(Mutex::new(Box::new(backend)))
}

/// Wrap an already boxed backend so listener threads can share it.
pub fn shared_storage_boxed(backend: Box<dyn StorageBackend + Send>) -> SharedStorage {
    Arc::new(Mutex::new(backend))
}

/// Lock a [`SharedStorage`], recovering from a poisoned mutex.
///
/// A panicking writer must not take the whole daemon down: the data already
/// committed by other threads stays readable.
pub fn lock_storage(storage: &SharedStorage) -> MutexGuard<'_, Box<dyn StorageBackend + Send>> {
    storage.lock().unwrap_or_else(|e| e.into_inner())
}

/// Best-effort timestamp extraction across packet modalities.
///
/// Modalities without a timestamp field (impedance sweeps, NIR stills) report
/// `0`; the backends additionally record a wall-clock ingest time.
pub fn packet_timestamp(p: &BiometricPacket) -> u64 {
    match p {
        BiometricPacket::Ppg(s) => s.timestamp_us,
        BiometricPacket::Imu(s) => s.timestamp_us,
        BiometricPacket::Pupil(s) => s.timestamp_us,
        BiometricPacket::Impedance(_) => 0,
        BiometricPacket::Ultrasound(s) => s.timestamp_us,
        BiometricPacket::Nir(_) => 0,
    }
}

/// Stable lowercase modality tag for a packet (`"ppg"`, `"imu"`, ...).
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

/// Whether the packet carries an imaging/volume payload that is stored as a
/// blob (JSON in SQLite, a local file plus reference in InfluxDB).
pub fn is_imaging(p: &BiometricPacket) -> bool {
    matches!(p, BiometricPacket::Ultrasound(_) | BiometricPacket::Nir(_))
}

/// Scalar fields of a packet, used to populate the numeric time-series table
/// and InfluxDB fields. Imaging frames yield summary fields only.
pub fn numeric_fields(p: &BiometricPacket) -> Vec<(&'static str, f64)> {
    match p {
        BiometricPacket::Ppg(s) => vec![("red", s.red as f64), ("ir", s.ir as f64)],
        BiometricPacket::Imu(s) => vec![
            ("ax", s.ax as f64),
            ("ay", s.ay as f64),
            ("az", s.az as f64),
            ("gx", s.gx as f64),
            ("gy", s.gy as f64),
            ("gz", s.gz as f64),
        ],
        BiometricPacket::Pupil(s) => vec![
            ("centroid_x", s.centroid_x as f64),
            ("centroid_y", s.centroid_y as f64),
            ("radius", s.radius as f64),
        ],
        BiometricPacket::Impedance(s) => vec![
            ("freq_hz", s.freq_hz as f64),
            ("magnitude", s.magnitude as f64),
            ("phase_deg", s.phase_deg as f64),
        ],
        BiometricPacket::Ultrasound(s) => vec![("sample_count", s.iq_data.len() as f64)],
        BiometricPacket::Nir(s) => vec![
            ("width", s.width as f64),
            ("height", s.height as f64),
            ("pixel_count", s.pixels.len() as f64),
        ],
    }
}

/// Imaging payload dimensions: `(width, height, sample_count)`.
///
/// Ultrasound frames report `(None, None, Some(iq_len))`, NIR images report
/// `(Some(w), Some(h), Some(pixels))`.
pub fn imaging_dimensions(p: &BiometricPacket) -> Option<(Option<u32>, Option<u32>, u32)> {
    match p {
        BiometricPacket::Ultrasound(s) => Some((None, None, s.iq_data.len() as u32)),
        BiometricPacket::Nir(s) => Some((
            Some(s.width as u32),
            Some(s.height as u32),
            s.pixels.len() as u32,
        )),
        _ => None,
    }
}

/// JSON rendering of an imaging frame (blob fallback). Returns `None` for
/// non-imaging modalities.
pub fn imaging_json(p: &BiometricPacket) -> Option<Result<String, StorageError>> {
    let json = match p {
        BiometricPacket::Ultrasound(s) => serde_json::to_string(s),
        BiometricPacket::Nir(s) => serde_json::to_string(s),
        _ => return None,
    };
    Some(json.map_err(|e| StorageError::Codec(e.to_string())))
}

/// Postcard-encode a packet into a heap buffer.
pub fn encode_packet(p: &BiometricPacket) -> Result<Vec<u8>, StorageError> {
    let mut scratch = [0u8; tpt_biosig_link::MAX_PACKET_BYTES];
    let n = tpt_biosig_link::encode(p, &mut scratch)
        .map_err(|e| StorageError::Codec(format!("encode: {e}")))?;
    Ok(scratch[..n].to_vec())
}

/// Postcard-decode a packet from bytes.
pub fn decode_packet(bytes: &[u8]) -> Result<BiometricPacket, StorageError> {
    tpt_biosig_link::decode(bytes).map_err(|e| StorageError::Codec(format!("decode: {e}")))
}

/// Wall-clock time in microseconds since the Unix epoch.
pub fn now_micros() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}

/// Instantiate the backend described by `cfg`.
///
/// Returns [`StorageError::Unavailable`] when the requested backend's cargo
/// feature is not enabled in this build.
pub fn open_backend(cfg: &StorageConfig) -> Result<Box<dyn StorageBackend + Send>, StorageError> {
    match cfg.backend {
        BackendKind::Memory => Ok(Box::new(InMemoryBackend::new())),
        BackendKind::Sqlite => {
            #[cfg(feature = "sqlite")]
            {
                let url = cfg.url.clone().unwrap_or_else(|| ":memory:".to_string());
                Ok(Box::new(SqliteBackend::open(&url)?))
            }
            #[cfg(not(feature = "sqlite"))]
            {
                Err(StorageError::Unavailable(
                    "sqlite backend requested but the `sqlite` feature is disabled".to_string(),
                ))
            }
        }
        BackendKind::Influxdb => {
            #[cfg(feature = "influxdb")]
            {
                let url = cfg
                    .url
                    .clone()
                    .ok_or_else(|| StorageError::Unavailable("influxdb requires a url".into()))?;
                let blob_dir = cfg
                    .blob_dir
                    .clone()
                    .unwrap_or_else(|| std::path::PathBuf::from("blobs"));
                Ok(Box::new(
                    crate::influx::InfluxBackend::new(url).with_blob_dir(blob_dir),
                ))
            }
            #[cfg(not(feature = "influxdb"))]
            {
                Err(StorageError::Unavailable(
                    "influxdb backend requested but the `influxdb` feature is disabled".to_string(),
                ))
            }
        }
    }
}

/// In-memory backend used for tests and lightweight deployments.
#[derive(Default, Debug)]
pub struct InMemoryBackend {
    store: Vec<StoredPacket>,
}

impl InMemoryBackend {
    /// Create an empty store.
    pub fn new() -> Self {
        Self { store: Vec::new() }
    }

    /// All records in insertion order.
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
        self.store
            .push(StoredPacket::new(device_id, packet.clone()));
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

#[cfg(feature = "sqlite")]
mod sqlite_impl {
    use super::*;
    use rusqlite::{params, Connection};

    /// Schema version written to `PRAGMA user_version` by the migrator.
    pub const SCHEMA_VERSION: i64 = 1;

    /// SQLite-backed time-series store.
    ///
    /// Schema (v1):
    ///
    /// * `packets` — canonical postcard blob per packet, indexed by
    ///   `(device_id, ts_us)`; exact round-trip source for [`query_range`].
    /// * `measurements` — long-format numeric time series
    ///   (`device_id, modality, ts_us, field, value`) for SQL aggregation.
    /// * `imaging_frames` — JSON blob fallback for ultrasound/NIR frames.
    ///
    /// [`query_range`]: StorageBackend::query_range
    pub struct SqliteBackend {
        conn: Connection,
    }

    impl SqliteBackend {
        /// Open (creating if needed) the database at `path`.
        ///
        /// Use `":memory:"` for a private in-process database.
        pub fn open(path: &str) -> Result<Self, StorageError> {
            let conn = Connection::open(path)
                .map_err(|e| StorageError::Unavailable(format!("{path}: {e}")))?;
            Self::from_connection(conn)
        }

        /// Open a private in-memory database.
        pub fn open_in_memory() -> Result<Self, StorageError> {
            Self::open(":memory:")
        }

        /// Adopt an existing connection, running migrations on it.
        pub fn from_connection(conn: Connection) -> Result<Self, StorageError> {
            let mut me = Self { conn };
            me.migrate()?;
            Ok(me)
        }

        /// Borrow the underlying connection (advanced queries/diagnostics).
        pub fn connection(&self) -> &Connection {
            &self.conn
        }

        /// Current `PRAGMA user_version` of the open database.
        pub fn schema_version(&self) -> Result<i64, StorageError> {
            self.conn
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .map_err(|e| StorageError::Query(e.to_string()))
        }

        fn table_columns(&self, table: &str) -> Result<Vec<String>, StorageError> {
            let mut stmt = self
                .conn
                .prepare(&format!("PRAGMA table_info({table})"))
                .map_err(|e| StorageError::Query(e.to_string()))?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(1))
                .map_err(|e| StorageError::Query(e.to_string()))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r.map_err(|e| StorageError::Query(e.to_string()))?);
            }
            Ok(out)
        }

        /// Apply outstanding schema migrations.
        ///
        /// Version 0 databases written by the pre-Phase-4 scaffold (a `packets`
        /// table of `modality, ts, payload`) are upgraded in place: rows are
        /// copied into the v1 layout with `device_id = 'legacy'`.
        fn migrate(&mut self) -> Result<(), StorageError> {
            let _ = self.conn.execute_batch("PRAGMA journal_mode=WAL;");
            let _ = self.conn.execute_batch("PRAGMA foreign_keys=ON;");

            let version = self.schema_version()?;
            if version >= SCHEMA_VERSION {
                return Ok(());
            }

            if version == 0 {
                let legacy = {
                    let cols = self.table_columns("packets")?;
                    !cols.is_empty() && !cols.iter().any(|c| c == "device_id")
                };
                if legacy {
                    tracing::info!("migrating legacy `packets` table to schema v1");
                    self.conn
                        .execute_batch("ALTER TABLE packets RENAME TO packets_legacy_v0;")
                        .map_err(|e| StorageError::Write(e.to_string()))?;
                }

                self.conn
                    .execute_batch(SCHEMA_V1)
                    .map_err(|e| StorageError::Write(e.to_string()))?;

                if legacy {
                    self.conn
                        .execute_batch(
                            "INSERT INTO packets (device_id, modality, ts_us, ingested_us, payload)
                             SELECT 'legacy', modality, ts, 0, payload FROM packets_legacy_v0;
                             DROP TABLE packets_legacy_v0;",
                        )
                        .map_err(|e| StorageError::Write(e.to_string()))?;
                }

                self.conn
                    .execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))
                    .map_err(|e| StorageError::Write(e.to_string()))?;
            }

            Ok(())
        }

        /// Numeric series for one `(device, modality, field)` triple.
        pub fn measurement_series(
            &self,
            device_id: &str,
            modality: &str,
            field: &str,
            from_us: u64,
            to_us: u64,
        ) -> Result<Vec<(u64, f64)>, StorageError> {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT ts_us, value FROM measurements
                     WHERE device_id = ?1 AND modality = ?2 AND field = ?3
                       AND ts_us >= ?4 AND ts_us <= ?5
                     ORDER BY ts_us ASC, id ASC",
                )
                .map_err(|e| StorageError::Query(e.to_string()))?;
            let rows = stmt
                .query_map(
                    params![
                        device_id,
                        modality,
                        field,
                        clamp_bound(from_us),
                        clamp_bound(to_us)
                    ],
                    |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, f64>(1)?)),
                )
                .map_err(|e| StorageError::Query(e.to_string()))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r.map_err(|e| StorageError::Query(e.to_string()))?);
            }
            Ok(out)
        }

        /// JSON blobs of stored imaging frames in a time range.
        pub fn imaging_frames(
            &self,
            device_id: Option<&str>,
            from_us: u64,
            to_us: u64,
        ) -> Result<Vec<String>, StorageError> {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT json FROM imaging_frames
                     WHERE ts_us >= ?1 AND ts_us <= ?2 AND (?3 IS NULL OR device_id = ?3)
                     ORDER BY ts_us ASC, id ASC",
                )
                .map_err(|e| StorageError::Query(e.to_string()))?;
            let rows = stmt
                .query_map(
                    params![clamp_bound(from_us), clamp_bound(to_us), device_id],
                    |r| r.get::<_, String>(0),
                )
                .map_err(|e| StorageError::Query(e.to_string()))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r.map_err(|e| StorageError::Query(e.to_string()))?);
            }
            Ok(out)
        }
    }

    /// Clamp a microsecond bound into SQLite's signed 64-bit integer domain so
    /// sentinel values such as `u64::MAX` stay "unbounded" rather than wrapping
    /// to `-1`.
    fn clamp_bound(us: u64) -> i64 {
        us.min(i64::MAX as u64) as i64
    }

    /// DDL for schema version 1.
    const SCHEMA_V1: &str = "
        CREATE TABLE IF NOT EXISTS packets (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            device_id   TEXT    NOT NULL,
            modality    TEXT    NOT NULL,
            ts_us       INTEGER NOT NULL,
            ingested_us INTEGER NOT NULL,
            payload     BLOB    NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_packets_ts ON packets(ts_us);
        CREATE INDEX IF NOT EXISTS idx_packets_device_ts ON packets(device_id, ts_us);
        CREATE INDEX IF NOT EXISTS idx_packets_modality_ts ON packets(modality, ts_us);

        CREATE TABLE IF NOT EXISTS measurements (
            id        INTEGER PRIMARY KEY AUTOINCREMENT,
            packet_id INTEGER NOT NULL REFERENCES packets(id) ON DELETE CASCADE,
            device_id TEXT    NOT NULL,
            modality  TEXT    NOT NULL,
            ts_us     INTEGER NOT NULL,
            field     TEXT    NOT NULL,
            value     REAL    NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_measurements_series
            ON measurements(device_id, modality, field, ts_us);

        CREATE TABLE IF NOT EXISTS imaging_frames (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            packet_id    INTEGER NOT NULL REFERENCES packets(id) ON DELETE CASCADE,
            device_id    TEXT    NOT NULL,
            modality     TEXT    NOT NULL,
            ts_us        INTEGER NOT NULL,
            width        INTEGER,
            height       INTEGER,
            sample_count INTEGER NOT NULL,
            json         TEXT    NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_imaging_device_ts ON imaging_frames(device_id, ts_us);
    ";

    impl StorageBackend for SqliteBackend {
        fn write_packet(
            &mut self,
            device_id: &str,
            packet: &BiometricPacket,
        ) -> Result<(), StorageError> {
            let payload = encode_packet(packet)?;
            let modality = modality_name(packet);
            let ts = packet_timestamp(packet) as i64;
            let ingested = now_micros() as i64;
            let imaging = imaging_json(packet).transpose()?;
            let dims = imaging_dimensions(packet);
            let fields = numeric_fields(packet);

            let tx = self
                .conn
                .transaction()
                .map_err(|e| StorageError::Write(e.to_string()))?;

            tx.execute(
                "INSERT INTO packets (device_id, modality, ts_us, ingested_us, payload)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![device_id, modality, ts, ingested, payload],
            )
            .map_err(|e| StorageError::Write(e.to_string()))?;
            let packet_id = tx.last_insert_rowid();

            for (field, value) in fields {
                tx.execute(
                    "INSERT INTO measurements (packet_id, device_id, modality, ts_us, field, value)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![packet_id, device_id, modality, ts, field, value],
                )
                .map_err(|e| StorageError::Write(e.to_string()))?;
            }

            if let (Some(json), Some((w, h, samples))) = (imaging, dims) {
                tx.execute(
                    "INSERT INTO imaging_frames
                         (packet_id, device_id, modality, ts_us, width, height, sample_count, json)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![packet_id, device_id, modality, ts, w, h, samples, json],
                )
                .map_err(|e| StorageError::Write(e.to_string()))?;
            }

            tx.commit()
                .map_err(|e| StorageError::Write(e.to_string()))?;
            Ok(())
        }

        fn query_range(
            &self,
            device_id: Option<&str>,
            from_us: u64,
            to_us: u64,
        ) -> Result<Vec<StoredPacket>, StorageError> {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT device_id, ts_us, payload FROM packets
                     WHERE ts_us >= ?1 AND ts_us <= ?2 AND (?3 IS NULL OR device_id = ?3)
                     ORDER BY ts_us ASC, id ASC",
                )
                .map_err(|e| StorageError::Query(e.to_string()))?;
            let rows = stmt
                .query_map(
                    params![clamp_bound(from_us), clamp_bound(to_us), device_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, Vec<u8>>(2)?,
                        ))
                    },
                )
                .map_err(|e| StorageError::Query(e.to_string()))?;

            let mut out = Vec::new();
            for r in rows {
                let (device, ts, blob) = r.map_err(|e| StorageError::Query(e.to_string()))?;
                let packet = decode_packet(&blob)?;
                out.push(StoredPacket {
                    device_id: device,
                    timestamp_us: ts as u64,
                    packet,
                });
            }
            Ok(out)
        }

        fn count(&self) -> usize {
            self.conn
                .query_row("SELECT COUNT(*) FROM packets", [], |r| r.get::<_, i64>(0))
                .map(|n| n as usize)
                .unwrap_or(0)
        }

        fn name(&self) -> &'static str {
            "sqlite"
        }
    }
}

#[cfg(feature = "sqlite")]
pub use sqlite_impl::{SqliteBackend, SCHEMA_VERSION};

#[cfg(feature = "influxdb")]
pub use crate::influx::InfluxBackend;

#[cfg(test)]
mod tests {
    use super::*;
    use tpt_biosig_core::raw::{NirImage, PpgRawSample};

    fn ppg(ts: u64) -> BiometricPacket {
        BiometricPacket::Ppg(PpgRawSample::new(1, 2, ts))
    }

    #[test]
    fn memory_backend_roundtrip() {
        let mut b = InMemoryBackend::new();
        b.write_packet("dev-a", &ppg(10)).unwrap();
        b.write_packet("dev-b", &ppg(20)).unwrap();
        assert_eq!(b.count(), 2);
        assert_eq!(b.query_range(None, 0, 100).unwrap().len(), 2);
        let only_a = b.query_range(Some("dev-a"), 0, 100).unwrap();
        assert_eq!(only_a.len(), 1);
        assert_eq!(only_a[0].device_id, "dev-a");
        assert_eq!(only_a[0].timestamp_us, 10);
        assert_eq!(b.query_range(None, 15, 100).unwrap().len(), 1);
    }

    #[test]
    fn imaging_helpers() {
        let mut pixels = heapless::Vec::new();
        for i in 0..4u8 {
            pixels.push(i).unwrap();
        }
        let img = BiometricPacket::Nir(NirImage {
            pixels,
            width: 2,
            height: 2,
        });
        assert!(is_imaging(&img));
        assert_eq!(imaging_dimensions(&img), Some((Some(2), Some(2), 4)));
        let json = imaging_json(&img).unwrap().unwrap();
        assert!(json.contains("\"width\":2"));
        assert!(imaging_json(&ppg(1)).is_none());
    }

    #[test]
    fn codec_roundtrip() {
        let p = ppg(42);
        let bytes = encode_packet(&p).unwrap();
        assert_eq!(decode_packet(&bytes).unwrap(), p);
        assert!(decode_packet(&[0xff, 0xff, 0xff, 0xff]).is_err());
    }
}
