//! `tpt-biosig-dashboard` — analytics & visualization frontend (scaffold).
//!
//! Planned (Phase 9): an Axum REST + WebSocket backend and a Leptos/Dioxus WASM
//! frontend rendering time-series, ECG/EMG waveforms, NIR vein maps, EIT
//! conductivity heatmaps, ultrasound B-mode, and a 3D tissue-volume raycaster.
//!
//! This scaffold wires the storage/query path so the data contract is exercised;
//! the web server is added once the backend feature set is finalized.

use tpt_biosig_core::raw::BiometricPacket;

fn main() {
    println!("tpt-biosig-dashboard (scaffold)");
    println!("Planned endpoints:");
    println!("  GET /api/sessions");
    println!("  GET /api/sessions/{{id}}/packets?modality=ppg&from=&to=");
    println!("  GET /api/sessions/{{id}}/frame/{{type}}/{{index}}");
    println!("  WS  /api/sessions/{{id}}/live");

    // Smoke-check the serialization contract the dashboard will consume.
    let pkt = BiometricPacket::Ppg(tpt_biosig_core::raw::PpgRawSample::new(1, 2, 3));
    let mut buf = [0u8; tpt_biosig_link::MAX_PACKET_BYTES];
    let n = tpt_biosig_link::encode(&pkt, &mut buf).expect("encode");
    let _ = tpt_biosig_link::decode(&buf[..n]).expect("decode");
    println!("serialization contract OK ({} bytes)", n);
}
