//! Session-scoped view over a [`StorageBackend`].
//!
//! The REST API is session-oriented while the storage contract (shared with
//! the gateway, see [`crate::storage`]) is device-oriented. This module bridges
//! the two: a session id *is* the backend's `device_id`, and the session
//! registry adds the metadata the UI needs (label, subject, packet count,
//! observed modalities) plus modality/limit filtering that the range query
//! cannot express.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, RwLock};

use serde::{Deserialize, Serialize};
use tpt_biosig_core::raw::BiometricPacket;

use crate::storage::{modality_name, InMemoryBackend, StorageBackend, StorageError, MODALITIES};

/// Errors returned by a [`SessionStore`].
#[derive(Debug)]
pub enum StoreError {
    /// No session with the requested id exists.
    UnknownSession(String),
    /// A session with the requested id already exists.
    DuplicateSession(String),
    /// The underlying storage backend failed.
    Backend(StorageError),
    /// A store lock was poisoned by a panicking writer.
    Poisoned,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::UnknownSession(id) => write!(f, "unknown session '{id}'"),
            StoreError::DuplicateSession(id) => write!(f, "session '{id}' already exists"),
            StoreError::Backend(e) => write!(f, "{e}"),
            StoreError::Poisoned => f.write_str("storage lock poisoned"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<StorageError> for StoreError {
    fn from(e: StorageError) -> Self {
        StoreError::Backend(e)
    }
}

/// Canonical lowercase modality name for a packet (re-exported from
/// [`crate::storage`] for convenience).
#[must_use]
pub fn modality_of(p: &BiometricPacket) -> &'static str {
    modality_name(p)
}

/// Metadata describing one recording session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionMeta {
    /// Stable session identifier used in URLs and as the backend `device_id`.
    pub id: String,
    /// Human-readable label.
    pub label: String,
    /// Subject/device pseudonym (never a real patient identifier).
    pub subject: String,
    /// Creation time, microseconds since the Unix epoch.
    pub created_us: u64,
    /// `true` while the session is accepting new packets.
    pub active: bool,
    /// Number of packets appended to this session.
    pub packet_count: usize,
    /// Sorted list of modalities observed in the session.
    pub modalities: Vec<String>,
}

/// A parsed, typed `?modality=&from=&to=&limit=` query.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PacketQuery {
    /// Restrict results to one modality (see [`MODALITIES`]).
    pub modality: Option<String>,
    /// Inclusive lower bound on the packet timestamp (microseconds).
    pub from_us: Option<u64>,
    /// Inclusive upper bound on the packet timestamp (microseconds).
    pub to_us: Option<u64>,
    /// Maximum number of packets to return (the most recent are kept).
    pub limit: Option<usize>,
}

impl PacketQuery {
    /// A query matching every packet in a session.
    #[must_use]
    pub fn all() -> Self {
        Self::default()
    }

    /// Restrict the query to one modality.
    #[must_use]
    pub fn with_modality(mut self, modality: impl Into<String>) -> Self {
        self.modality = Some(modality.into());
        self
    }

    /// Restrict the query to an inclusive timestamp range (microseconds).
    #[must_use]
    pub fn with_range(mut self, from_us: u64, to_us: u64) -> Self {
        self.from_us = Some(from_us);
        self.to_us = Some(to_us);
        self
    }

    /// Cap the number of returned packets.
    #[must_use]
    pub fn with_limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    /// `true` if `packet` satisfies the modality filter.
    #[must_use]
    pub fn matches_modality(&self, packet: &BiometricPacket) -> bool {
        match &self.modality {
            None => true,
            Some(m) => m.eq_ignore_ascii_case(modality_name(packet)),
        }
    }

    /// `true` if `modality` is one of [`MODALITIES`].
    #[must_use]
    pub fn is_known_modality(modality: &str) -> bool {
        MODALITIES.iter().any(|m| m.eq_ignore_ascii_case(modality))
    }
}

/// Session-scoped persistence API consumed by the HTTP/WebSocket layer.
pub trait SessionStore: Send + Sync {
    /// Create a new session.
    ///
    /// # Errors
    /// [`StoreError::DuplicateSession`] or a backend failure.
    fn create_session(
        &self,
        id: &str,
        label: &str,
        subject: &str,
    ) -> Result<SessionMeta, StoreError>;

    /// List all known sessions, oldest first.
    ///
    /// # Errors
    /// A poisoned lock.
    fn list_sessions(&self) -> Result<Vec<SessionMeta>, StoreError>;

    /// Fetch one session's metadata.
    ///
    /// # Errors
    /// [`StoreError::UnknownSession`].
    fn get_session(&self, id: &str) -> Result<SessionMeta, StoreError>;

    /// Mark a session as no longer accepting packets.
    ///
    /// # Errors
    /// [`StoreError::UnknownSession`].
    fn close_session(&self, id: &str) -> Result<SessionMeta, StoreError>;

    /// Append one packet to a session.
    ///
    /// # Errors
    /// [`StoreError::UnknownSession`] or a backend write failure.
    fn append_packet(&self, id: &str, packet: &BiometricPacket) -> Result<(), StoreError>;

    /// Query a session's packets, oldest first.
    ///
    /// # Errors
    /// [`StoreError::UnknownSession`] or a backend query failure.
    fn query_packets(
        &self,
        id: &str,
        query: &PacketQuery,
    ) -> Result<Vec<BiometricPacket>, StoreError>;

    /// Name of the active storage backend (for `/api/health`).
    fn backend_name(&self) -> &'static str;
}

/// A [`SessionStore`] backed by any [`StorageBackend`].
///
/// The backend is shared by every session; packets are separated by the
/// session id written to the backend's `device_id` column.
pub struct BackendSessionStore {
    backend: Mutex<Box<dyn StorageBackend>>,
    sessions: RwLock<BTreeMap<String, Mutex<SessionMeta>>>,
    backend_name: &'static str,
}

impl fmt::Debug for BackendSessionStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackendSessionStore")
            .field("backend", &self.backend_name)
            .finish_non_exhaustive()
    }
}

impl BackendSessionStore {
    /// Wrap an arbitrary backend.
    #[must_use]
    pub fn new(backend: Box<dyn StorageBackend>) -> Self {
        let backend_name = backend.name();
        Self {
            backend: Mutex::new(backend),
            sessions: RwLock::new(BTreeMap::new()),
            backend_name,
        }
    }

    /// In-memory store (default backend; used by tests).
    #[must_use]
    pub fn in_memory() -> Self {
        Self::new(Box::new(InMemoryBackend::new()))
    }

    /// Store backed by the gateway's SQLite implementation.
    ///
    /// # Errors
    /// [`StorageError::Unavailable`] when the database cannot be opened.
    #[cfg(feature = "sqlite")]
    pub fn sqlite(path: &str) -> Result<Self, StorageError> {
        Ok(Self::new(Box::new(
            crate::gateway_backend::GatewayBackend::sqlite(path)?,
        )))
    }

    /// Store backed by the gateway's InfluxDB implementation.
    ///
    /// # Errors
    /// [`StorageError::Unavailable`] when the client cannot be constructed.
    #[cfg(feature = "influxdb")]
    pub fn influxdb(url: &str) -> Result<Self, StorageError> {
        Ok(Self::new(Box::new(
            crate::gateway_backend::GatewayBackend::influxdb(url)?,
        )))
    }

    fn with_meta<R>(
        &self,
        id: &str,
        f: impl FnOnce(&mut SessionMeta) -> Result<R, StoreError>,
    ) -> Result<R, StoreError> {
        let guard = self.sessions.read().map_err(|_| StoreError::Poisoned)?;
        let cell = guard
            .get(id)
            .ok_or_else(|| StoreError::UnknownSession(id.to_string()))?;
        let mut meta = cell.lock().map_err(|_| StoreError::Poisoned)?;
        f(&mut meta)
    }

    fn session_exists(&self, id: &str) -> Result<bool, StoreError> {
        let guard = self.sessions.read().map_err(|_| StoreError::Poisoned)?;
        Ok(guard.contains_key(id))
    }
}

/// Current wall-clock time in microseconds since the Unix epoch.
#[must_use]
pub fn unix_now_us() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}

impl SessionStore for BackendSessionStore {
    fn create_session(
        &self,
        id: &str,
        label: &str,
        subject: &str,
    ) -> Result<SessionMeta, StoreError> {
        let mut guard = self.sessions.write().map_err(|_| StoreError::Poisoned)?;
        if guard.contains_key(id) {
            return Err(StoreError::DuplicateSession(id.to_string()));
        }
        let meta = SessionMeta {
            id: id.to_string(),
            label: label.to_string(),
            subject: subject.to_string(),
            created_us: unix_now_us(),
            active: true,
            packet_count: 0,
            modalities: Vec::new(),
        };
        guard.insert(id.to_string(), Mutex::new(meta.clone()));
        tracing::info!(session = id, backend = self.backend_name, "session created");
        Ok(meta)
    }

    fn list_sessions(&self) -> Result<Vec<SessionMeta>, StoreError> {
        let guard = self.sessions.read().map_err(|_| StoreError::Poisoned)?;
        let mut out = Vec::with_capacity(guard.len());
        for cell in guard.values() {
            let meta = cell.lock().map_err(|_| StoreError::Poisoned)?;
            out.push(meta.clone());
        }
        out.sort_by(|a, b| {
            a.created_us
                .cmp(&b.created_us)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(out)
    }

    fn get_session(&self, id: &str) -> Result<SessionMeta, StoreError> {
        self.with_meta(id, |m| Ok(m.clone()))
    }

    fn close_session(&self, id: &str) -> Result<SessionMeta, StoreError> {
        self.with_meta(id, |m| {
            m.active = false;
            Ok(m.clone())
        })
    }

    fn append_packet(&self, id: &str, packet: &BiometricPacket) -> Result<(), StoreError> {
        if !self.session_exists(id)? {
            return Err(StoreError::UnknownSession(id.to_string()));
        }
        {
            let mut backend = self.backend.lock().map_err(|_| StoreError::Poisoned)?;
            backend.write_packet(id, packet)?;
        }
        self.with_meta(id, |m| {
            m.packet_count += 1;
            let name = modality_name(packet);
            if !m.modalities.iter().any(|x| x == name) {
                m.modalities.push(name.to_string());
                m.modalities.sort();
            }
            Ok(())
        })
    }

    fn query_packets(
        &self,
        id: &str,
        query: &PacketQuery,
    ) -> Result<Vec<BiometricPacket>, StoreError> {
        if !self.session_exists(id)? {
            return Err(StoreError::UnknownSession(id.to_string()));
        }
        let rows = {
            let backend = self.backend.lock().map_err(|_| StoreError::Poisoned)?;
            backend.query_range(
                Some(id),
                query.from_us.unwrap_or(0),
                query.to_us.unwrap_or(u64::MAX),
            )?
        };
        let mut out: Vec<BiometricPacket> = rows
            .into_iter()
            .map(|r| r.packet)
            .filter(|p| query.matches_modality(p))
            .collect();
        if let Some(limit) = query.limit {
            if out.len() > limit {
                out.drain(..out.len() - limit);
            }
        }
        tracing::trace!(
            session = id,
            returned = out.len(),
            modality = ?query.modality,
            "packet query"
        );
        Ok(out)
    }

    fn backend_name(&self) -> &'static str {
        self.backend_name
    }
}

/// Convenience alias for the default (in-memory) store.
pub type MemorySessionStore = BackendSessionStore;

/// Seed a store with a synthetic multi-modal session, useful for demos and
/// tests.
///
/// Creates session `id` and appends `ppg_samples` PPG packets (1 kHz), one IMU
/// vector, a four-pair impedance sweep, one 8x8 NIR frame and one 64-sample
/// ultrasound frame.
///
/// # Errors
/// Propagates [`StoreError`] from session creation or writes.
pub fn seed_demo_session(
    store: &dyn SessionStore,
    id: &str,
    ppg_samples: u32,
) -> Result<SessionMeta, StoreError> {
    use tpt_biosig_core::raw::{
        ImpedanceMeasurement, ImuVector, NirImage, PpgRawSample, UltrasoundFrame,
    };
    use tpt_biosig_math::complex::Complex32;

    store.create_session(id, "demo session", "subject-0001")?;

    for i in 0..ppg_samples {
        let t = 1_000 + u64::from(i) * 1_000;
        let phase = i as f32 * 0.1;
        let red = 100_000.0 + 2_000.0 * phase.sin();
        let ir = 120_000.0 + 2_500.0 * phase.cos();
        store.append_packet(
            id,
            &BiometricPacket::Ppg(PpgRawSample::new(red as u32, ir as u32, t)),
        )?;
    }

    store.append_packet(
        id,
        &BiometricPacket::Imu(ImuVector::new(0.01, -0.02, 9.81, 0.1, 0.0, -0.1, 2_000)),
    )?;

    for pair in 0..4u8 {
        store.append_packet(
            id,
            &BiometricPacket::Impedance(ImpedanceMeasurement {
                freq_hz: 50_000.0,
                magnitude: 480.0 + f32::from(pair) * 12.0,
                phase_deg: -8.0 - f32::from(pair),
                electrode_pair: (pair, (pair + 1) % 4),
            }),
        )?;
    }

    let mut pixels = heapless::Vec::<u8, { tpt_biosig_core::raw::MAX_PIXELS }>::new();
    for y in 0..8u16 {
        for x in 0..8u16 {
            let v = if x == 3 || y == 5 { 40u8 } else { 200u8 };
            let _ = pixels.push(v);
        }
    }
    store.append_packet(
        id,
        &BiometricPacket::Nir(NirImage {
            pixels,
            width: 8,
            height: 8,
        }),
    )?;

    let mut iq = heapless::Vec::<Complex32, { tpt_biosig_core::raw::MAX_SAMPLES }>::new();
    for n in 0..64 {
        let t = n as f32 * 0.05;
        let env = (-t * 0.5).exp();
        let _ = iq.push(Complex32::new(env * t.cos(), env * t.sin()));
    }
    store.append_packet(
        id,
        &BiometricPacket::Ultrasound(UltrasoundFrame {
            iq_data: iq,
            timestamp_us: 3_000,
        }),
    )?;

    store.get_session(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::packet_timestamp;
    use tpt_biosig_core::raw::PpgRawSample;

    #[test]
    fn create_and_list() {
        let store = BackendSessionStore::in_memory();
        store.create_session("s1", "one", "subj").expect("create");
        store.create_session("s2", "two", "subj").expect("create");
        let list = store.list_sessions().expect("list");
        assert_eq!(list.len(), 2);
        assert_eq!(store.backend_name(), "memory");
        assert!(matches!(
            store.create_session("s1", "dup", "subj"),
            Err(StoreError::DuplicateSession(_))
        ));
    }

    #[test]
    fn sessions_are_isolated() {
        let store = BackendSessionStore::in_memory();
        store.create_session("s1", "one", "subj").expect("create");
        store.create_session("s2", "two", "subj").expect("create");
        store
            .append_packet("s1", &BiometricPacket::Ppg(PpgRawSample::new(1, 2, 10)))
            .expect("append");
        assert_eq!(
            store
                .query_packets("s1", &PacketQuery::all())
                .expect("q")
                .len(),
            1
        );
        assert!(store
            .query_packets("s2", &PacketQuery::all())
            .expect("q")
            .is_empty());
    }

    #[test]
    fn append_and_query_modality() {
        let store = BackendSessionStore::in_memory();
        let meta = seed_demo_session(&store, "s1", 5).expect("seed");
        assert_eq!(meta.packet_count, 5 + 1 + 4 + 1 + 1);
        assert_eq!(
            meta.modalities,
            vec!["impedance", "imu", "nir", "ppg", "ultrasound"]
        );
        let ppg = store
            .query_packets("s1", &PacketQuery::all().with_modality("ppg"))
            .expect("query");
        assert_eq!(ppg.len(), 5);
        assert!(ppg.iter().all(|p| modality_of(p) == "ppg"));
    }

    #[test]
    fn query_time_range() {
        let store = BackendSessionStore::in_memory();
        store.create_session("s1", "one", "subj").expect("create");
        for i in 0..10u64 {
            store
                .append_packet(
                    "s1",
                    &BiometricPacket::Ppg(PpgRawSample::new(1, 2, i * 100)),
                )
                .expect("append");
        }
        let q = PacketQuery::all().with_modality("ppg").with_range(300, 600);
        let got = store.query_packets("s1", &q).expect("query");
        assert_eq!(got.len(), 4);
        assert_eq!(packet_timestamp(&got[0]), 300);
        assert_eq!(packet_timestamp(&got[3]), 600);
    }

    #[test]
    fn limit_keeps_most_recent() {
        let store = BackendSessionStore::in_memory();
        store.create_session("s1", "one", "subj").expect("create");
        for i in 0..10u64 {
            store
                .append_packet("s1", &BiometricPacket::Ppg(PpgRawSample::new(1, 2, i)))
                .expect("append");
        }
        let got = store
            .query_packets("s1", &PacketQuery::all().with_limit(3))
            .expect("query");
        assert_eq!(got.len(), 3);
        assert_eq!(packet_timestamp(&got[0]), 7);
    }

    #[test]
    fn unknown_session_errors() {
        let store = BackendSessionStore::in_memory();
        assert!(matches!(
            store.get_session("nope"),
            Err(StoreError::UnknownSession(_))
        ));
        assert!(matches!(
            store.query_packets("nope", &PacketQuery::all()),
            Err(StoreError::UnknownSession(_))
        ));
        assert!(matches!(
            store.append_packet("nope", &BiometricPacket::Ppg(PpgRawSample::new(1, 2, 3))),
            Err(StoreError::UnknownSession(_))
        ));
    }

    #[test]
    fn close_marks_inactive() {
        let store = BackendSessionStore::in_memory();
        store.create_session("s1", "one", "subj").expect("create");
        assert!(!store.close_session("s1").expect("close").active);
        assert!(!store.get_session("s1").expect("get").active);
    }

    #[test]
    fn modality_names_are_known() {
        assert!(PacketQuery::is_known_modality("PPG"));
        assert!(!PacketQuery::is_known_modality("xray"));
    }
}
