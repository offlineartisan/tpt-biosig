//! `tpt-biosig-dashboard` binary — serves the Axum REST/WebSocket API and the
//! WASM frontend assets.
//!
//! ```text
//! tpt-biosig-dashboard --bind 127.0.0.1:8080 --passphrase secret --seed
//! ```
//!
//! The storage backend mirrors the gateway's feature flags: the default build
//! keeps everything in memory, `--features sqlite` enables `--db-backend
//! sqlite --db-url <dir>` and `--features influxdb` enables `--db-backend
//! influxdb --db-url <url>`.

use std::sync::Arc;

use clap::Parser;
use tpt_biosig_dashboard::store::BackendSessionStore;
use tpt_biosig_dashboard::{
    seed_demo_session, AppState, AuthService, DashboardConfig, SessionStore, DEFAULT_BIND,
    DEFAULT_STATIC_DIR,
};

#[derive(Parser, Debug)]
#[command(
    name = "tpt-biosig-dashboard",
    about = "Analytics & visualization dashboard for tpt-biosig"
)]
struct Cli {
    /// Address to bind the HTTP server to.
    #[arg(long, default_value = DEFAULT_BIND)]
    bind: String,

    /// Directory containing the built WASM frontend.
    #[arg(long, default_value = DEFAULT_STATIC_DIR)]
    static_dir: String,

    /// Operator passphrase used to derive the Argon2 session key.
    #[arg(long, env = "TPT_DASHBOARD_PASSPHRASE", default_value = "change-me")]
    passphrase: String,

    /// Require a bearer token on every `/api` route.
    #[arg(long, default_value_t = false)]
    require_auth: bool,

    /// Storage backend.
    #[arg(long, value_enum, default_value_t = BackendArg::Memory)]
    db_backend: BackendArg,

    /// Database location (SQLite directory or InfluxDB URL).
    #[arg(long)]
    db_url: Option<String>,

    /// Seed a synthetic demo session on startup.
    #[arg(long, default_value_t = false)]
    seed: bool,
}

/// Storage backends selectable at run time; the non-memory variants require
/// the matching Cargo feature (same flags as the gateway) and are served by
/// the gateway's own `StorageBackend` implementations.
#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum BackendArg {
    /// In-process store (default; also used by tests).
    Memory,
    /// SQLite, via the gateway's `SqliteBackend`.
    #[cfg(feature = "sqlite")]
    Sqlite,
    /// InfluxDB line protocol, via the gateway's `InfluxBackend`.
    #[cfg(feature = "influxdb")]
    Influxdb,
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();

    let store: Arc<dyn SessionStore> = match cli.db_backend {
        BackendArg::Memory => Arc::new(BackendSessionStore::in_memory()),
        #[cfg(feature = "sqlite")]
        BackendArg::Sqlite => {
            let path = cli
                .db_url
                .clone()
                .ok_or("sqlite backend requires --db-url <path>")?;
            Arc::new(BackendSessionStore::sqlite(&path)?)
        }
        #[cfg(feature = "influxdb")]
        BackendArg::Influxdb => {
            let url = cli
                .db_url
                .clone()
                .ok_or("influxdb backend requires --db-url <url>")?;
            Arc::new(BackendSessionStore::influxdb(&url)?)
        }
    };
    let backend_name = store.backend_name();

    let config = DashboardConfig::default()
        .with_static_dir(&cli.static_dir)
        .with_auth(cli.require_auth);

    let auth = AuthService::new(&cli.passphrase)?;
    let state = AppState::new(config, store, auth);

    if cli.seed {
        match seed_demo_session(state.store.as_ref(), "demo", 256) {
            Ok(meta) => {
                tracing::info!(session = %meta.id, packets = meta.packet_count, "seeded demo session")
            }
            Err(e) => tracing::warn!(error = %e, "demo seed failed"),
        }
    }

    let app = tpt_biosig_dashboard::router(state);
    let listener = tokio::net::TcpListener::bind(&cli.bind).await?;
    tracing::info!(
        address = %listener.local_addr()?,
        backend = backend_name,
        static_dir = %cli.static_dir,
        auth = cli.require_auth,
        "tpt-biosig dashboard listening"
    );

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

/// Resolve when the process receives Ctrl-C.
async fn shutdown_signal() {
    if tokio::signal::ctrl_c().await.is_ok() {
        tracing::info!("shutdown signal received");
    }
}
