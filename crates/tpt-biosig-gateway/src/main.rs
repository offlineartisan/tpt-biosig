//! Local ingestion daemon for `tpt-biosig`.
//!
//! Receives postcard-encoded `BiometricPacket`s over BLE GATT notifications and
//! Wi-Fi (TCP/UDP, MQTT-bridge) and persists them through a
//! [`StorageBackend`](tpt_biosig_gateway::StorageBackend). The default build is
//! storage-backend agnostic; SQLite is enabled with the `sqlite` feature,
//! InfluxDB line protocol with `influxdb`.
//!
//! ```text
//! tpt-biosig-gateway --listen-port 7878 --db-backend sqlite --db-url biosig.db
//! tpt-biosig-gateway --config config.toml
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use tpt_biosig_core::raw::{BiometricPacket, PpgRawSample};
use tpt_biosig_gateway::config::{BackendKind, GatewayConfig};
use tpt_biosig_gateway::storage::packet_timestamp;
use tpt_biosig_gateway::{daemon, influx, install_signal_handlers, Shutdown};
use tracing_subscriber::EnvFilter;

/// Command-line interface of the gateway daemon.
///
/// Precedence for overlapping settings is: CLI flag > `config.toml` > default.
#[derive(Parser, Debug)]
#[command(
    name = "tpt-biosig-gateway",
    version,
    about = "Local biometric ingestion daemon"
)]
struct Cli {
    /// TCP/UDP port to listen on for Wi-Fi/MQTT-ingested postcard frames
    /// (default 7878).
    #[arg(long, value_name = "PORT")]
    listen_port: Option<u16>,

    /// Storage backend to use.
    #[arg(long, value_enum, value_name = "BACKEND")]
    db_backend: Option<BackendKind>,

    /// Database URL: SQLite file path or InfluxDB base URL.
    #[arg(long, value_name = "URL")]
    db_url: Option<String>,

    /// Path to a `config.toml` (device pairing, topic subscriptions).
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Address to bind the listeners to (default 0.0.0.0).
    #[arg(long, value_name = "ADDR")]
    bind: Option<String>,

    /// Log filter, `RUST_LOG` syntax. `RUST_LOG` itself takes precedence.
    #[arg(long, default_value = "info", value_name = "FILTER")]
    log_level: String,

    /// Push one synthetic packet through the pipeline at start-up.
    #[arg(long)]
    self_test: bool,

    /// Print the effective configuration and exit.
    #[arg(long)]
    print_config: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(cli.log_level.clone()));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let mut cfg = match GatewayConfig::load_optional(cli.config.as_deref()) {
        Ok(c) => c,
        Err(e) => {
            tracing::error!(error = %e, "cannot load configuration");
            return ExitCode::FAILURE;
        }
    };
    if let Some(port) = cli.listen_port {
        cfg.set_listen_port(port);
    }
    if let Some(backend) = cli.db_backend {
        cfg.set_backend(backend);
    }
    if let Some(url) = cli.db_url.clone() {
        cfg.set_db_url(url);
    }
    if let Some(bind) = cli.bind.clone() {
        cfg.set_bind(bind);
    }

    if cli.print_config {
        match cfg.to_toml_string() {
            Ok(text) => {
                tracing::info!("effective configuration:\n{text}");
                return ExitCode::SUCCESS;
            }
            Err(e) => {
                tracing::error!(error = %e, "cannot render configuration");
                return ExitCode::FAILURE;
            }
        }
    }

    tracing::info!(
        backend = %cfg.storage.backend,
        bind = %cfg.listen.bind,
        port = cfg.listen.port,
        devices = cfg.devices.len(),
        "tpt-biosig gateway starting"
    );

    let shutdown = Shutdown::new();
    if let Err(e) = install_signal_handlers(&shutdown) {
        tracing::warn!(error = %e, "cannot install SIGTERM/SIGINT handler");
    }

    let gateway = match daemon::Daemon::start(&cfg, shutdown.clone()) {
        Ok(d) => d,
        Err(e) => {
            tracing::error!(error = %e, "gateway failed to start");
            return ExitCode::FAILURE;
        }
    };
    for (kind, addr) in gateway.listener_addrs() {
        tracing::info!(kind, %addr, "listening");
    }

    if cli.self_test {
        let sample = BiometricPacket::Ppg(PpgRawSample::new(10, 20, 1234));
        if let Some(line) = influx::to_line_protocol(
            &sample,
            "self-test",
            packet_timestamp(&sample).saturating_mul(1_000) as i64,
        ) {
            tracing::debug!(%line, "line protocol preview");
        }
        match gateway.ingestor().ingest_packet("self-test", &sample) {
            Ok(()) => tracing::info!("self-test packet stored"),
            Err(e) => tracing::error!(error = %e, "self-test packet rejected"),
        }
    }

    gateway.wait();
    let report = gateway.stop();
    if report.ingest.errors > 0 {
        tracing::warn!(errors = report.ingest.errors, "finished with ingest errors");
    }
    ExitCode::SUCCESS
}
