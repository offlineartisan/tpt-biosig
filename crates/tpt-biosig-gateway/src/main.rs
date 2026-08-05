//! Local ingestion daemon for `tpt-biosig`.
//!
//! Receives postcard-encoded [`BiometricPacket`]s over BLE GATT and Wi-Fi/MQTT,
//! decrypts (Phase 11), and persists them through a [`StorageBackend`]. The
//! default build is storage-backend agnostic; SQLite is enabled with the
//! `sqlite` feature, InfluxDB line-protocol formatting with `influxdb`.

use clap::Parser;
use tpt_biosig_core::raw::BiometricPacket;
use tpt_biosig_gateway::ble;
use tpt_biosig_gateway::influx::to_line_protocol;
use tpt_biosig_gateway::storage::{packet_timestamp, InMemoryBackend, StorageBackend};
use tpt_biosig_link::{decode, encode};

#[derive(Parser, Debug)]
#[command(name = "tpt-biosig-gateway", about = "Local biometric ingestion daemon")]
struct Cli {
    /// TCP/UDP port to listen on for Wi-Fi/MQTT-ingested postcard frames.
    #[arg(long, default_value_t = 7878)]
    listen_port: u16,

    /// Storage backend to use.
    #[arg(long, value_enum, default_value_t = BackendArg::Memory)]
    db_backend: BackendArg,

    /// Database URL (SQLite path or InfluxDB URL).
    #[arg(long)]
    db_url: Option<String>,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum BackendArg {
    Memory,
    #[cfg(feature = "sqlite")]
    Sqlite,
    #[cfg(feature = "influxdb")]
    Influxdb,
}

fn main() {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();
    tracing::info!(
        backend = ?cli.db_backend,
        port = cli.listen_port,
        "tpt-biosig gateway starting"
    );

    let mut backend: Box<dyn StorageBackend> = match cli.db_backend {
        BackendArg::Memory => Box::new(InMemoryBackend::new()),
        #[cfg(feature = "sqlite")]
        BackendArg::Sqlite => {
            let url = cli.db_url.expect("sqlite backend requires --db-url");
            Box::new(tpt_biosig_gateway::storage::SqliteBackend::open(&url).expect("open sqlite"))
        }
        #[cfg(feature = "influxdb")]
        BackendArg::Influxdb => {
            let url = cli.db_url.expect("influxdb backend requires --db-url");
            Box::new(tpt_biosig_gateway::storage::InfluxBackend::new(url))
        }
    };

    // Example ingestion path: decode a synthetic packet and persist it.
    let sample = BiometricPacket::Ppg(tpt_biosig_core::raw::PpgRawSample::new(10, 20, 1234));
    let mut buf = [0u8; tpt_biosig_link::MAX_PACKET_BYTES];
    let n = encode(&sample, &mut buf).expect("encode");
    let decoded = decode(&buf[..n]).expect("decode");
    let line = to_line_protocol(&decoded, "sim", packet_timestamp(&decoded) as i64);
    if let Some(l) = line {
        tracing::debug!("line protocol: {}", l);
    }
    backend.write_packet(&decoded).expect("write");
    tracing::info!("persisted {} packet(s)", backend.count());

    // In a full deployment the BLE/Wi-Fi listeners (see `ble`) would feed the
    // same `backend` until a SIGTERM-triggered graceful shutdown.
    let _ = cli.listen_port;
    ble::note_listener_unavailable();
}
