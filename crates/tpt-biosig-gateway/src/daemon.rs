//! Daemon orchestration: open the backend, start the listeners, run until the
//! shutdown flag is set, then flush and report.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::ble::{self, BleStats};
use crate::config::GatewayConfig;
use crate::ingest::{IngestSnapshot, Ingestor};
use crate::net::{self, ListenerHandle};
use crate::shutdown::Shutdown;
use crate::storage::{self, lock_storage, SharedStorage, StorageError};

/// Errors that abort daemon start-up.
#[derive(Debug)]
#[non_exhaustive]
pub enum DaemonError {
    /// The configured storage backend could not be opened.
    Storage(StorageError),
    /// A listener socket could not be bound.
    Bind(String),
}

impl fmt::Display for DaemonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DaemonError::Storage(e) => write!(f, "{e}"),
            DaemonError::Bind(m) => write!(f, "listener bind failed: {m}"),
        }
    }
}

impl std::error::Error for DaemonError {}

impl From<StorageError> for DaemonError {
    fn from(e: StorageError) -> Self {
        DaemonError::Storage(e)
    }
}

/// Summary returned when the daemon stops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DaemonReport {
    /// Ingestion counters across all listeners.
    pub ingest: IngestSnapshot,
    /// BLE listener counters (zeroed when no radio is available).
    pub ble: BleStats,
    /// Packets held by the backend at shutdown.
    pub stored: usize,
}

/// A configured, running gateway.
pub struct Daemon {
    ingestor: Arc<Ingestor>,
    listeners: Vec<ListenerHandle>,
    shutdown: Shutdown,
    ble: BleStats,
}

impl Daemon {
    /// Open the backend from `cfg` and bind the enabled listeners.
    pub fn start(cfg: &GatewayConfig, shutdown: Shutdown) -> Result<Self, DaemonError> {
        let backend = storage::open_backend(&cfg.storage)?;
        tracing::info!(backend = backend.name(), "storage backend ready");
        let storage = storage::shared_storage_boxed(backend);
        Self::start_with_storage(cfg, storage, shutdown)
    }

    /// Bind the listeners against a caller-provided store (used by tests).
    pub fn start_with_storage(
        cfg: &GatewayConfig,
        storage: SharedStorage,
        shutdown: Shutdown,
    ) -> Result<Self, DaemonError> {
        let ingestor = Arc::new(Ingestor::with_config(storage, cfg));

        let topics = cfg.topic_subscriptions();
        if !topics.is_empty() {
            tracing::info!(?topics, "MQTT topic subscriptions configured");
        }
        for device in cfg.devices.iter().filter(|d| d.paired) {
            tracing::info!(
                id = %device.id,
                name = device.name.as_deref().unwrap_or("-"),
                ble = device.ble_address.as_deref().unwrap_or("-"),
                "paired device"
            );
        }

        let addr = cfg.listen.socket_addr();
        let mut listeners = Vec::new();
        if cfg.listen.tcp {
            let h = net::spawn_tcp_listener(addr, Arc::clone(&ingestor), shutdown.clone())
                .map_err(|e| DaemonError::Bind(format!("tcp {addr}: {e}")))?;
            listeners.push(h);
        }
        if cfg.listen.udp {
            let h = net::spawn_udp_listener(addr, Arc::clone(&ingestor), shutdown.clone())
                .map_err(|e| DaemonError::Bind(format!("udp {addr}: {e}")))?;
            listeners.push(h);
        }

        // BLE: this build ships no radio driver, so record the condition and
        // keep the socket listeners serving.
        let ble = match ble::open_default_transport() {
            Ok(_) => BleStats::default(),
            Err(e) => {
                tracing::debug!(error = %e, "no BLE transport");
                ble::note_listener_unavailable();
                BleStats::default()
            }
        };

        Ok(Self {
            ingestor,
            listeners,
            shutdown,
            ble,
        })
    }

    /// The ingestion funnel, so embedders can feed simulated data in.
    pub fn ingestor(&self) -> Arc<Ingestor> {
        Arc::clone(&self.ingestor)
    }

    /// Storage handle shared with the listeners.
    pub fn storage(&self) -> SharedStorage {
        self.ingestor.storage()
    }

    /// Addresses actually bound, as `(kind, addr)` pairs.
    pub fn listener_addrs(&self) -> Vec<(&'static str, std::net::SocketAddr)> {
        self.listeners
            .iter()
            .map(|l| (l.kind(), l.local_addr()))
            .collect()
    }

    /// Block until shutdown is requested, logging progress periodically.
    pub fn wait(&self) {
        let mut last = IngestSnapshot::default();
        while !self.shutdown.is_triggered() {
            if !self.shutdown.sleep(Duration::from_secs(5)) {
                break;
            }
            let snap = self.ingestor.snapshot();
            if snap != last {
                tracing::info!(
                    frames = snap.frames,
                    packets = snap.packets,
                    rejected = snap.rejected,
                    errors = snap.errors,
                    "ingestion progress"
                );
                last = snap;
            }
        }
    }

    /// Trigger shutdown, join the listener threads and flush the backend.
    pub fn stop(self) -> DaemonReport {
        self.shutdown.trigger();
        for l in self.listeners {
            l.join();
        }
        if let Err(e) = self.ingestor.flush() {
            tracing::error!(error = %e, "flush failed during shutdown");
        }
        let report = DaemonReport {
            ingest: self.ingestor.snapshot(),
            ble: self.ble,
            stored: lock_storage(&self.ingestor.storage()).count(),
        };
        tracing::info!(
            frames = report.ingest.frames,
            packets = report.ingest.packets,
            rejected = report.ingest.rejected,
            errors = report.ingest.errors,
            stored = report.stored,
            "gateway stopped"
        );
        report
    }
}

/// Start the daemon, run it until `shutdown`, then stop it.
pub fn run(cfg: &GatewayConfig, shutdown: Shutdown) -> Result<DaemonReport, DaemonError> {
    let daemon = Daemon::start(cfg, shutdown)?;
    for (kind, addr) in daemon.listener_addrs() {
        tracing::info!(kind, %addr, "listening");
    }
    daemon.wait();
    Ok(daemon.stop())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ListenConfig;

    fn ephemeral_cfg() -> GatewayConfig {
        GatewayConfig {
            listen: ListenConfig {
                bind: "127.0.0.1".into(),
                port: 0,
                tcp: true,
                udp: true,
            },
            ..Default::default()
        }
    }

    #[test]
    fn starts_and_stops_gracefully() {
        let sd = Shutdown::new();
        let daemon = Daemon::start(&ephemeral_cfg(), sd.clone()).expect("start");
        assert_eq!(daemon.listener_addrs().len(), 2);
        let ing = daemon.ingestor();
        ing.ingest_packet(
            "sim",
            &tpt_biosig_core::raw::BiometricPacket::Ppg(
                tpt_biosig_core::raw::PpgRawSample::new(1, 2, 3),
            ),
        )
        .unwrap();
        sd.trigger();
        let report = daemon.stop();
        assert_eq!(report.ingest.packets, 1);
        assert_eq!(report.stored, 1);
    }

    #[test]
    fn run_returns_when_shutdown_is_pre_triggered() {
        let sd = Shutdown::new();
        sd.trigger();
        let report = run(&ephemeral_cfg(), sd).expect("run");
        assert_eq!(report.ingest.packets, 0);
    }
}
