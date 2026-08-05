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
    pub const fn new(ax: f32, ay: f32, az: f32, gx: f32, gy: f32, gz: f32, timestamp_us: u64) -> Self {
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
