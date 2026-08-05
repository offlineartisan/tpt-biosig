//! Ingestion pipeline: decode → pairing check → persist.
//!
//! [`Ingestor`] is the single funnel shared by the BLE, TCP and UDP listeners.
//! It is `Send + Sync` and cheap to clone behind an [`std::sync::Arc`].

use std::collections::BTreeSet;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use tpt_biosig_core::raw::BiometricPacket;

use crate::config::GatewayConfig;
use crate::storage::{lock_storage, modality_name, SharedStorage, StorageError};
use crate::wire::{self, Frame, WireError};

/// Errors surfaced by the ingestion funnel.
#[derive(Debug)]
#[non_exhaustive]
pub enum IngestError {
    /// The frame/payload could not be decoded.
    Wire(WireError),
    /// The storage backend rejected the write.
    Storage(StorageError),
    /// The sending device is not paired in `config.toml`.
    NotPaired(String),
}

impl fmt::Display for IngestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IngestError::Wire(e) => write!(f, "{e}"),
            IngestError::Storage(e) => write!(f, "{e}"),
            IngestError::NotPaired(d) => write!(f, "device `{d}` is not paired"),
        }
    }
}

impl std::error::Error for IngestError {}

impl From<WireError> for IngestError {
    fn from(e: WireError) -> Self {
        IngestError::Wire(e)
    }
}

impl From<StorageError> for IngestError {
    fn from(e: StorageError) -> Self {
        IngestError::Storage(e)
    }
}

/// Which devices may write into the store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingPolicy {
    /// Accept every device (default when `config.toml` lists no devices).
    AllowAll,
    /// Accept only the listed device ids.
    Allowlist(BTreeSet<String>),
}

impl Default for PairingPolicy {
    fn default() -> Self {
        PairingPolicy::AllowAll
    }
}

impl PairingPolicy {
    /// Build an allowlist from the paired devices of a configuration.
    pub fn from_config(cfg: &GatewayConfig) -> Self {
        if cfg.devices.is_empty() {
            return PairingPolicy::AllowAll;
        }
        PairingPolicy::Allowlist(
            cfg.devices
                .iter()
                .filter(|d| d.paired)
                .map(|d| d.id.clone())
                .collect(),
        )
    }

    /// Whether `device_id` is allowed to ingest.
    pub fn allows(&self, device_id: &str) -> bool {
        match self {
            PairingPolicy::AllowAll => true,
            PairingPolicy::Allowlist(set) => set.contains(device_id),
        }
    }
}

/// Atomic ingestion counters shared across listener threads.
#[derive(Debug, Default)]
pub struct IngestStats {
    frames: AtomicU64,
    packets: AtomicU64,
    rejected: AtomicU64,
    errors: AtomicU64,
}

/// Point-in-time copy of [`IngestStats`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IngestSnapshot {
    /// Frames/datagrams/notifications received.
    pub frames: u64,
    /// Packets successfully written to storage.
    pub packets: u64,
    /// Packets dropped because the device is not paired.
    pub rejected: u64,
    /// Decode/storage failures.
    pub errors: u64,
}

impl IngestStats {
    /// Create zeroed counters.
    pub fn new() -> Self {
        Self::default()
    }

    /// Read all counters.
    pub fn snapshot(&self) -> IngestSnapshot {
        IngestSnapshot {
            frames: self.frames.load(Ordering::Relaxed),
            packets: self.packets.load(Ordering::Relaxed),
            rejected: self.rejected.load(Ordering::Relaxed),
            errors: self.errors.load(Ordering::Relaxed),
        }
    }
}

/// Decodes, authorises and persists incoming packets.
pub struct Ingestor {
    storage: SharedStorage,
    pairing: PairingPolicy,
    stats: Arc<IngestStats>,
}

impl Ingestor {
    /// Accept every device and write into `storage`.
    pub fn new(storage: SharedStorage) -> Self {
        Self {
            storage,
            pairing: PairingPolicy::AllowAll,
            stats: Arc::new(IngestStats::new()),
        }
    }

    /// Apply the pairing policy from `cfg`.
    pub fn with_config(storage: SharedStorage, cfg: &GatewayConfig) -> Self {
        Self {
            storage,
            pairing: PairingPolicy::from_config(cfg),
            stats: Arc::new(IngestStats::new()),
        }
    }

    /// Replace the pairing policy.
    pub fn with_pairing(mut self, pairing: PairingPolicy) -> Self {
        self.pairing = pairing;
        self
    }

    /// Shared counters (clonable handle for listeners/reporting).
    pub fn stats(&self) -> Arc<IngestStats> {
        Arc::clone(&self.stats)
    }

    /// Current counter values.
    pub fn snapshot(&self) -> IngestSnapshot {
        self.stats.snapshot()
    }

    /// The storage handle this ingestor writes to.
    pub fn storage(&self) -> SharedStorage {
        Arc::clone(&self.storage)
    }

    /// Number of packets currently held by the backend.
    pub fn stored_count(&self) -> usize {
        lock_storage(&self.storage).count()
    }

    /// Persist an already decoded packet.
    pub fn ingest_packet(
        &self,
        device_id: &str,
        packet: &BiometricPacket,
    ) -> Result<(), IngestError> {
        self.stats.frames.fetch_add(1, Ordering::Relaxed);
        if !self.pairing.allows(device_id) {
            self.stats.rejected.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(device = device_id, "dropping packet from unpaired device");
            return Err(IngestError::NotPaired(device_id.to_string()));
        }
        let result = lock_storage(&self.storage).write_packet(device_id, packet);
        match result {
            Ok(()) => {
                self.stats.packets.fetch_add(1, Ordering::Relaxed);
                tracing::trace!(
                    device = device_id,
                    modality = modality_name(packet),
                    "packet stored"
                );
                Ok(())
            }
            Err(e) => {
                self.stats.errors.fetch_add(1, Ordering::Relaxed);
                tracing::error!(device = device_id, error = %e, "storage write failed");
                Err(IngestError::Storage(e))
            }
        }
    }

    /// Decode bare postcard bytes (BLE notification payload) and persist them.
    pub fn ingest_payload(&self, device_id: &str, payload: &[u8]) -> Result<(), IngestError> {
        match tpt_biosig_link::decode(payload) {
            Ok(packet) => self.ingest_packet(device_id, &packet),
            Err(e) => {
                self.stats.frames.fetch_add(1, Ordering::Relaxed);
                self.stats.errors.fetch_add(1, Ordering::Relaxed);
                tracing::warn!(device = device_id, error = %e, "postcard decode failed");
                Err(IngestError::Wire(WireError::Codec(e)))
            }
        }
    }

    /// Decode and persist a length-framed message (TCP).
    pub fn ingest_frame_bytes(&self, bytes: &[u8]) -> Result<usize, IngestError> {
        match wire::decode_frame(bytes) {
            Ok((frame, used)) => {
                self.ingest_frame(&frame)?;
                Ok(used)
            }
            Err(e) => {
                if !matches!(e, WireError::Truncated { .. }) {
                    self.stats.errors.fetch_add(1, Ordering::Relaxed);
                }
                Err(IngestError::Wire(e))
            }
        }
    }

    /// Decode and persist a datagram, which may be framed or bare postcard.
    pub fn ingest_datagram(&self, bytes: &[u8], default_device: &str) -> Result<(), IngestError> {
        match wire::decode_datagram(bytes, default_device) {
            Ok(frame) => self.ingest_frame(&frame),
            Err(e) => {
                self.stats.frames.fetch_add(1, Ordering::Relaxed);
                self.stats.errors.fetch_add(1, Ordering::Relaxed);
                tracing::warn!(error = %e, "datagram decode failed");
                Err(IngestError::Wire(e))
            }
        }
    }

    /// Persist an already decoded [`Frame`].
    pub fn ingest_frame(&self, frame: &Frame) -> Result<(), IngestError> {
        self.ingest_packet(&frame.device_id, &frame.packet)
    }

    /// Flush the backend (called on graceful shutdown).
    pub fn flush(&self) -> Result<(), StorageError> {
        lock_storage(&self.storage).flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DeviceConfig;
    use crate::storage::{shared_storage, InMemoryBackend};
    use tpt_biosig_core::raw::PpgRawSample;

    fn packet(ts: u64) -> BiometricPacket {
        BiometricPacket::Ppg(PpgRawSample::new(1, 2, ts))
    }

    #[test]
    fn ingests_and_counts() {
        let storage = shared_storage(InMemoryBackend::new());
        let ing = Ingestor::new(storage);
        ing.ingest_packet("dev", &packet(1)).unwrap();
        let bytes = wire::encode_frame("dev", &packet(2)).unwrap();
        assert_eq!(ing.ingest_frame_bytes(&bytes).unwrap(), bytes.len());
        ing.ingest_datagram(&bytes, "other").unwrap();
        let snap = ing.snapshot();
        assert_eq!(snap.packets, 3);
        assert_eq!(snap.errors, 0);
        assert_eq!(ing.stored_count(), 3);
    }

    #[test]
    fn enforces_pairing() {
        let mut cfg = GatewayConfig::default();
        cfg.devices.push(DeviceConfig {
            id: "good".into(),
            ..Default::default()
        });
        let storage = shared_storage(InMemoryBackend::new());
        let ing = Ingestor::with_config(storage, &cfg);
        assert!(ing.ingest_packet("good", &packet(1)).is_ok());
        assert!(matches!(
            ing.ingest_packet("bad", &packet(2)),
            Err(IngestError::NotPaired(_))
        ));
        let snap = ing.snapshot();
        assert_eq!(snap.packets, 1);
        assert_eq!(snap.rejected, 1);
    }

    #[test]
    fn reports_decode_errors() {
        let storage = shared_storage(InMemoryBackend::new());
        let ing = Ingestor::new(storage);
        assert!(ing.ingest_payload("dev", &[0xff, 0xff, 0xff]).is_err());
        assert_eq!(ing.snapshot().errors, 1);
    }
}
