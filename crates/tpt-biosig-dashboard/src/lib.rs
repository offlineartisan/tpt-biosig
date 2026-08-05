//! `tpt-biosig-dashboard` — analytics & visualization backend (Phase 9).
//!
//! An [Axum](https://docs.rs/axum) application that exposes recorded
//! [`BiometricPacket`](tpt_biosig_core::raw::BiometricPacket) sessions over
//! REST, streams live packets over WebSocket, exports FHIR R5 bundles and
//! serves the WASM frontend's static assets.
//!
//! # Layout
//!
//! * [`auth`] — Argon2id-derived key + HMAC-SHA256 bearer tokens.
//! * [`storage`] — the packet-persistence contract, mirroring
//!   `tpt_biosig_gateway::storage::StorageBackend`, with an in-memory
//!   implementation used by default and by tests.
//! * [`gateway_backend`] — adapter reusing the **gateway's** SQLite / InfluxDB
//!   backends; compiled with the `gateway`, `sqlite` or `influxdb` features.
//! * [`store`] — session registry and session-scoped queries on top of a
//!   backend.
//! * [`frames`] — imaging/derived frame extraction (NIR, B-mode, EIT, volume,
//!   waveform).
//! * [`fhir`] — FHIR R5 `Bundle` export.
//! * [`live`] — broadcast hub and the WebSocket endpoint.
//! * [`api`] — handlers, error mapping, auth middleware and [`api::build_router`].
//!
//! # Example
//!
//! ```no_run
//! use tpt_biosig_dashboard::{AppState, DashboardConfig};
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let state = AppState::in_memory(DashboardConfig::default(), "passphrase")?;
//! let app = tpt_biosig_dashboard::router(state);
//! let listener = tokio::net::TcpListener::bind("127.0.0.1:8080").await?;
//! axum::serve(listener, app).await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use tpt_biosig_core::raw::BiometricPacket;

pub mod api;
pub mod auth;
pub mod fhir;
pub mod frames;
#[cfg(feature = "gateway")]
pub mod gateway_backend;
pub mod live;
pub mod storage;
pub mod store;

pub use api::{build_router, ApiError};
pub use auth::{AuthError, AuthService, TokenClaims};
pub use frames::{FrameKind, FrameView};
pub use live::{LiveEvent, LiveHub};
pub use storage::{InMemoryBackend, StorageBackend, StorageError, StoredPacket};
pub use store::{
    seed_demo_session, BackendSessionStore, MemorySessionStore, PacketQuery, SessionMeta,
    SessionStore, StoreError,
};

/// Default TCP bind address for the dashboard server.
pub const DEFAULT_BIND: &str = "127.0.0.1:8080";
/// Default directory served for the WASM frontend.
pub const DEFAULT_STATIC_DIR: &str = "crates/tpt-biosig-dashboard/static";

/// Runtime configuration for the dashboard application.
#[derive(Clone, Debug)]
pub struct DashboardConfig {
    /// Directory containing the built WASM frontend (`index.html`, `*.wasm`).
    pub static_dir: PathBuf,
    /// When `true`, every `/api/*` route except `health` and `auth/login`
    /// requires a valid bearer token.
    pub require_auth: bool,
    /// Maximum resources emitted by a FHIR export.
    pub max_export_observations: usize,
    /// Per-subscriber buffer size for the live WebSocket channel.
    pub live_channel_capacity: usize,
}

impl Default for DashboardConfig {
    fn default() -> Self {
        Self {
            static_dir: PathBuf::from(DEFAULT_STATIC_DIR),
            require_auth: false,
            max_export_observations: fhir::DEFAULT_MAX_OBSERVATIONS,
            live_channel_capacity: live::DEFAULT_CHANNEL_CAPACITY,
        }
    }
}

impl DashboardConfig {
    /// Set the static asset directory.
    #[must_use]
    pub fn with_static_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.static_dir = dir.into();
        self
    }

    /// Enable or disable bearer-token enforcement.
    #[must_use]
    pub fn with_auth(mut self, require_auth: bool) -> Self {
        self.require_auth = require_auth;
        self
    }
}

/// Shared application state injected into every handler.
#[derive(Clone)]
pub struct AppState {
    /// Session-scoped storage.
    pub store: Arc<dyn SessionStore>,
    /// Token issuer/verifier.
    pub auth: Arc<AuthService>,
    /// Live packet broadcast hub.
    pub hub: LiveHub,
    /// Runtime configuration.
    pub config: Arc<DashboardConfig>,
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppState")
            .field("config", &self.config)
            .field("subscribers", &self.hub.subscriber_count())
            .finish_non_exhaustive()
    }
}

impl AppState {
    /// Assemble state from an existing store and auth service.
    #[must_use]
    pub fn new(config: DashboardConfig, store: Arc<dyn SessionStore>, auth: AuthService) -> Self {
        let hub = LiveHub::new(config.live_channel_capacity);
        Self {
            store,
            auth: Arc::new(auth),
            hub,
            config: Arc::new(config),
        }
    }

    /// Convenience constructor using the in-memory store (the default backend
    /// and the one used by tests).
    ///
    /// # Errors
    /// Propagates [`AuthError`] if Argon2 key derivation fails.
    pub fn in_memory(config: DashboardConfig, passphrase: &str) -> Result<Self, AuthError> {
        let auth = AuthService::new(passphrase)?;
        Ok(Self::new(
            config,
            Arc::new(BackendSessionStore::in_memory()),
            auth,
        ))
    }

    /// Persist a packet and publish it to live subscribers.
    ///
    /// This is the single ingest path shared by `POST .../packets` and the
    /// WebSocket receive loop.
    ///
    /// # Errors
    /// [`StoreError`] when the session is unknown or the backend write fails.
    pub fn ingest(&self, session_id: &str, packet: &BiometricPacket) -> Result<(), StoreError> {
        self.store.append_packet(session_id, packet)?;
        self.hub.publish(session_id, packet);
        Ok(())
    }
}

/// Build the Axum [`Router`] for `state`. Alias of [`api::build_router`].
#[must_use]
pub fn router(state: AppState) -> Router {
    api::build_router(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tpt_biosig_core::raw::PpgRawSample;

    #[tokio::test(flavor = "multi_thread")]
    async fn ingest_writes_and_publishes() {
        let state = AppState::in_memory(DashboardConfig::default(), "pw").expect("state");
        state
            .store
            .create_session("s1", "l", "subj")
            .expect("create");
        let mut rx = state.hub.subscribe();
        let pkt = BiometricPacket::Ppg(PpgRawSample::new(1, 2, 3));
        state.ingest("s1", &pkt).expect("ingest");
        assert_eq!(state.store.get_session("s1").expect("meta").packet_count, 1);
        assert_eq!(rx.recv().await.expect("event").packet, pkt);
    }

    #[test]
    fn config_builders() {
        let c = DashboardConfig::default()
            .with_static_dir("/tmp/assets")
            .with_auth(true);
        assert!(c.require_auth);
        assert_eq!(c.static_dir, PathBuf::from("/tmp/assets"));
    }
}
