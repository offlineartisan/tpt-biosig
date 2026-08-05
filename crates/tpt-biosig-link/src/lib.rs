//! `tpt-biosig-link` — transport & serialization layer.
//!
//! Provides postcard encode/decode of [`BiometricPacket`], BLE GATT UUID
//! constants, MQTT topic naming, and run-length compression for image/volume
//! payloads. `no_std` / `no_alloc`; all buffers are caller-provided.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate tpt_biosig_core as core_types;

use core_types::raw::BiometricPacket;

/// Maximum encoded packet size budget (bytes) for a single transmission.
pub const MAX_PACKET_BYTES: usize = 512;

/// BLE GATT service & characteristic UUIDs (16-bit, SIG-adjacent private range).
pub mod gatt {
    /// Primary service exposing biometric streams.
    pub const SERVICE_UUID: u16 = 0xFEE1;
    /// PPG characteristic.
    pub const PPG_CHAR_UUID: u16 = 0xFEE2;
    /// IMU characteristic.
    pub const IMU_CHAR_UUID: u16 = 0xFEE3;
    /// Impedance characteristic.
    pub const IMPEDANCE_CHAR_UUID: u16 = 0xFEE4;
    /// Ultrasound I/Q characteristic.
    pub const ULTRASOUND_CHAR_UUID: u16 = 0xFEE5;
    /// NIR image characteristic.
    pub const NIR_CHAR_UUID: u16 = 0xFEE6;
    /// Command / control characteristic.
    pub const CONTROL_CHAR_UUID: u16 = 0xFEE7;
}

/// Build an MQTT topic string: `tpt-biosig/{device_id}/{modality}`.
pub fn mqtt_topic(device_id: &str, modality: &str) -> heapless::String<64> {
    let mut s = heapless::String::new();
    let _ = s.push_str("tpt-biosig/");
    let _ = s.push_str(device_id);
    let _ = s.push('/');
    let _ = s.push_str(modality);
    s
}

/// Encode a packet into `buf`, returning the number of bytes written.
pub fn encode(packet: &BiometricPacket, buf: &mut [u8]) -> Result<usize, postcard::Error> {
    let filled = postcard::to_slice(packet, buf)?;
    Ok(filled.len())
}

/// Decode a packet from `buf`.
pub fn decode(buf: &[u8]) -> Result<BiometricPacket, postcard::Error> {
    postcard::from_bytes(buf)
}

/// Run-length encode `data` into `out` (pairs of [value, count]).
/// Returns the number of bytes written (always even). `out` must be at least
/// `2 * data.len()` to be safe; returns an error via truncation by returning the
/// written length (caller checks). This is a simple, allocation-free RLE.
pub fn rle_encode(data: &[u8], out: &mut [u8]) -> usize {
    if data.is_empty() {
        return 0;
    }
    let mut w = 0usize;
    let mut i = 0usize;
    while i < data.len() {
        let v = data[i];
        let mut count = 1u32;
        while i + (count as usize) < data.len() && data[i + (count as usize)] == v && count < u32::MAX {
            count += 1;
        }
        if w + 2 <= out.len() {
            out[w] = v;
            out[w + 1] = (count & 0xff) as u8;
            w += 2;
        } else {
            break;
        }
        i += count as usize;
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_types::raw::{PpgRawSample, UltrasoundFrame};
    use math::complex::Complex32;

    extern crate tpt_biosig_math as math;

    #[test]
    fn roundtrip_ppg() {
        let p = BiometricPacket::Ppg(PpgRawSample::new(123, 456, 99));
        let mut buf = [0u8; MAX_PACKET_BYTES];
        let n = encode(&p, &mut buf).expect("encode");
        let back = decode(&buf[..n]).expect("decode");
        assert_eq!(p, back);
    }

    #[test]
    fn roundtrip_ultrasound() {
        let mut iq = heapless::Vec::new();
        for i in 0..4 {
            let _ = iq.push(Complex32::new(i as f32, (i * 2) as f32));
        }
        let p = BiometricPacket::Ultrasound(UltrasoundFrame {
            iq_data: iq,
            timestamp_us: 7,
        });
        let mut buf = [0u8; MAX_PACKET_BYTES];
        let n = encode(&p, &mut buf).expect("encode");
        let back = decode(&buf[..n]).expect("decode");
        assert_eq!(p, back);
    }

    #[test]
    fn rle_basic() {
        let data = [1u8, 1, 1, 2, 2, 3];
        let mut out = [0u8; 16];
        let n = rle_encode(&data, &mut out);
        assert_eq!(n, 6);
        assert_eq!(&out[0..6], &[1, 3, 2, 2, 3, 1]);
    }

    #[test]
    fn topic_format() {
        let t = mqtt_topic("dev01", "ppg");
        assert_eq!(t.as_str(), "tpt-biosig/dev01/ppg");
    }
}
