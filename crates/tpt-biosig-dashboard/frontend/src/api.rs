//! Typed client for the dashboard REST + WebSocket API.
//!
//! Mirrors the server-side DTOs in `tpt-biosig-dashboard` (`api::PacketsResponse`,
//! `store::SessionMeta`, `frames::FrameView`, `live::LiveEvent`). The packet
//! enum is mirrored structurally rather than depending on `tpt-biosig-core`, so
//! the frontend stays a leaf crate that compiles for `wasm32-unknown-unknown`
//! without pulling the `no_std` workspace in.

use gloo_net::http::Request;
use serde::{Deserialize, Serialize};

/// Base URL of the API (same origin as the served assets).
pub const API_BASE: &str = "/api";

/// Errors surfaced by the client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApiError {
    /// Transport/network failure.
    Network(String),
    /// Non-2xx response.
    Status(u16, String),
    /// Response body could not be decoded.
    Decode(String),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::Network(m) => write!(f, "network error: {m}"),
            ApiError::Status(c, m) => write!(f, "HTTP {c}: {m}"),
            ApiError::Decode(m) => write!(f, "decode error: {m}"),
        }
    }
}

/// Session metadata (`store::SessionMeta`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionMeta {
    /// Session id.
    pub id: String,
    /// Human-readable label.
    pub label: String,
    /// Subject pseudonym.
    pub subject: String,
    /// Creation time (microseconds since the Unix epoch).
    pub created_us: u64,
    /// Whether the session still accepts packets.
    pub active: bool,
    /// Packets stored so far.
    pub packet_count: usize,
    /// Modalities present in the session.
    pub modalities: Vec<String>,
}

/// One raw sample, mirroring `tpt_biosig_core::raw::BiometricPacket`
/// (externally tagged, matching serde's default enum representation).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum BiometricPacket {
    /// Photoplethysmography sample.
    Ppg(PpgRawSample),
    /// Inertial measurement.
    Imu(ImuVector),
    /// Pupillometry metrics.
    Pupil(PupilMetrics),
    /// Bioimpedance measurement.
    Impedance(ImpedanceMeasurement),
    /// Ultrasound I/Q frame.
    Ultrasound(UltrasoundFrame),
    /// Near-infrared image.
    Nir(NirImage),
}

impl BiometricPacket {
    /// Canonical modality name.
    pub fn modality(&self) -> &'static str {
        match self {
            BiometricPacket::Ppg(_) => "ppg",
            BiometricPacket::Imu(_) => "imu",
            BiometricPacket::Pupil(_) => "pupil",
            BiometricPacket::Impedance(_) => "impedance",
            BiometricPacket::Ultrasound(_) => "ultrasound",
            BiometricPacket::Nir(_) => "nir",
        }
    }

    /// Packet timestamp in microseconds where the modality carries one.
    pub fn timestamp_us(&self) -> u64 {
        match self {
            BiometricPacket::Ppg(s) => s.timestamp_us,
            BiometricPacket::Imu(s) => s.timestamp_us,
            BiometricPacket::Pupil(s) => s.timestamp_us,
            BiometricPacket::Ultrasound(s) => s.timestamp_us,
            BiometricPacket::Impedance(_) | BiometricPacket::Nir(_) => 0,
        }
    }
}

/// Red/IR photoplethysmography sample.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PpgRawSample {
    /// Red channel counts.
    pub red: u32,
    /// Infrared channel counts.
    pub ir: u32,
    /// Sample time (microseconds).
    pub timestamp_us: u64,
}

/// Six-axis inertial sample.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImuVector {
    /// Acceleration X (m/s²).
    pub ax: f32,
    /// Acceleration Y (m/s²).
    pub ay: f32,
    /// Acceleration Z (m/s²).
    pub az: f32,
    /// Angular rate X (rad/s).
    pub gx: f32,
    /// Angular rate Y (rad/s).
    pub gy: f32,
    /// Angular rate Z (rad/s).
    pub gz: f32,
    /// Sample time (microseconds).
    pub timestamp_us: u64,
}

/// Pupil centroid/radius metrics.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PupilMetrics {
    /// Centroid X (pixels).
    pub centroid_x: f32,
    /// Centroid Y (pixels).
    pub centroid_y: f32,
    /// Radius (pixels).
    pub radius: f32,
    /// Sample time (microseconds).
    pub timestamp_us: u64,
}

/// Single-frequency bioimpedance measurement.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImpedanceMeasurement {
    /// Excitation frequency (Hz).
    pub freq_hz: f32,
    /// Impedance magnitude (ohm).
    pub magnitude: f32,
    /// Phase angle (degrees).
    pub phase_deg: f32,
    /// Driven electrode pair.
    pub electrode_pair: (u8, u8),
}

/// Complex I/Q sample.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Complex32 {
    /// Real part.
    pub re: f32,
    /// Imaginary part.
    pub im: f32,
}

/// Ultrasound I/Q frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UltrasoundFrame {
    /// I/Q samples along one scanline.
    pub iq_data: Vec<Complex32>,
    /// Frame time (microseconds).
    pub timestamp_us: u64,
}

/// Grayscale NIR image.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NirImage {
    /// Row-major 8-bit pixels.
    pub pixels: Vec<u8>,
    /// Image width.
    pub width: u16,
    /// Image height.
    pub height: u16,
}

/// Response of `GET /api/sessions/{id}/packets`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PacketsResponse {
    /// Session id.
    pub session_id: String,
    /// Applied modality filter.
    pub modality: Option<String>,
    /// Number of packets returned.
    pub count: usize,
    /// Packets, oldest first.
    pub packets: Vec<BiometricPacket>,
}

/// Frame payload (`frames::FrameView`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrameView {
    /// Frame kind (`nir`, `bmode`, `eit`, `volume`, `waveform`).
    pub kind: String,
    /// Frame index.
    pub index: usize,
    /// Grid width.
    pub width: u16,
    /// Grid height.
    pub height: u16,
    /// Grid depth (1 for 2D frames).
    pub depth: u16,
    /// Source timestamp (microseconds).
    pub timestamp_us: u64,
    /// Value unit.
    pub units: String,
    /// Minimum value.
    pub min: f32,
    /// Maximum value.
    pub max: f32,
    /// Row-major (then slice-major) values.
    pub values: Vec<f32>,
    /// Optional binary overlay (NIR vein candidates).
    #[serde(default)]
    pub mask: Option<Vec<u8>>,
}

impl FrameView {
    /// Normalise a value into `0.0..=1.0` using the frame's own range.
    pub fn normalize(&self, v: f32) -> f32 {
        let span = self.max - self.min;
        if span.abs() < f32::EPSILON {
            0.0
        } else {
            ((v - self.min) / span).clamp(0.0, 1.0)
        }
    }
}

/// One live WebSocket event (`live::LiveEvent`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveEvent {
    /// Session id.
    pub session_id: String,
    /// Monotonic sequence number.
    pub seq: u64,
    /// Ingest time (microseconds).
    pub received_us: u64,
    /// Modality name.
    pub modality: String,
    /// The packet.
    pub packet: BiometricPacket,
}

/// Successful login response.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoginResponse {
    /// Bearer token.
    pub token: String,
    /// Always `"Bearer"`.
    pub token_type: String,
    /// Token lifetime in seconds.
    pub expires_in: u64,
}

fn net<E: std::fmt::Display>(e: E) -> ApiError {
    ApiError::Network(e.to_string())
}

fn decode<E: std::fmt::Display>(e: E) -> ApiError {
    ApiError::Decode(e.to_string())
}

/// REST client carrying an optional bearer token.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Client {
    /// Bearer token obtained from `POST /api/auth/login`.
    pub token: Option<String>,
}

impl Client {
    /// A client without credentials.
    pub fn new() -> Self {
        Self { token: None }
    }

    /// A client presenting `token` on every request.
    pub fn with_token(token: impl Into<String>) -> Self {
        Self {
            token: Some(token.into()),
        }
    }

    fn get(&self, url: &str) -> Result<Request, ApiError> {
        let mut req = Request::get(url);
        if let Some(t) = &self.token {
            req = req.header("Authorization", &format!("Bearer {t}"));
        }
        Ok(req)
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(&self, url: &str) -> Result<T, ApiError> {
        let resp = self.get(url)?.send().await.map_err(net)?;
        if !resp.ok() {
            return Err(ApiError::Status(resp.status(), resp.status_text()));
        }
        resp.json::<T>().await.map_err(decode)
    }

    /// `POST /api/auth/login`
    pub async fn login(passphrase: &str, subject: &str) -> Result<LoginResponse, ApiError> {
        let body = serde_json::json!({ "passphrase": passphrase, "subject": subject });
        let resp = Request::post(&format!("{API_BASE}/auth/login"))
            .json(&body)
            .map_err(decode)?
            .send()
            .await
            .map_err(net)?;
        if !resp.ok() {
            return Err(ApiError::Status(resp.status(), resp.status_text()));
        }
        resp.json::<LoginResponse>().await.map_err(decode)
    }

    /// `GET /api/sessions`
    pub async fn sessions(&self) -> Result<Vec<SessionMeta>, ApiError> {
        self.get_json(&format!("{API_BASE}/sessions")).await
    }

    /// `POST /api/sessions`
    pub async fn create_session(&self, label: &str, subject: &str) -> Result<SessionMeta, ApiError> {
        let body = serde_json::json!({ "label": label, "subject": subject });
        let mut req = Request::post(&format!("{API_BASE}/sessions"));
        if let Some(t) = &self.token {
            req = req.header("Authorization", &format!("Bearer {t}"));
        }
        let resp = req.json(&body).map_err(decode)?.send().await.map_err(net)?;
        if !resp.ok() {
            return Err(ApiError::Status(resp.status(), resp.status_text()));
        }
        resp.json::<SessionMeta>().await.map_err(decode)
    }

    /// `POST /api/sessions/{id}/close`
    pub async fn close_session(&self, id: &str) -> Result<SessionMeta, ApiError> {
        let mut req = Request::post(&format!("{API_BASE}/sessions/{id}/close"));
        if let Some(t) = &self.token {
            req = req.header("Authorization", &format!("Bearer {t}"));
        }
        let resp = req.send().await.map_err(net)?;
        if !resp.ok() {
            return Err(ApiError::Status(resp.status(), resp.status_text()));
        }
        resp.json::<SessionMeta>().await.map_err(decode)
    }

    /// `GET /api/sessions/{id}/packets?modality=&from=&to=&limit=`
    pub async fn packets(
        &self,
        id: &str,
        modality: Option<&str>,
        from_us: Option<u64>,
        to_us: Option<u64>,
        limit: Option<usize>,
    ) -> Result<PacketsResponse, ApiError> {
        let q = format!(
            "modality={}&from={}&to={}&limit={}",
            modality.unwrap_or(""),
            from_us.map(|v| v.to_string()).unwrap_or_default(),
            to_us.map(|v| v.to_string()).unwrap_or_default(),
            limit.map(|v| v.to_string()).unwrap_or_default(),
        );
        self.get_json(&format!("{API_BASE}/sessions/{id}/packets?{q}"))
            .await
    }

    /// `GET /api/sessions/{id}/frame/{kind}/{index}`
    pub async fn frame(&self, id: &str, kind: &str, index: usize) -> Result<FrameView, ApiError> {
        self.get_json(&format!("{API_BASE}/sessions/{id}/frame/{kind}/{index}"))
            .await
    }

    /// `GET /api/sessions/{id}/fhir` — returns the bundle as pretty JSON text.
    pub async fn fhir_bundle(&self, id: &str) -> Result<String, ApiError> {
        let value: serde_json::Value = self
            .get_json(&format!("{API_BASE}/sessions/{id}/fhir"))
            .await?;
        serde_json::to_string_pretty(&value).map_err(decode)
    }

    /// WebSocket URL for a session's live feed, carrying the token as a query
    /// parameter (browsers cannot set headers on the handshake).
    pub fn live_url(&self, id: &str) -> String {
        let location = web_sys::window()
            .and_then(|w| w.location().host().ok())
            .unwrap_or_else(|| "localhost:8080".to_string());
        let scheme = web_sys::window()
            .and_then(|w| w.location().protocol().ok())
            .map(|p| if p == "https:" { "wss" } else { "ws" })
            .unwrap_or("ws");
        match &self.token {
            Some(t) => format!("{scheme}://{location}{API_BASE}/sessions/{id}/live?token={t}"),
            None => format!("{scheme}://{location}{API_BASE}/sessions/{id}/live"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_json_matches_server_encoding() {
        let json = r#"{"Ppg":{"red":1,"ir":2,"timestamp_us":3}}"#;
        let p: BiometricPacket = serde_json::from_str(json).expect("decode");
        assert_eq!(p.modality(), "ppg");
        assert_eq!(p.timestamp_us(), 3);
    }

    #[test]
    fn frame_normalisation() {
        let f = FrameView {
            kind: "eit".into(),
            index: 0,
            width: 2,
            height: 1,
            depth: 1,
            timestamp_us: 0,
            units: "S/m".into(),
            min: 0.0,
            max: 10.0,
            values: vec![0.0, 10.0],
            mask: None,
        };
        assert_eq!(f.normalize(5.0), 0.5);
        assert_eq!(f.normalize(-1.0), 0.0);
    }
}
</content>
