//! End-to-end integration tests: mock senders → gateway ingest → storage.
//!
//! Runs on the default feature set; the SQLite-specific cases are gated behind
//! `--features sqlite` and the InfluxDB ones behind `--features influxdb`.

use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use tpt_biosig_core::raw::{BiometricPacket, ImuVector, NirImage, PpgRawSample};
use tpt_biosig_gateway::ble::{BleListener, MockBleTransport};
use tpt_biosig_gateway::config::{DeviceConfig, GatewayConfig, ListenConfig};
use tpt_biosig_gateway::daemon::Daemon;
use tpt_biosig_gateway::ingest::Ingestor;
use tpt_biosig_gateway::net::{spawn_tcp_listener, spawn_udp_listener};
use tpt_biosig_gateway::storage::{
    lock_storage, packet_timestamp, shared_storage, InMemoryBackend, SharedStorage, StorageBackend,
};
use tpt_biosig_gateway::wire::encode_frame;
use tpt_biosig_gateway::Shutdown;
use tpt_biosig_link::gatt;

fn ppg(i: u64) -> BiometricPacket {
    BiometricPacket::Ppg(PpgRawSample::new(100 + i as u32, 200 + i as u32, 1000 + i))
}

fn imu(i: u64) -> BiometricPacket {
    BiometricPacket::Imu(ImuVector::new(
        0.1 * i as f32,
        0.2,
        9.8,
        0.0,
        0.0,
        0.0,
        2000 + i,
    ))
}

fn nir() -> BiometricPacket {
    let mut pixels = heapless::Vec::new();
    for i in 0..16u8 {
        pixels.push(i).unwrap();
    }
    BiometricPacket::Nir(NirImage {
        pixels,
        width: 4,
        height: 4,
    })
}

fn loopback() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, 0))
}

fn wait_for_packets(ing: &Ingestor, want: u64) {
    for _ in 0..300 {
        if ing.snapshot().packets >= want {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("timeout waiting for {want} packets: {:?}", ing.snapshot());
}

fn memory_ingestor() -> (SharedStorage, Arc<Ingestor>) {
    let storage = shared_storage(InMemoryBackend::new());
    let ing = Arc::new(Ingestor::new(storage.clone()));
    (storage, ing)
}

#[test]
fn mock_sender_writes_to_backend() {
    let mut backend = InMemoryBackend::new();

    // Simulate a BLE sender emitting three PPG packets.
    for i in 0..3u64 {
        let pkt = ppg(i);
        let mut buf = [0u8; tpt_biosig_link::MAX_PACKET_BYTES];
        let n = tpt_biosig_link::encode(&pkt, &mut buf).expect("encode");
        let decoded = tpt_biosig_link::decode(&buf[..n]).expect("decode");
        backend.write_packet("wrist-01", &decoded).expect("write");
    }

    assert_eq!(backend.count(), 3);
    let range = backend.query_range(None, 1000, 1002).expect("query");
    assert_eq!(range.len(), 3);
    assert_eq!(packet_timestamp(&range[0].packet), 1000);
    assert_eq!(range[0].device_id, "wrist-01");
    assert!(backend
        .query_range(Some("other"), 0, u64::MAX)
        .unwrap()
        .is_empty());
}

#[test]
fn mock_ble_transport_feeds_storage() {
    let (storage, ing) = memory_ingestor();
    let mut transport = MockBleTransport::new("wrist-01");
    for i in 0..5u64 {
        transport.push_packet(gatt::PPG_CHAR_UUID, &ppg(i)).unwrap();
    }
    transport.push_packet(gatt::IMU_CHAR_UUID, &imu(0)).unwrap();
    transport.push_packet(gatt::NIR_CHAR_UUID, &nir()).unwrap();

    let mut listener = BleListener::new(transport, Arc::clone(&ing));
    listener.connect().expect("connect");
    let stats = listener.drain().expect("drain");

    assert_eq!(stats.notifications, 7);
    assert_eq!(stats.stored, 7);
    assert_eq!(stats.errors, 0);
    let stored = lock_storage(&storage)
        .query_range(None, 0, u64::MAX)
        .unwrap();
    assert_eq!(stored.len(), 7);
    assert!(stored.iter().all(|r| r.device_id == "wrist-01"));
}

#[test]
fn tcp_sender_to_gateway_ingest() {
    let (storage, ing) = memory_ingestor();
    let sd = Shutdown::new();
    let handle = spawn_tcp_listener(loopback(), Arc::clone(&ing), sd.clone()).expect("bind tcp");

    let mut client = TcpStream::connect(handle.local_addr()).expect("connect");
    // Two frames written as one chunk, one frame split across two writes.
    let mut batch = encode_frame("tcp-dev", &ppg(0)).unwrap();
    batch.extend(encode_frame("tcp-dev", &ppg(1)).unwrap());
    client.write_all(&batch).unwrap();
    let split = encode_frame("tcp-dev", &imu(2)).unwrap();
    let (head, tail) = split.split_at(4);
    client.write_all(head).unwrap();
    client.flush().unwrap();
    thread::sleep(Duration::from_millis(30));
    client.write_all(tail).unwrap();
    client.flush().unwrap();

    wait_for_packets(&ing, 3);
    drop(client);
    sd.trigger();
    handle.join();

    let stored = lock_storage(&storage)
        .query_range(Some("tcp-dev"), 0, u64::MAX)
        .unwrap();
    assert_eq!(stored.len(), 3);
    assert_eq!(ing.snapshot().errors, 0);
}

#[test]
fn udp_sender_to_gateway_ingest() {
    let (storage, ing) = memory_ingestor();
    let sd = Shutdown::new();
    let handle = spawn_udp_listener(loopback(), Arc::clone(&ing), sd.clone()).expect("bind udp");

    let client = UdpSocket::bind(loopback()).unwrap();
    client
        .send_to(
            &encode_frame("udp-dev", &ppg(4)).unwrap(),
            handle.local_addr(),
        )
        .unwrap();

    // Bare postcard datagram (no framing) is attributed to the peer address.
    let mut scratch = [0u8; tpt_biosig_link::MAX_PACKET_BYTES];
    let n = tpt_biosig_link::encode(&ppg(5), &mut scratch).unwrap();
    client.send_to(&scratch[..n], handle.local_addr()).unwrap();

    wait_for_packets(&ing, 2);
    sd.trigger();
    handle.join();

    let guard = lock_storage(&storage);
    assert_eq!(guard.count(), 2);
    assert_eq!(
        guard
            .query_range(Some("udp-dev"), 0, u64::MAX)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        guard
            .query_range(Some("127.0.0.1"), 0, u64::MAX)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn daemon_enforces_pairing_and_shuts_down() {
    let cfg = GatewayConfig {
        listen: ListenConfig {
            bind: "127.0.0.1".into(),
            port: 0,
            tcp: true,
            udp: false,
        },
        devices: vec![DeviceConfig {
            id: "paired-01".into(),
            ..Default::default()
        }],
        ..Default::default()
    };

    let sd = Shutdown::new();
    let daemon = Daemon::start(&cfg, sd.clone()).expect("start daemon");
    let addr = daemon.listener_addrs()[0].1;
    let ing = daemon.ingestor();

    let mut client = TcpStream::connect(addr).unwrap();
    client
        .write_all(&encode_frame("paired-01", &ppg(0)).unwrap())
        .unwrap();
    client
        .write_all(&encode_frame("intruder", &ppg(1)).unwrap())
        .unwrap();
    client.flush().unwrap();
    wait_for_packets(&ing, 1);
    for _ in 0..100 {
        if ing.snapshot().rejected >= 1 {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    drop(client);

    sd.trigger();
    let report = daemon.stop();
    assert_eq!(report.ingest.packets, 1);
    assert_eq!(report.ingest.rejected, 1);
    assert_eq!(report.stored, 1);
}

#[test]
fn config_toml_drives_pairing_and_topics() {
    let text = r#"
[listen]
bind = "127.0.0.1"
port = 0

[storage]
backend = "memory"

[[devices]]
id = "wrist-01"
topics = ["tpt-biosig/wrist-01/ppg"]

[mqtt]
broker = "tcp://127.0.0.1:1883"
topics = ["tpt-biosig/+/imu"]
"#;
    let cfg = GatewayConfig::from_toml_str(text).expect("parse config");
    assert!(cfg.is_paired("wrist-01"));
    assert!(!cfg.is_paired("nope"));
    assert_eq!(cfg.topic_subscriptions().len(), 2);

    let storage = shared_storage(InMemoryBackend::new());
    let ing = Ingestor::with_config(storage, &cfg);
    assert!(ing.ingest_packet("wrist-01", &ppg(0)).is_ok());
    assert!(ing.ingest_packet("nope", &ppg(1)).is_err());
    assert_eq!(ing.stored_count(), 1);
}

#[cfg(feature = "sqlite")]
mod sqlite_tests {
    use super::*;
    use tpt_biosig_gateway::storage::SqliteBackend;

    fn temp_db(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "tpt-biosig-{tag}-{}-{nanos}.db",
            std::process::id()
        ))
    }

    #[test]
    fn mock_sender_persists_to_sqlite_file() {
        let path = temp_db("ingest");
        let db = path.to_string_lossy().to_string();
        {
            let backend = SqliteBackend::open(&db).expect("open sqlite");
            assert_eq!(backend.schema_version().unwrap(), 1);
            let storage = shared_storage(backend);
            let ing = Arc::new(Ingestor::new(storage.clone()));

            // Mock BLE sender.
            let mut transport = MockBleTransport::new("wrist-01");
            for i in 0..3u64 {
                transport.push_packet(gatt::PPG_CHAR_UUID, &ppg(i)).unwrap();
            }
            transport.push_packet(gatt::NIR_CHAR_UUID, &nir()).unwrap();
            let mut listener = BleListener::new(transport, Arc::clone(&ing));
            listener.connect().unwrap();
            assert_eq!(listener.drain().unwrap().stored, 4);

            // Mock Wi-Fi sender over TCP.
            let sd = Shutdown::new();
            let handle = spawn_tcp_listener(loopback(), Arc::clone(&ing), sd.clone()).unwrap();
            let mut client = TcpStream::connect(handle.local_addr()).unwrap();
            client
                .write_all(&encode_frame("chest-02", &imu(1)).unwrap())
                .unwrap();
            client.flush().unwrap();
            wait_for_packets(&ing, 5);
            drop(client);
            sd.trigger();
            handle.join();

            let guard = lock_storage(&storage);
            assert_eq!(guard.count(), 5);
            let ppgs = guard.query_range(Some("wrist-01"), 1000, 1002).unwrap();
            assert_eq!(ppgs.len(), 3);
            assert_eq!(ppgs[0].packet, ppg(0));
            let all = guard.query_range(None, 0, u64::MAX).unwrap();
            assert_eq!(all.len(), 5);
        }

        // Reopen the file: data survived and the migration is idempotent.
        let reopened = SqliteBackend::open(&db).expect("reopen sqlite");
        assert_eq!(reopened.schema_version().unwrap(), 1);
        assert_eq!(reopened.count(), 5);
        let series = reopened
            .measurement_series("wrist-01", "ppg", "red", 0, u64::MAX)
            .unwrap();
        assert_eq!(series.len(), 3);
        assert_eq!(series[0].1, 100.0);
        let frames = reopened.imaging_frames(None, 0, u64::MAX).unwrap();
        assert_eq!(frames.len(), 1);
        assert!(frames[0].contains("\"width\":4"));

        drop(reopened);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn migrates_legacy_v0_schema() {
        let path = temp_db("legacy");
        let db = path.to_string_lossy().to_string();
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE packets (
                    id INTEGER PRIMARY KEY,
                    modality TEXT NOT NULL,
                    ts INTEGER NOT NULL,
                    payload BLOB NOT NULL
                );",
            )
            .unwrap();
            let mut scratch = [0u8; tpt_biosig_link::MAX_PACKET_BYTES];
            let n = tpt_biosig_link::encode(&ppg(0), &mut scratch).unwrap();
            conn.execute(
                "INSERT INTO packets (modality, ts, payload) VALUES ('ppg', 1000, ?1)",
                rusqlite::params![&scratch[..n]],
            )
            .unwrap();
        }

        let mut backend = SqliteBackend::open(&db).expect("migrate");
        assert_eq!(backend.schema_version().unwrap(), 1);
        assert_eq!(backend.count(), 1);
        let rows = backend.query_range(None, 0, u64::MAX).unwrap();
        assert_eq!(rows[0].device_id, "legacy");
        assert_eq!(rows[0].packet, ppg(0));
        backend.write_packet("new-dev", &ppg(1)).unwrap();
        assert_eq!(backend.count(), 2);

        drop(backend);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn in_memory_sqlite_handles_every_modality() {
        let mut backend = SqliteBackend::open_in_memory().unwrap();
        let packets = vec![ppg(0), imu(0), nir()];
        for p in &packets {
            backend.write_packet("dev", p).unwrap();
        }
        assert_eq!(backend.count(), 3);
        assert_eq!(backend.query_range(None, 0, u64::MAX).unwrap().len(), 3);
        assert_eq!(
            backend
                .imaging_frames(Some("dev"), 0, u64::MAX)
                .unwrap()
                .len(),
            1
        );
    }
}

#[cfg(feature = "influxdb")]
mod influx_tests {
    use super::*;
    use tpt_biosig_gateway::influx::{BlobStore, MemorySink};
    use tpt_biosig_gateway::InfluxBackend;

    #[test]
    fn writes_line_protocol_and_imaging_blobs() {
        let root = std::env::temp_dir().join(format!("tpt-influx-{}", std::process::id()));
        let sink = MemorySink::new();
        let captured = sink.handle();
        let mut backend = InfluxBackend::new("http://localhost:8086".to_string())
            .with_sink(Box::new(sink))
            .with_blob_dir(&root);

        backend.write_packet("wrist-01", &ppg(0)).unwrap();
        backend.write_packet("wrist-01", &nir()).unwrap();
        assert_eq!(backend.count(), 2);
        assert!(backend.query_range(None, 0, u64::MAX).is_err());

        let lines = captured.lock().unwrap().clone();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("ppg,device=wrist-01 red=100,ir=200 1000000"));
        assert!(lines[1].starts_with("imaging,device=wrist-01,modality=nir "));
        assert!(lines[1].contains("width=4i"));

        let store = BlobStore::new(&root);
        assert!(store.root().exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
