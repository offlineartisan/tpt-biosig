//! Library surface for the `tpt-biosig-gateway` daemon (Phase 4).
//!
//! The binary in `main.rs` is a thin CLI over these modules; integration tests
//! import them via the crate. The pipeline is:
//!
//! ```text
//! BLE GATT notification ─┐
//! TCP framed stream ─────┼─▶ Ingestor (decode + pairing) ─▶ StorageBackend
//! UDP datagram ──────────┘                                   memory | sqlite | influxdb
//! ```
//!
//! * [`ble`] — central-role listener behind the [`ble::BleTransport`] trait
//!   (mock transport for host tests).
//! * [`net`] — TCP/UDP listeners for Wi-Fi / MQTT-bridge ingestion.
//! * [`wire`] — postcard framing shared by the socket listeners.
//! * [`ingest`] — decode, pairing check, storage write, counters.
//! * [`storage`] — [`StorageBackend`] trait, in-memory and SQLite backends.
//! * [`influx`] — line protocol, imaging blob strategy, InfluxDB backend.
//! * [`config`] — `config.toml` (device pairing, topic subscriptions).
//! * [`shutdown`] — SIGTERM/SIGINT-driven graceful shutdown.
//! * [`daemon`] — orchestration of all of the above.
//!
//! # Example
//!
//! ```
//! use tpt_biosig_gateway::{shared_storage, InMemoryBackend, Ingestor};
//! use tpt_biosig_core::raw::{BiometricPacket, PpgRawSample};
//!
//! let ingestor = Ingestor::new(shared_storage(InMemoryBackend::new()));
//! let packet = BiometricPacket::Ppg(PpgRawSample::new(120, 240, 1_000));
//! ingestor.ingest_packet("wrist-01", &packet).unwrap();
//! assert_eq!(ingestor.stored_count(), 1);
//! ```

#![warn(missing_docs)]
#![forbid(unsafe_code)]

pub mod ble;
pub mod config;
pub mod daemon;
pub mod influx;
pub mod ingest;
pub mod net;
pub mod shutdown;
pub mod storage;
pub mod wire;

pub use config::{
    BackendKind, ConfigError, DeviceConfig, GatewayConfig, ListenConfig, MqttConfig, StorageConfig,
};
pub use daemon::{Daemon, DaemonError, DaemonReport};
pub use ingest::{IngestError, IngestSnapshot, IngestStats, Ingestor, PairingPolicy};
pub use shutdown::{install_signal_handlers, Shutdown};
pub use storage::{
    lock_storage, packet_timestamp, shared_storage, InMemoryBackend, SharedStorage, StorageBackend,
    StorageError, StoredPacket,
};
pub use wire::{decode_frame, encode_frame, Frame, WireError};

#[cfg(feature = "sqlite")]
pub use storage::SqliteBackend;

#[cfg(feature = "influxdb")]
pub use influx::InfluxBackend;

/// Postcard codec re-exported from `tpt-biosig-link` so downstream users do not
/// need a direct dependency on the link crate.
pub use tpt_biosig_link::{decode, encode, MAX_PACKET_BYTES};
