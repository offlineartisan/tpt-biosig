//! TCP/UDP socket listeners for Wi-Fi / MQTT-bridge ingestion.
//!
//! Both listeners are plain `std` threads polling with short timeouts so the
//! [`Shutdown`] flag is honoured promptly:
//!
//! * TCP — length-framed stream (see [`crate::wire`]), one thread per
//!   connection, partial frames are buffered until complete.
//! * UDP — one datagram per packet; framed *or* bare postcard bytes are
//!   accepted, the latter attributed to the peer address.

use std::io::{ErrorKind, Read};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::ingest::{IngestError, Ingestor};
use crate::shutdown::Shutdown;
use crate::wire::{self, WireError, MAX_FRAME_BYTES};

/// Poll timeout used by the accept/receive loops.
pub const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Handle to a running listener thread.
pub struct ListenerHandle {
    kind: &'static str,
    local_addr: SocketAddr,
    join: JoinHandle<()>,
}

impl ListenerHandle {
    /// `"tcp"` or `"udp"`.
    pub fn kind(&self) -> &'static str {
        self.kind
    }

    /// The address actually bound (useful when the config requested port `0`).
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Wait for the listener thread to finish (after triggering shutdown).
    pub fn join(self) {
        if self.join.join().is_err() {
            tracing::error!(kind = self.kind, "listener thread panicked");
        }
    }
}

/// Spawn the TCP ingestion listener on `addr`.
pub fn spawn_tcp_listener(
    addr: SocketAddr,
    ingestor: Arc<Ingestor>,
    shutdown: Shutdown,
) -> std::io::Result<ListenerHandle> {
    let listener = TcpListener::bind(addr)?;
    listener.set_nonblocking(true)?;
    let local_addr = listener.local_addr()?;
    tracing::info!(%local_addr, "TCP ingestion listener bound");

    let join = thread::Builder::new()
        .name("tpt-gateway-tcp".to_string())
        .spawn(move || {
            let mut connections: Vec<JoinHandle<()>> = Vec::new();
            while !shutdown.is_triggered() {
                match listener.accept() {
                    Ok((stream, peer)) => {
                        let ing = Arc::clone(&ingestor);
                        let sd = shutdown.clone();
                        tracing::debug!(%peer, "TCP client connected");
                        match thread::Builder::new()
                            .name("tpt-gateway-tcp-conn".to_string())
                            .spawn(move || serve_stream(stream, peer, ing, sd))
                        {
                            Ok(h) => connections.push(h),
                            Err(e) => tracing::error!(error = %e, "cannot spawn connection thread"),
                        }
                    }
                    Err(ref e) if would_block(e.kind()) => {
                        thread::sleep(POLL_INTERVAL);
                    }
                    Err(e) => {
                        tracing::error!(error = %e, "TCP accept failed");
                        break;
                    }
                }
                connections.retain(|h| !h.is_finished());
            }
            for h in connections {
                let _ = h.join();
            }
            tracing::info!("TCP ingestion listener stopped");
        })?;

    Ok(ListenerHandle {
        kind: "tcp",
        local_addr,
        join,
    })
}

fn serve_stream(
    mut stream: TcpStream,
    peer: SocketAddr,
    ingestor: Arc<Ingestor>,
    shutdown: Shutdown,
) {
    if let Err(e) = stream.set_read_timeout(Some(POLL_INTERVAL)) {
        tracing::warn!(%peer, error = %e, "cannot set read timeout");
    }
    let default_device = peer.ip().to_string();
    let mut buf: Vec<u8> = Vec::with_capacity(MAX_FRAME_BYTES);
    let mut chunk = [0u8; 4096];

    while !shutdown.is_triggered() {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if !drain_buffer(&mut buf, &ingestor, &default_device) {
                    break;
                }
                if buf.len() > MAX_FRAME_BYTES {
                    tracing::warn!(%peer, "resynchronising: frame buffer overflow");
                    buf.clear();
                }
            }
            Err(ref e) if would_block(e.kind()) => continue,
            Err(e) => {
                tracing::debug!(%peer, error = %e, "TCP read ended");
                break;
            }
        }
    }
    tracing::debug!(%peer, "TCP client disconnected");
}

/// Decode as many frames as `buf` holds. Returns `false` if the stream is
/// unrecoverable and should be closed.
fn drain_buffer(buf: &mut Vec<u8>, ingestor: &Ingestor, default_device: &str) -> bool {
    loop {
        if buf.is_empty() {
            return true;
        }
        match ingestor.ingest_frame_bytes(buf) {
            Ok(used) => {
                buf.drain(..used);
            }
            Err(IngestError::Wire(WireError::Truncated { .. })) => return true,
            Err(IngestError::NotPaired(_)) => {
                // The frame was well formed; skip it and continue.
                match wire::decode_frame(buf) {
                    Ok((_, used)) => {
                        buf.drain(..used);
                    }
                    Err(_) => return false,
                }
            }
            Err(IngestError::Storage(e)) => {
                tracing::error!(error = %e, device = default_device, "storage error on TCP frame");
                match wire::decode_frame(buf) {
                    Ok((_, used)) => {
                        buf.drain(..used);
                    }
                    Err(_) => return false,
                }
            }
            Err(IngestError::Wire(e)) => {
                tracing::warn!(error = %e, "malformed TCP frame; closing connection");
                return false;
            }
        }
    }
}

/// Spawn the UDP ingestion listener on `addr`.
pub fn spawn_udp_listener(
    addr: SocketAddr,
    ingestor: Arc<Ingestor>,
    shutdown: Shutdown,
) -> std::io::Result<ListenerHandle> {
    let socket = UdpSocket::bind(addr)?;
    socket.set_read_timeout(Some(POLL_INTERVAL))?;
    let local_addr = socket.local_addr()?;
    tracing::info!(%local_addr, "UDP ingestion listener bound");

    let join = thread::Builder::new()
        .name("tpt-gateway-udp".to_string())
        .spawn(move || {
            let mut buf = vec![0u8; MAX_FRAME_BYTES];
            while !shutdown.is_triggered() {
                match socket.recv_from(&mut buf) {
                    Ok((n, peer)) => {
                        let default_device = peer.ip().to_string();
                        if let Err(e) = ingestor.ingest_datagram(&buf[..n], &default_device) {
                            tracing::warn!(%peer, error = %e, "dropping UDP datagram");
                        }
                    }
                    Err(ref e) if would_block(e.kind()) => continue,
                    Err(e) => {
                        tracing::error!(error = %e, "UDP receive failed");
                        break;
                    }
                }
            }
            tracing::info!("UDP ingestion listener stopped");
        })?;

    Ok(ListenerHandle {
        kind: "udp",
        local_addr,
        join,
    })
}

fn would_block(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{shared_storage, InMemoryBackend};
    use std::io::Write;
    use std::net::Ipv4Addr;
    use tpt_biosig_core::raw::{BiometricPacket, PpgRawSample};

    fn loopback() -> SocketAddr {
        SocketAddr::from((Ipv4Addr::LOCALHOST, 0))
    }

    fn wait_for(ingestor: &Ingestor, packets: u64) {
        for _ in 0..200 {
            if ingestor.snapshot().packets >= packets {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!(
            "timed out waiting for {packets} packets, got {:?}",
            ingestor.snapshot()
        );
    }

    #[test]
    fn tcp_stream_ingestion() {
        let storage = shared_storage(InMemoryBackend::new());
        let ing = Arc::new(Ingestor::new(storage));
        let sd = Shutdown::new();
        let handle = spawn_tcp_listener(loopback(), Arc::clone(&ing), sd.clone()).unwrap();

        let mut client = TcpStream::connect(handle.local_addr()).unwrap();
        for i in 0..3u64 {
            let pkt = BiometricPacket::Ppg(PpgRawSample::new(1, 2, 500 + i));
            client
                .write_all(&wire::encode_frame("tcp-dev", &pkt).unwrap())
                .unwrap();
        }
        client.flush().unwrap();
        wait_for(&ing, 3);
        drop(client);

        sd.trigger();
        handle.join();
        assert_eq!(ing.stored_count(), 3);
    }

    #[test]
    fn udp_datagram_ingestion() {
        let storage = shared_storage(InMemoryBackend::new());
        let ing = Arc::new(Ingestor::new(storage));
        let sd = Shutdown::new();
        let handle = spawn_udp_listener(loopback(), Arc::clone(&ing), sd.clone()).unwrap();

        let client = UdpSocket::bind(loopback()).unwrap();
        let pkt = BiometricPacket::Ppg(PpgRawSample::new(3, 4, 900));
        client
            .send_to(
                &wire::encode_frame("udp-dev", &pkt).unwrap(),
                handle.local_addr(),
            )
            .unwrap();
        wait_for(&ing, 1);

        sd.trigger();
        handle.join();
        let stored = crate::storage::lock_storage(&ing.storage())
            .query_range(Some("udp-dev"), 0, u64::MAX)
            .unwrap();
        assert_eq!(stored.len(), 1);
    }
}
