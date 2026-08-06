//! Raw measurement sample types produced by sensors / analog front ends.

use crate::math::Complex32;
use serde::{Deserialize, Serialize};

/// Maximum I/Q samples in a single ultrasound frame.
pub const MAX_SAMPLES: usize = 256;
/// Maximum pixels in a NIR image (small embedded frame; tunable).
pub const MAX_PIXELS: usize = 1024;

/// Raw photoplethysmography sample (MAX30102-style Red + IR channels).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PpgRawSample {
    pub red: u32,
    pub ir: u32,
    pub timestamp_us: u64,
}

/// 6-axis inertial measurement (accelerometer + gyroscope).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImuVector {
    pub ax: f32,
    pub ay: f32,
    pub az: f32,
    pub gx: f32,
    pub gy: f32,
    pub gz: f32,
    pub timestamp_us: u64,
}

/// Pupil/eye-tracking metrics (centroid + radius in image space).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PupilMetrics {
    pub centroid_x: f32,
    pub centroid_y: f32,
    pub radius: f32,
    pub timestamp_us: u64,
}

/// Single-frequency bioelectrical impedance measurement.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImpedanceMeasurement {
    pub freq_hz: f32,
    pub magnitude: f32,
    pub phase_deg: f32,
    pub electrode_pair: (u8, u8),
}

/// A frame of ultrasound in-phase/quadrature (I/Q) data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UltrasoundFrame {
    pub iq_data: heapless::Vec<Complex32, MAX_SAMPLES>,
    pub timestamp_us: u64,
}

/// A small near-infrared image (grayscale 8-bit pixels).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NirImage {
    pub pixels: heapless::Vec<u8, MAX_PIXELS>,
    pub width: u16,
    pub height: u16,
}

impl PpgRawSample {
    pub const fn new(red: u32, ir: u32, timestamp_us: u64) -> Self {
        Self {
            red,
            ir,
            timestamp_us,
        }
    }
}

/// The universal tagged packet wrapping every measurement modality. This is the
/// unit of data transmitted across [`tpt_biosig_link`](crate) and stored by the
/// gateway.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum BiometricPacket {
    Ppg(PpgRawSample),
    Imu(ImuVector),
    Pupil(PupilMetrics),
    Impedance(ImpedanceMeasurement),
    Ultrasound(UltrasoundFrame),
    Nir(NirImage),
}

impl ImuVector {
    pub const fn new(
        ax: f32,
        ay: f32,
        az: f32,
        gx: f32,
        gy: f32,
        gz: f32,
        timestamp_us: u64,
    ) -> Self {
        Self {
            ax,
            ay,
            az,
            gx,
            gy,
            gz,
            timestamp_us,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Complex32;

    fn rt(packet: &BiometricPacket) {
        let bytes = postcard::to_allocvec(packet).expect("serialize");
        let back: BiometricPacket = postcard::from_bytes(&bytes).expect("deserialize");
        assert_eq!(packet, &back);
    }

    #[test]
    fn ppg_roundtrip() {
        rt(&BiometricPacket::Ppg(PpgRawSample::new(123, 456, 99)));
    }

    #[test]
    fn imu_roundtrip() {
        rt(&BiometricPacket::Imu(ImuVector::new(
            0.1, -0.2, 0.3, 1.4, -1.5, 1.6, 77,
        )));
    }

    #[test]
    fn pupil_roundtrip() {
        rt(&BiometricPacket::Pupil(PupilMetrics {
            centroid_x: 12.5,
            centroid_y: 34.5,
            radius: 4.0,
            timestamp_us: 5,
        }));
    }

    #[test]
    fn impedance_roundtrip() {
        rt(&BiometricPacket::Impedance(ImpedanceMeasurement {
            freq_hz: 50_000.0,
            magnitude: 512.25,
            phase_deg: -12.5,
            electrode_pair: (3, 11),
        }));
    }

    #[test]
    fn ultrasound_roundtrip() {
        let mut iq = heapless::Vec::new();
        for i in 0..5 {
            let _ = iq.push(Complex32::new(i as f32, (i * 2) as f32));
        }
        rt(&BiometricPacket::Ultrasound(UltrasoundFrame {
            iq_data: iq,
            timestamp_us: 7,
        }));
    }

    #[test]
    fn nir_roundtrip() {
        let mut px = heapless::Vec::new();
        for i in 0..10u8 {
            let _ = px.push(i * 25);
        }
        rt(&BiometricPacket::Nir(NirImage {
            pixels: px,
            width: 5,
            height: 2,
        }));
    }
}

