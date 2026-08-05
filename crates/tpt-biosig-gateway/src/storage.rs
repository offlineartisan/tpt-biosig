//! Storage backends for the gateway.
#![allow(dead_code)]

use std::vec::Vec;

use tpt_biosig_core::raw::BiometricPacket;

/// Errors that can occur during persistence/query.
#[derive(Debug)]
pub enum StorageError {
    WriteFailed,
    QueryFailed,
    BackendUnavailable,
}

/// Abstraction over the time-series store used by the gateway.
pub trait StorageBackend {
    /// Persist one packet.
    fn write_packet(&mut self, p: &BiometricPacket) -> Result<(), StorageError>;
    /// Return packets whose timestamp falls in `[from_us, to_us]`.
    fn query_range(&self, from_us: u64, to_us: u64) -> Result<Vec<BiometricPacket>, StorageError>;
    /// Total number of packets stored (for diagnostics).
    fn count(&self) -> usize;
}

/// Best-effort timestamp extraction across packet modalities.
pub fn packet_timestamp(p: &BiometricPacket) -> u64 {
    match p {
        BiometricPacket::Ppg(s) => s.timestamp_us,
        BiometricPacket::Imu(s) => s.timestamp_us,
        BiometricPacket::Pupil(s) => s.timestamp_us,
        BiometricPacket::Impedance(_) => 0,
        BiometricPacket::Ultrasound(s) => s.timestamp_us,
        BiometricPacket::Nir(s) => (s.width as u64) | ((s.height as u64) << 16),
    }
}

/// In-memory backend used for tests and lightweight deployments.
#[derive(Default)]
pub struct InMemoryBackend {
    store: Vec<BiometricPacket>,
}

impl InMemoryBackend {
    pub fn new() -> Self {
        Self { store: Vec::new() }
    }
}

impl StorageBackend for InMemoryBackend {
    fn write_packet(&mut self, p: &BiometricPacket) -> Result<(), StorageError> {
        self.store.push(p.clone());
        Ok(())
    }
    fn query_range(&self, from_us: u64, to_us: u64) -> Result<Vec<BiometricPacket>, StorageError> {
        Ok(self
            .store
            .iter()
            .cloned()
            .filter(|p| {
                let ts = packet_timestamp(p);
                ts >= from_us && ts <= to_us
            })
            .collect())
    }
    fn count(&self) -> usize {
        self.store.len()
    }
}

#[cfg(feature = "sqlite")]
mod sqlite_impl {
    use super::*;
    use rusqlite::params;

    /// SQLite-backed time-series store.
    pub struct SqliteBackend {
        conn: rusqlite::Connection,
    }

    impl SqliteBackend {
        pub fn open(path: &str) -> Result<Self, StorageError> {
            let conn = rusqlite::Connection::open(path).map_err(|_| StorageError::BackendUnavailable)?;
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS packets (
                    id INTEGER PRIMARY KEY,
                    modality TEXT NOT NULL,
                    ts INTEGER NOT NULL,
                    payload BLOB NOT NULL
                );",
            )
            .map_err(|_| StorageError::WriteFailed)?;
            Ok(Self { conn })
        }
    }

    impl StorageBackend for SqliteBackend {
        fn write_packet(&mut self, p: &BiometricPacket) -> Result<(), StorageError> {
            let mut buf = Vec::new();
            let mut scratch = [0u8; tpt_biosig_link::MAX_PACKET_BYTES];
            let n = tpt_biosig_link::encode(p, &mut scratch).map_err(|_| StorageError::WriteFailed)?;
            buf.extend_from_slice(&scratch[..n]);
            let modality = match p {
                BiometricPacket::Ppg(_) => "ppg",
                BiometricPacket::Imu(_) => "imu",
                BiometricPacket::Pupil(_) => "pupil",
                BiometricPacket::Impedance(_) => "impedance",
                BiometricPacket::Ultrasound(_) => "ultrasound",
                BiometricPacket::Nir(_) => "nir",
            };
            self.conn
                .execute(
                    "INSERT INTO packets (modality, ts, payload) VALUES (?1, ?2, ?3)",
                    params![modality, packet_timestamp(p) as i64, buf],
                )
                .map_err(|_| StorageError::WriteFailed)?;
            Ok(())
        }
        fn query_range(&self, from_us: u64, to_us: u64) -> Result<Vec<BiometricPacket>, StorageError> {
            let mut stmt = self
                .conn
                .prepare("SELECT payload FROM packets WHERE ts >= ?1 AND ts <= ?2")
                .map_err(|_| StorageError::QueryFailed)?;
            let rows = stmt
                .query_map(params![from_us as i64, to_us as i64], |row| {
                    let blob: Vec<u8> = row.get(0)?;
                    Ok(blob)
                })
                .map_err(|_| StorageError::QueryFailed)?;
            let mut out = Vec::new();
            for r in rows {
                let blob = r.map_err(|_| StorageError::QueryFailed)?;
                if let Ok(p) = tpt_biosig_link::decode(&blob) {
                    out.push(p);
                }
            }
            Ok(out)
        }
        fn count(&self) -> usize {
            self.conn
                .query_row("SELECT COUNT(*) FROM packets", [], |r| r.get(0))
                .unwrap_or(0)
        }
    }
}

#[cfg(feature = "sqlite")]
pub use sqlite_impl::SqliteBackend;

#[cfg(feature = "influxdb")]
mod influx_impl {
    use super::*;

    /// Placeholder InfluxDB backend. The line-protocol formatter in `crate::influx`
    /// produces the payloads; transport is left to a user-supplied client.
    pub struct InfluxBackend {
        pub url: String,
    }

    impl InfluxBackend {
        pub fn new(url: String) -> Self {
            Self { url }
        }
    }

    impl StorageBackend for InfluxBackend {
        fn write_packet(&mut self, _p: &BiometricPacket) -> Result<(), StorageError> {
            // Wire up an HTTP client to POST line protocol to `self.url` in Phase 12.
            Err(StorageError::BackendUnavailable)
        }
        fn query_range(&self, _from_us: u64, _to_us: u64) -> Result<Vec<BiometricPacket>, StorageError> {
            Err(StorageError::BackendUnavailable)
        }
        fn count(&self) -> usize {
            0
        }
    }
}

#[cfg(feature = "influxdb")]
pub use influx_impl::InfluxBackend;
