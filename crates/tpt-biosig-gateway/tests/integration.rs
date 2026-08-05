//! Integration test: simulate a BLE sender feeding the storage backend.

use tpt_biosig_core::raw::{BiometricPacket, PpgRawSample};
use tpt_biosig_gateway::storage::{packet_timestamp, InMemoryBackend, StorageBackend};

#[test]
fn mock_sender_writes_to_backend() {
    let mut backend = InMemoryBackend::new();

    // Simulate a BLE sender emitting three PPG packets.
    for i in 0..3u64 {
        let pkt = BiometricPacket::Ppg(PpgRawSample::new(100 + i as u32, 200 + i as u32, 1000 + i));
        let mut buf = [0u8; tpt_biosig_link::MAX_PACKET_BYTES];
        let n = tpt_biosig_link::encode(&pkt, &mut buf).expect("encode");
        let decoded = tpt_biosig_link::decode(&buf[..n]).expect("decode");
        backend.write_packet(&decoded).expect("write");
    }

    assert_eq!(backend.count(), 3);
    let range = backend.query_range(1000, 1002).expect("query");
    assert_eq!(range.len(), 3);
    assert_eq!(packet_timestamp(&range[0]), 1000);
}
