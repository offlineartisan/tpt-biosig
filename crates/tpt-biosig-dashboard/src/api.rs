//! HTTP surface: REST handlers, error mapping, auth middleware and router
//! assembly.
//!
//! | Method | Path | Purpose |
//! |---|---|---|
//! | `GET` | `/api/health` | Liveness + build info |
//! | `POST` | `/api/auth/login` | Exchange a passphrase for a bearer token |
//! | `GET` | `/api/auth/verify` | Validate a bearer token, return its claims |
//! | `GET` | `/api/sessions` | List sessions (JSON array) |
//! | `POST` | `/api/sessions` | Create a session |
//! | `GET` | `/api/sessions/{id}` | Session metadata |
//! | `POST` | `/api/sessions/{id}/close` | Stop accepting packets |
//! | `GET` | `/api/sessions/{id}/packets` | Query packets (`?modality=&from=&to=&limit=`) |
//! | `POST` | `/api/sessions/{id}/packets` | Ingest one packet (JSON) |
//! | `GET` | `/api/sessions/{id}/frame/{type}/{index}` | Imaging/derived frame |
//! | `GET` | `/api/sessions/{id}/fhir` | FHIR R5 bundle export |
//! | `GET` | `/api/sessions/{id}/live` | WebSocket live stream |
//! | `GET` | `/*` | Static WASM frontend assets |

use std::str::FromStr;

use axum::extract::{Path, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_status::SetStatus;
use tower_http::trace::TraceLayer;
use tpt_biosig_core::raw::BiometricPacket;

use crate::auth::{AuthError, TokenClaims};
use crate::fhir::export_session_bundle;
use crate::frames::{extract_frame, FrameError, FrameKind, FrameView};
use crate::live::live_ws;
use crate::store::{PacketQuery, SessionMeta, StoreError};
use crate::AppState;

/// Error type returned by every handler; renders as a JSON problem body.
#[derive(Debug)]
pub enum ApiError {
    /// 400 — the request could not be parsed.
    BadRequest(String),
    /// 401 — missing or invalid credentials.
    Unauthorized(String),
    /// 404 — the session, frame or route does not exist.
    NotFound(String),
    /// 409 — the resource already exists.
    Conflict(String),
    /// 500 — the storage backend failed.
    Internal(String),
}

impl ApiError {
    /// HTTP status associated with this error.
    #[must_use]
    pub fn status(&self) -> StatusCode {
        match self {
            ApiError::BadRequest(_) => StatusCode::BAD_REQUEST,
            ApiError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            ApiError::NotFound(_) => StatusCode::NOT_FOUND,
            ApiError::Conflict(_) => StatusCode::CONFLICT,
            ApiError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// Human-readable message.
    #[must_use]
    pub fn message(&self) -> &str {
        match self {
            ApiError::BadRequest(m)
            | ApiError::Unauthorized(m)
            | ApiError::NotFound(m)
            | ApiError::Conflict(m)
            | ApiError::Internal(m) => m,
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.status(), self.message())
    }
}

impl std::error::Error for ApiError {}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = self.status();
        if status.is_server_error() {
            tracing::error!(status = %status, error = self.message(), "request failed");
        } else {
            tracing::debug!(status = %status, error = self.message(), "request rejected");
        }
        let body = Json(json!({
            "error": {
                "status": status.as_u16(),
                "message": self.message(),
            }
        }));
        (status, body).into_response()
    }
}

impl From<StoreError> for ApiError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::UnknownSession(_) => ApiError::NotFound(e.to_string()),
            StoreError::DuplicateSession(_) => ApiError::Conflict(e.to_string()),
            StoreError::Backend(_) | StoreError::Poisoned => ApiError::Internal(e.to_string()),
        }
    }
}

impl From<FrameError> for ApiError {
    fn from(e: FrameError) -> Self {
        match e {
            FrameError::Store(s) => ApiError::from(s),
            FrameError::OutOfRange { .. } | FrameError::NoData(_) => {
                ApiError::NotFound(e.to_string())
            }
        }
    }
}

impl From<AuthError> for ApiError {
    fn from(e: AuthError) -> Self {
        ApiError::Unauthorized(e.to_string())
    }
}

/// Raw `?modality=&from=&to=&limit=` parameters.
///
/// All fields are captured as strings so that empty values (`?from=&to=`, as
/// produced by the frontend when a range is unset) are treated as "absent"
/// rather than as a parse error.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct PacketQueryParams {
    /// Modality filter (`ppg`, `imu`, `pupil`, `impedance`, `ultrasound`, `nir`).
    #[serde(default)]
    pub modality: Option<String>,
    /// Inclusive lower timestamp bound, microseconds.
    #[serde(default)]
    pub from: Option<String>,
    /// Inclusive upper timestamp bound, microseconds.
    #[serde(default)]
    pub to: Option<String>,
    /// Maximum number of packets to return.
    #[serde(default)]
    pub limit: Option<String>,
}

fn parse_opt<T: FromStr>(name: &str, raw: &Option<String>) -> Result<Option<T>, ApiError> {
    match raw.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(v) => v
            .parse::<T>()
            .map(Some)
            .map_err(|_| ApiError::BadRequest(format!("invalid '{name}' parameter: '{v}'"))),
    }
}

impl PacketQueryParams {
    /// Convert to a typed [`PacketQuery`].
    ///
    /// # Errors
    /// [`ApiError::BadRequest`] when a numeric parameter is not a valid `u64`
    /// or the modality is unknown.
    pub fn to_query(&self) -> Result<PacketQuery, ApiError> {
        let modality = match self.modality.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(m) => {
                if !PacketQuery::is_known_modality(m) {
                    return Err(ApiError::BadRequest(format!("unknown modality '{m}'")));
                }
                Some(m.to_ascii_lowercase())
            }
        };
        Ok(PacketQuery {
            modality,
            from_us: parse_opt("from", &self.from)?,
            to_us: parse_opt("to", &self.to)?,
            limit: parse_opt("limit", &self.limit)?,
        })
    }
}

/// Body of `POST /api/auth/login`.
#[derive(Clone, Debug, Deserialize)]
pub struct LoginRequest {
    /// Operator passphrase.
    pub passphrase: String,
    /// Optional subject label recorded in the token claims.
    #[serde(default)]
    pub subject: Option<String>,
}

/// Body of a successful login.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LoginResponse {
    /// Bearer token.
    pub token: String,
    /// Token type (always `"Bearer"`).
    pub token_type: String,
    /// Lifetime in seconds.
    pub expires_in: u64,
}

/// Body of `POST /api/sessions`.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct CreateSessionRequest {
    /// Explicit id; generated from the current time when omitted.
    #[serde(default)]
    pub id: Option<String>,
    /// Human-readable label.
    #[serde(default)]
    pub label: Option<String>,
    /// Subject pseudonym.
    #[serde(default)]
    pub subject: Option<String>,
}

/// Response of `GET /api/sessions/{id}/packets`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PacketsResponse {
    /// Session id echoed back.
    pub session_id: String,
    /// Modality filter that was applied, if any.
    pub modality: Option<String>,
    /// Number of packets returned.
    pub count: usize,
    /// The packets, oldest first.
    pub packets: Vec<BiometricPacket>,
}

/// `GET /api/health`
pub async fn health(State(state): State<AppState>) -> Json<Value> {
    Json(json!({
        "status": "ok",
        "service": "tpt-biosig-dashboard",
        "version": env!("CARGO_PKG_VERSION"),
        "backend": state.store.backend_name(),
        "auth_required": state.config.require_auth,
        "live_subscribers": state.hub.subscriber_count(),
    }))
}

/// `POST /api/auth/login` — exchange the operator passphrase for a token.
///
/// # Errors
/// [`ApiError::Unauthorized`] when the passphrase does not match.
pub async fn login(
    State(state): State<AppState>,
    Json(body): Json<LoginRequest>,
) -> Result<Json<LoginResponse>, ApiError> {
    let subject = body.subject.unwrap_or_else(|| "operator".to_string());
    let token = state.auth.login(&body.passphrase, &subject)?;
    tracing::info!(subject = %subject, "issued dashboard token");
    Ok(Json(LoginResponse {
        token,
        token_type: "Bearer".to_string(),
        expires_in: state.auth.ttl_secs(),
    }))
}

/// `GET /api/auth/verify` — validate the presented bearer token.
///
/// # Errors
/// [`ApiError::Unauthorized`] when the token is missing, malformed, forged or
/// expired.
pub async fn verify(
    State(state): State<AppState>,
    req: Request,
) -> Result<Json<TokenClaims>, ApiError> {
    let token = extract_token(&req)
        .ok_or_else(|| ApiError::Unauthorized("missing bearer token".to_string()))?;
    Ok(Json(state.auth.verify_token(&token)?))
}

/// `GET /api/sessions` — list all sessions as a JSON array.
///
/// # Errors
/// [`ApiError::Internal`] when the store cannot be read.
pub async fn list_sessions(
    State(state): State<AppState>,
) -> Result<Json<Vec<SessionMeta>>, ApiError> {
    Ok(Json(state.store.list_sessions()?))
}

/// `POST /api/sessions` — create a session.
///
/// # Errors
/// [`ApiError::Conflict`] when the id already exists.
pub async fn create_session(
    State(state): State<AppState>,
    Json(body): Json<CreateSessionRequest>,
) -> Result<(StatusCode, Json<SessionMeta>), ApiError> {
    let id = body
        .id
        .unwrap_or_else(|| format!("session-{}", crate::store::unix_now_us()));
    let label = body.label.unwrap_or_else(|| id.clone());
    let subject = body.subject.unwrap_or_else(|| "anonymous".to_string());
    let meta = state.store.create_session(&id, &label, &subject)?;
    Ok((StatusCode::CREATED, Json(meta)))
}

/// `GET /api/sessions/{id}`
///
/// # Errors
/// [`ApiError::NotFound`] for unknown sessions.
pub async fn get_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SessionMeta>, ApiError> {
    Ok(Json(state.store.get_session(&id)?))
}

/// `POST /api/sessions/{id}/close`
///
/// # Errors
/// [`ApiError::NotFound`] for unknown sessions.
pub async fn close_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SessionMeta>, ApiError> {
    Ok(Json(state.store.close_session(&id)?))
}

/// `GET /api/sessions/{id}/packets?modality=ppg&from=&to=&limit=`
///
/// # Errors
/// [`ApiError::BadRequest`] for unparseable parameters, [`ApiError::NotFound`]
/// for unknown sessions.
pub async fn get_packets(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<PacketQueryParams>,
) -> Result<Json<PacketsResponse>, ApiError> {
    let query = params.to_query()?;
    let packets = state.store.query_packets(&id, &query)?;
    Ok(Json(PacketsResponse {
        session_id: id,
        modality: query.modality,
        count: packets.len(),
        packets,
    }))
}

/// `POST /api/sessions/{id}/packets` — ingest a single JSON packet and publish
/// it to live subscribers.
///
/// # Errors
/// [`ApiError::NotFound`] for unknown sessions.
pub async fn ingest_packet(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(packet): Json<BiometricPacket>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    state.ingest(&id, &packet)?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "accepted": true, "session_id": id })),
    ))
}

/// `GET /api/sessions/{id}/frame/{type}/{index}`
///
/// # Errors
/// [`ApiError::BadRequest`] for unknown frame types, [`ApiError::NotFound`]
/// when the session or frame index does not exist.
pub async fn get_frame(
    State(state): State<AppState>,
    Path((id, kind, index)): Path<(String, String, usize)>,
) -> Result<Json<FrameView>, ApiError> {
    let kind = FrameKind::from_str(&kind).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    Ok(Json(extract_frame(state.store.as_ref(), &id, kind, index)?))
}

/// `GET /api/sessions/{id}/fhir` — FHIR R5 `Bundle` export.
///
/// # Errors
/// [`ApiError::NotFound`] for unknown sessions.
pub async fn fhir_export(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let bundle = export_session_bundle(
        state.store.as_ref(),
        &id,
        state.config.max_export_observations,
    )?;
    let filename = format!("{id}-fhir-bundle.json");
    Ok((
        [
            (header::CONTENT_TYPE, "application/fhir+json".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{filename}\""),
            ),
        ],
        Json(bundle),
    )
        .into_response())
}

/// Pull a bearer token from the `Authorization` header, falling back to a
/// `?token=` query parameter (browsers cannot set headers on WebSocket
/// handshakes).
#[must_use]
pub fn extract_token(req: &Request) -> Option<String> {
    if let Some(value) = req.headers().get(header::AUTHORIZATION) {
        if let Ok(s) = value.to_str() {
            if let Some(rest) = s
                .strip_prefix("Bearer ")
                .or_else(|| s.strip_prefix("bearer "))
            {
                return Some(rest.trim().to_string());
            }
        }
    }
    req.uri().query().and_then(|q| {
        q.split('&').find_map(|pair| {
            pair.strip_prefix("token=")
                .filter(|t| !t.is_empty())
                .map(str::to_string)
        })
    })
}

/// Middleware enforcing a valid bearer token on protected routes.
///
/// # Errors
/// [`ApiError::Unauthorized`] when no valid token is present.
pub async fn require_token(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let token = extract_token(&req)
        .ok_or_else(|| ApiError::Unauthorized("missing bearer token".to_string()))?;
    let claims = state.auth.verify_token(&token)?;
    tracing::trace!(subject = %claims.sub, "authorized request");
    Ok(next.run(req).await)
}

/// Static-asset service for the WASM frontend: serves `dir`, falling back to
/// `dir/index.html` so client-side routes resolve.
#[must_use]
pub fn static_service(dir: &std::path::Path) -> ServeDir<SetStatus<ServeFile>> {
    ServeDir::new(dir)
        .append_index_html_on_directories(true)
        .not_found_service(ServeFile::new(dir.join("index.html")))
}

/// Build the complete Axum application (REST + WebSocket + static assets).
#[must_use]
pub fn build_router(state: AppState) -> Router {
    let public = Router::new()
        .route("/api/health", get(health))
        .route("/api/auth/login", post(login));

    let mut protected = Router::new()
        .route("/api/auth/verify", get(verify))
        .route("/api/sessions", get(list_sessions).post(create_session))
        .route("/api/sessions/{id}", get(get_session))
        .route("/api/sessions/{id}/close", post(close_session))
        .route(
            "/api/sessions/{id}/packets",
            get(get_packets).post(ingest_packet),
        )
        .route("/api/sessions/{id}/frame/{type}/{index}", get(get_frame))
        .route("/api/sessions/{id}/fhir", get(fhir_export))
        .route("/api/sessions/{id}/live", get(live_ws));

    if state.config.require_auth {
        protected = protected.layer(middleware::from_fn_with_state(state.clone(), require_token));
    }

    Router::new()
        .merge(public)
        .merge(protected)
        .fallback_service(static_service(&state.config.static_dir))
        .layer(TraceLayer::new_for_http())
        .layer(CorsLayer::permissive())
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_query_params_are_absent() {
        let p = PacketQueryParams {
            modality: Some(String::new()),
            from: Some(String::new()),
            to: Some(String::new()),
            limit: None,
        };
        let q = p.to_query().expect("parse");
        assert_eq!(q, PacketQuery::all());
    }

    #[test]
    fn parses_populated_params() {
        let p = PacketQueryParams {
            modality: Some("PPG".to_string()),
            from: Some("100".to_string()),
            to: Some("900".to_string()),
            limit: Some("10".to_string()),
        };
        let q = p.to_query().expect("parse");
        assert_eq!(q.modality.as_deref(), Some("ppg"));
        assert_eq!(q.from_us, Some(100));
        assert_eq!(q.to_us, Some(900));
        assert_eq!(q.limit, Some(10));
    }

    #[test]
    fn rejects_bad_params() {
        let p = PacketQueryParams {
            from: Some("abc".to_string()),
            ..Default::default()
        };
        assert!(matches!(p.to_query(), Err(ApiError::BadRequest(_))));

        let p = PacketQueryParams {
            modality: Some("xray".to_string()),
            ..Default::default()
        };
        assert!(matches!(p.to_query(), Err(ApiError::BadRequest(_))));
    }

    #[test]
    fn error_status_mapping() {
        assert_eq!(
            ApiError::from(StoreError::UnknownSession("x".into())).status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            ApiError::from(StoreError::DuplicateSession("x".into())).status(),
            StatusCode::CONFLICT
        );
        assert_eq!(
            ApiError::from(AuthError::Expired).status(),
            StatusCode::UNAUTHORIZED
        );
    }
}
