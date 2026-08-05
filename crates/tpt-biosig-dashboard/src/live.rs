//! Live packet fan-out: an in-process broadcast hub plus the WebSocket
//! endpoint that streams incoming packets to connected dashboards.
//!
//! Clients connect to `GET /api/sessions/{id}/live`. Every packet appended to
//! that session — whether ingested over REST, over the socket itself, or by a
//! gateway feed — is forwarded as a JSON [`LiveEvent`] text frame. Clients may
//! also *push* packets: text frames are parsed as JSON [`BiometricPacket`]s and
//! binary frames as postcard payloads (via [`tpt_biosig_link::decode`]), which
//! are then persisted and re-broadcast.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::Response;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use tpt_biosig_core::raw::BiometricPacket;

use crate::api::ApiError;
use crate::store::{modality_of, unix_now_us};
use crate::AppState;

/// Default number of buffered events per subscriber.
pub const DEFAULT_CHANNEL_CAPACITY: usize = 256;

/// One packet published on the live channel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveEvent {
    /// Session the packet belongs to.
    pub session_id: String,
    /// Monotonic per-hub sequence number.
    pub seq: u64,
    /// Ingest time, microseconds since the Unix epoch.
    pub received_us: u64,
    /// Canonical modality name (see [`modality_of`]).
    pub modality: String,
    /// The packet itself.
    pub packet: BiometricPacket,
}

/// Broadcast hub shared by the REST ingest path and every WebSocket client.
#[derive(Clone, Debug)]
pub struct LiveHub {
    tx: broadcast::Sender<LiveEvent>,
    seq: Arc<AtomicU64>,
}

impl Default for LiveHub {
    fn default() -> Self {
        Self::new(DEFAULT_CHANNEL_CAPACITY)
    }
}

impl LiveHub {
    /// Create a hub buffering `capacity` events per subscriber.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let (tx, _rx) = broadcast::channel(capacity.max(1));
        Self {
            tx,
            seq: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Subscribe to every session's events.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<LiveEvent> {
        self.tx.subscribe()
    }

    /// Number of currently attached subscribers.
    #[must_use]
    pub fn subscriber_count(&self) -> usize {
        self.tx.receiver_count()
    }

    /// Publish a packet. Returns the event that was broadcast (even when no
    /// subscriber is attached).
    pub fn publish(&self, session_id: &str, packet: &BiometricPacket) -> LiveEvent {
        let event = LiveEvent {
            session_id: session_id.to_string(),
            seq: self.seq.fetch_add(1, Ordering::Relaxed),
            received_us: unix_now_us(),
            modality: modality_of(packet).to_string(),
            packet: packet.clone(),
        };
        // An error here only means "no subscribers"; that is not a failure.
        let _ = self.tx.send(event.clone());
        event
    }
}

/// `GET /api/sessions/{id}/live` — upgrade to a WebSocket streaming that
/// session's packets.
///
/// # Errors
/// Returns [`ApiError::NotFound`] when the session does not exist.
pub async fn live_ws(
    ws: WebSocketUpgrade,
    Path(session_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Response, ApiError> {
    // Fail the upgrade early for unknown sessions.
    state.store.get_session(&session_id)?;
    Ok(ws.on_upgrade(move |socket| run_socket(socket, session_id, state)))
}

async fn run_socket(socket: WebSocket, session_id: String, state: AppState) {
    let mut rx = state.hub.subscribe();
    let (mut sink, mut stream) = socket.split();
    tracing::debug!(session = %session_id, "live websocket opened");

    let outbound_session = session_id.clone();
    let mut outbound = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    if event.session_id != outbound_session {
                        continue;
                    }
                    let Ok(text) = serde_json::to_string(&event) else {
                        continue;
                    };
                    if sink.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!(session = %outbound_session, skipped = n, "live client lagged");
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    let inbound_state = state.clone();
    let inbound_session = session_id.clone();
    let mut inbound = tokio::spawn(async move {
        while let Some(Ok(msg)) = stream.next().await {
            let packet = match msg {
                Message::Text(t) => serde_json::from_str::<BiometricPacket>(t.as_str()).ok(),
                Message::Binary(b) => tpt_biosig_link::decode(b.as_ref()).ok(),
                Message::Close(_) => break,
                Message::Ping(_) | Message::Pong(_) => continue,
            };
            let Some(packet) = packet else {
                tracing::debug!(session = %inbound_session, "dropped undecodable live frame");
                continue;
            };
            if let Err(e) = inbound_state.ingest(&inbound_session, &packet) {
                tracing::warn!(session = %inbound_session, error = %e, "live ingest failed");
                break;
            }
        }
    });

    // Whichever half finishes first tears the other one down.
    tokio::select! {
        _ = &mut outbound => inbound.abort(),
        _ = &mut inbound => outbound.abort(),
    }
    tracing::debug!(session = %session_id, "live websocket closed");
}

#[cfg(test)]
mod tests {
    use super::*;
    use tpt_biosig_core::raw::PpgRawSample;

    #[tokio::test(flavor = "multi_thread")]
    async fn publishes_to_subscribers() {
        let hub = LiveHub::new(8);
        let mut rx = hub.subscribe();
        assert_eq!(hub.subscriber_count(), 1);
        let pkt = BiometricPacket::Ppg(PpgRawSample::new(1, 2, 3));
        hub.publish("s1", &pkt);
        let event = rx.recv().await.expect("event");
        assert_eq!(event.session_id, "s1");
        assert_eq!(event.modality, "ppg");
        assert_eq!(event.packet, pkt);
        assert_eq!(event.seq, 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn publish_without_subscribers_is_ok() {
        let hub = LiveHub::new(4);
        let pkt = BiometricPacket::Ppg(PpgRawSample::new(1, 2, 3));
        let e = hub.publish("s1", &pkt);
        assert_eq!(e.seq, 0);
        assert_eq!(hub.subscriber_count(), 0);
    }
}
