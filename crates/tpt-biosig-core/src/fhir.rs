//! Minimal, `no_std`-friendly FHIR R5 mapping structures and conversion
//! functions. These mirror the shape of `Observation` / `ImagingStudy`
//! resources closely enough for downstream JSON serialization without pulling
//! in a full FHIR crate.

use crate::raw::{ImpedanceMeasurement, PpgRawSample, UltrasoundFrame};
use serde::{Deserialize, Serialize};

/// A trimmed FHIR R5 `Observation`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    /// Logical id (e.g. `"observation-ppg-<timestamp>"`).
    pub id: heapless::String<64>,
    /// LOINC-style code identifying the measurement.
    pub code: heapless::String<32>,
    /// Numeric value.
    pub value: f32,
    /// UCUM unit string.
    pub unit: heapless::String<16>,
    /// Issued time (microseconds since epoch, device clock).
    pub issued_us: u64,
}

/// A trimmed FHIR R5 `ImagingStudy` (one series / frame).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImagingStudy {
    pub id: heapless::String<64>,
    pub modality: heapless::String<8>,
    pub number_of_frames: u32,
    pub started_us: u64,
}

fn make_id(prefix: &str, ts: u64) -> heapless::String<64> {
    let mut s = heapless::String::new();
    let _ = s.push_str(prefix);
    let _ = s.push_str("-");
    let _ = s.push_str(itoa_buf(ts).as_str());
    s
}

fn itoa_buf(mut v: u64) -> heapless::String<24> {
    let mut s = heapless::String::new();
    if v == 0 {
        let _ = s.push('0');
        return s;
    }
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    while v > 0 {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    let _ = s.push_str(core::str::from_utf8(&buf[i..]).unwrap_or("0"));
    s
}

/// Copy a `&str` into a fixed-capacity `heapless::String`, truncating if needed.
fn to_hstring<const N: usize>(s: &str) -> heapless::String<N> {
    let mut out = heapless::String::new();
    for c in s.chars() {
        if out.push(c).is_err() {
            break;
        }
    }
    out
}

/// Map a PPG raw sample to a (Red-channel) FHIR Observation.
pub fn ppg_to_observation(s: &PpgRawSample) -> Observation {
    Observation {
        id: make_id("observation-ppg", s.timestamp_us),
        code: to_hstring::<32>("96562-5"),
        value: s.red as f32,
        unit: to_hstring::<16>("count"),
        issued_us: s.timestamp_us,
    }
}

/// Map an impedance measurement to a FHIR Observation (magnitude, in ohms).
pub fn impedance_to_observation(m: &ImpedanceMeasurement) -> Observation {
    Observation {
        id: make_id(
            "observation-imp",
            m.electrode_pair.0 as u64 * 256 + m.electrode_pair.1 as u64,
        ),
        code: to_hstring::<32>("impedance"),
        value: m.magnitude,
        unit: to_hstring::<16>("ohm"),
        issued_us: 0,
    }
}

/// Map an ultrasound frame to a FHIR ImagingStudy.
pub fn ultrasound_to_imaging_study(f: &UltrasoundFrame) -> ImagingStudy {
    ImagingStudy {
        id: make_id("imagingstudy-us", f.timestamp_us),
        modality: to_hstring::<8>("US"),
        number_of_frames: 1,
        started_us: f.timestamp_us,
    }
}
