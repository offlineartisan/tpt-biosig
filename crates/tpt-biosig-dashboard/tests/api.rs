//! End-to-end HTTP tests for the dashboard API.
//!
//! The Axum application is driven two ways:
//!
//! * `tower::ServiceExt::oneshot` for request/response routes, and
//! * a real `axum::serve` bound to an ephemeral port for the WebSocket route.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;
use tpt_biosig_core::raw::{BiometricPacket, PpgRawSample};
use tpt_biosig_dashboard::{
    api, seed_demo_session, AppState, AuthService, BackendSessionStore, DashboardConfig,
    SessionStore,
};

/// Number of PPG packets seeded into the demo session.
const SEEDED_PPG: u32 = 12;
const PASSPHRASE: &str = "correct horse battery staple";

fn static_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("static")
}

/// Build app state with a seeded in-memory session.
fn seeded_state(require_auth: bool) -> AppState {
    let store = Arc::new(BackendSessionStore::in_memory());
    seed_demo_session(store.as_ref(), "demo", SEEDED_PPG).expect("seed");
    let config = DashboardConfig::default()
        .with_static_dir(static_dir())
        .with_auth(require_auth);
    // Fixed salt keeps derivation deterministic across the test run.
    let auth = AuthService::with_salt(PASSPHRASE, [9u8; 16]).expect("derive key");
    AppState::new(config, store as Arc<dyn SessionStore>, auth)
}

fn app(require_auth: bool) -> (axum::Router, AppState) {
    let state = seeded_state(require_auth);
    (api::build_router(state.clone()), state)
}

async fn send(router: axum::Router, req: Request<Body>) -> (StatusCode, Value) {
    let resp = router.oneshot(req).await.expect("router response");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, json)
}

fn get(uri: &str) -> Request<Body> {
    Request::builder()
        .uri(uri)
        .body(Body::empty())
        .expect("request")
}

fn get_auth(uri: &str, token: &str) -> Request<Body> {
    Request::builder()
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .expect("request")
}

fn post_json(uri: &str, body: &Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(body).expect("json")))
        .expect("request")
}

#[tokio::test(flavor = "multi_thread")]
async fn health_reports_backend() {
    let (router, _) = app(false);
    let (status, body) = send(router, get("/api/health")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["backend"], "memory");
    assert_eq!(body["auth_required"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn get_sessions_returns_json_list() {
    let (router, _) = app(false);
    let (status, body) = send(router, get("/api/sessions")).await;

    assert_eq!(status, StatusCode::OK);
    let list = body.as_array().expect("sessions must be a JSON array");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["id"], "demo");
    assert_eq!(list[0]["subject"], "subject-0001");
    assert_eq!(list[0]["active"], true);
    // 12 PPG + 1 IMU + 4 impedance + 1 NIR + 1 ultrasound.
    assert_eq!(list[0]["packet_count"], 19);
    let modalities: Vec<&str> = list[0]["modalities"]
        .as_array()
        .expect("modalities")
        .iter()
        .map(|m| m.as_str().expect("str"))
        .collect();
    assert_eq!(
        modalities,
        vec!["impedance", "imu", "nir", "ppg", "ultrasound"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn get_packets_returns_seeded_ppg() {
    let (router, _) = app(false);
    let (status, body) = send(
        router,
        get("/api/sessions/demo/packets?modality=ppg&from=&to="),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["session_id"], "demo");
    assert_eq!(body["modality"], "ppg");
    assert_eq!(body["count"], SEEDED_PPG);

    let packets = body["packets"].as_array().expect("packets array");
    assert_eq!(packets.len(), SEEDED_PPG as usize);
    // Externally tagged enum: every entry must be a PPG sample, in order.
    for (i, p) in packets.iter().enumerate() {
        let ppg = &p["Ppg"];
        assert!(ppg.is_object(), "expected Ppg variant, got {p}");
        assert_eq!(ppg["timestamp_us"], 1_000 + (i as u64) * 1_000);
    }

    // Round-trip the JSON back into the strongly typed packet.
    let decoded: Vec<BiometricPacket> =
        serde_json::from_value(body["packets"].clone()).expect("decode packets");
    assert_eq!(decoded.len(), SEEDED_PPG as usize);
    assert!(matches!(decoded[0], BiometricPacket::Ppg(_)));
}

#[tokio::test(flavor = "multi_thread")]
async fn packets_support_time_range_and_limit() {
    let (router, _) = app(false);
    let (status, body) = send(
        router,
        get("/api/sessions/demo/packets?modality=ppg&from=3000&to=6000"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["count"], 4);

    let (router, _) = app(false);
    let (status, body) = send(router, get("/api/sessions/demo/packets?limit=2")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["count"], 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn packets_reject_bad_parameters() {
    let (router, _) = app(false);
    let (status, body) = send(router, get("/api/sessions/demo/packets?from=oops")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["status"], 400);

    let (router, _) = app(false);
    let (status, _) = send(router, get("/api/sessions/demo/packets?modality=xray")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_session_is_404() {
    let (router, _) = app(false);
    let (status, body) = send(router, get("/api/sessions/nope/packets")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body["error"]["message"]
        .as_str()
        .expect("message")
        .contains("nope"));
}

#[tokio::test(flavor = "multi_thread")]
async fn frame_endpoints_serve_every_viewer() {
    // NIR vein map.
    let (router, _) = app(false);
    let (status, body) = send(router, get("/api/sessions/demo/frame/nir/0")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["kind"], "nir");
    assert_eq!(body["width"], 8);
    assert_eq!(body["height"], 8);
    assert_eq!(body["values"].as_array().expect("values").len(), 64);
    assert_eq!(body["mask"].as_array().expect("mask").len(), 64);

    // Ultrasound B-mode.
    let (router, _) = app(false);
    let (status, body) = send(router, get("/api/sessions/demo/frame/bmode/0")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["units"], "dB");
    assert_eq!(body["values"].as_array().expect("values").len(), 64);

    // EIT conductivity heatmap.
    let (router, _) = app(false);
    let (status, body) = send(router, get("/api/sessions/demo/frame/eit/0")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["units"], "S/m");
    assert_eq!(body["values"].as_array().expect("values").len(), 64);

    // 3D tissue volume.
    let (router, _) = app(false);
    let (status, body) = send(router, get("/api/sessions/demo/frame/volume/0")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["depth"], 1);

    // ECG/EMG waveform viewer (alias of `waveform`).
    let (router, _) = app(false);
    let (status, body) = send(router, get("/api/sessions/demo/frame/ecg/0")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["values"].as_array().expect("values").len(),
        SEEDED_PPG as usize
    );

    // Unknown type / out-of-range index.
    let (router, _) = app(false);
    let (status, _) = send(router, get("/api/sessions/demo/frame/bogus/0")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (router, _) = app(false);
    let (status, _) = send(router, get("/api/sessions/demo/frame/nir/9")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn session_lifecycle_create_ingest_close() {
    let (router, state) = app(false);

    let (status, body) = send(
        router,
        post_json(
            "/api/sessions",
            &serde_json::json!({ "id": "live-1", "label": "clinic", "subject": "subj-9" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["id"], "live-1");

    // Duplicate id -> 409.
    let router = api::build_router(state.clone());
    let (status, _) = send(
        router,
        post_json("/api/sessions", &serde_json::json!({ "id": "live-1" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Ingest one packet over REST.
    let packet = BiometricPacket::Ppg(PpgRawSample::new(7, 8, 4_242));
    let router = api::build_router(state.clone());
    let (status, _) = send(
        router,
        post_json(
            "/api/sessions/live-1/packets",
            &serde_json::to_value(&packet).expect("json"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    let router = api::build_router(state.clone());
    let (status, body) = send(router, get("/api/sessions/live-1/packets")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["count"], 1);
    let decoded: Vec<BiometricPacket> =
        serde_json::from_value(body["packets"].clone()).expect("decode");
    assert_eq!(decoded[0], packet);

    // Close it.
    let router = api::build_router(state.clone());
    let (status, body) = send(
        router,
        post_json("/api/sessions/live-1/close", &serde_json::json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["active"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn fhir_export_returns_bundle() {
    let (router, _) = app(false);
    let (status, body) = send(router, get("/api/sessions/demo/fhir")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["resourceType"], "Bundle");
    assert_eq!(body["type"], "collection");
    let entries = body["entry"].as_array().expect("entries");
    // 12 PPG observations + 4 impedance observations + 1 imaging study.
    assert_eq!(entries.len(), 17);
    assert_eq!(entries[0]["resource"]["resourceType"], "Observation");
}

#[tokio::test(flavor = "multi_thread")]
async fn auth_token_issue_and_verify_roundtrip() {
    let (router, state) = app(false);

    // Wrong passphrase -> 401.
    let (status, _) = send(
        router,
        post_json(
            "/api/auth/login",
            &serde_json::json!({ "passphrase": "wrong" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Correct passphrase -> token.
    let router = api::build_router(state.clone());
    let (status, body) = send(
        router,
        post_json(
            "/api/auth/login",
            &serde_json::json!({ "passphrase": PASSPHRASE, "subject": "clinician-1" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["token_type"], "Bearer");
    let token = body["token"].as_str().expect("token").to_string();
    assert!(token.contains('.'));

    // Verify over HTTP.
    let router = api::build_router(state.clone());
    let (status, claims) = send(router, get_auth("/api/auth/verify", &token)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(claims["sub"], "clinician-1");
    assert!(claims["exp"].as_u64().expect("exp") > claims["iat"].as_u64().expect("iat"));

    // Verify in-process against the same derived key.
    let round = state.auth.verify_token(&token).expect("verify");
    assert_eq!(round.sub, "clinician-1");

    // Tampered token -> 401.
    let router = api::build_router(state.clone());
    let (status, _) = send(router, get_auth("/api/auth/verify", "not.a.token")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test(flavor = "multi_thread")]
async fn auth_middleware_guards_api_when_enabled() {
    let (router, state) = app(true);

    // No token -> 401.
    let (status, _) = send(router, get("/api/sessions")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Login is public.
    let router = api::build_router(state.clone());
    let (status, body) = send(
        router,
        post_json(
            "/api/auth/login",
            &serde_json::json!({ "passphrase": PASSPHRASE }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let token = body["token"].as_str().expect("token").to_string();

    // Bearer header works.
    let router = api::build_router(state.clone());
    let (status, body) = send(router, get_auth("/api/sessions", &token)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_array().expect("array").len(), 1);

    // `?token=` works too (WebSocket handshakes cannot set headers).
    let router = api::build_router(state.clone());
    let (status, _) = send(router, get(&format!("/api/sessions?token={token}"))).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread")]
async fn serves_static_frontend() {
    let (router, _) = app(false);
    let resp = router.oneshot(get("/index.html")).await.expect("response");
    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.into_body().collect().await.expect("body").to_bytes();
    let html = String::from_utf8_lossy(&body);
    assert!(html.contains("<div id=\"app\">"));
}

/// Spawn the app on an ephemeral port and return its address.
async fn spawn_server(state: AppState) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let app = api::build_router(state);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

#[tokio::test(flavor = "multi_thread")]
async fn websocket_streams_live_packets() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    let state = seeded_state(false);
    let addr = spawn_server(state.clone()).await;

    let (mut socket, _resp) =
        tokio_tungstenite::connect_async(format!("ws://{addr}/api/sessions/demo/live"))
            .await
            .expect("ws connect");

    // 1. A packet ingested server-side is pushed to the client.
    let pushed = BiometricPacket::Ppg(PpgRawSample::new(11, 22, 99_000));
    state.ingest("demo", &pushed).expect("ingest");
    let msg = tokio::time::timeout(std::time::Duration::from_secs(5), socket.next())
        .await
        .expect("no live event within timeout")
        .expect("stream closed")
        .expect("ws error");
    let text = msg.into_text().expect("text frame");
    let event: Value = serde_json::from_str(&text).expect("json event");
    assert_eq!(event["session_id"], "demo");
    assert_eq!(event["modality"], "ppg");
    let packet: BiometricPacket =
        serde_json::from_value(event["packet"].clone()).expect("packet");
    assert_eq!(packet, pushed);

    // 2. A postcard frame sent by the client is stored and echoed back.
    let uplink = BiometricPacket::Ppg(PpgRawSample::new(33, 44, 100_000));
    let mut buf = [0u8; tpt_biosig_link::MAX_PACKET_BYTES];
    let n = tpt_biosig_link::encode(&uplink, &mut buf).expect("encode");
    socket
        .send(Message::Binary(buf[..n].to_vec().into()))
        .await
        .expect("send");

    let msg = tokio::time::timeout(std::time::Duration::from_secs(5), socket.next())
        .await
        .expect("no echo within timeout")
        .expect("stream closed")
        .expect("ws error");
    let event: Value = serde_json::from_str(&msg.into_text().expect("text")).expect("json");
    let packet: BiometricPacket =
        serde_json::from_value(event["packet"].clone()).expect("packet");
    assert_eq!(packet, uplink);

    // The uplink packet was persisted in the session.
    assert_eq!(
        state.store.get_session("demo").expect("meta").packet_count,
        (SEEDED_PPG as usize) + 7 + 2
    );

    socket.close(None).await.expect("close");
}

#[tokio::test(flavor = "multi_thread")]
async fn websocket_rejects_unknown_session() {
    let state = seeded_state(false);
    let addr = spawn_server(state).await;
    let err = tokio_tungstenite::connect_async(format!("ws://{addr}/api/sessions/nope/live")).await;
    assert!(err.is_err(), "handshake should fail for unknown sessions");
}
