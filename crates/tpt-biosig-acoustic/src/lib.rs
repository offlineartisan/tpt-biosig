//! `tpt-biosig-acoustic` — acoustic sensing and imaging (Phase 7).
//!
//! Four independent, `no_std` / `no_alloc` pipelines:
//!
//! * [`pcg`] — phonocardiography: 20–500 Hz heart-sound bandpass, envelope
//!   extraction, S1/S2 segmentation, and a rule-based lung-sound classifier.
//! * [`beamformer`] — delay-and-sum (DAS) receive beamforming over a linear
//!   element array with Hamming / rectangular apodization.
//! * [`bmode`] — the B-mode image chain: Hilbert envelope detection, log
//!   compression with dynamic-range control, and polar → Cartesian scan
//!   conversion into a fixed-size [`bmode::BmodeFrame`].
//! * [`doppler`] — wall (clutter) filtering, the Kasai autocorrelation velocity
//!   estimator, and spectral Doppler of a range-gated I/Q ensemble.
//!
//! Every buffer is a fixed-size array or a `heapless` container; nothing in the
//! library allocates and no floating-point routine outside [`math`] is used.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate tpt_biosig_core as core_types;
extern crate tpt_biosig_dsp as dsp;
extern crate tpt_biosig_link as link;
extern crate tpt_biosig_math as math;

#[cfg(test)]
extern crate std;

pub mod beamformer;
pub mod bmode;
pub mod doppler;
pub mod pcg;

pub use beamformer::{Apodization, Beamformer, BeamformerConfig, ScanLineGeometry};
pub use bmode::{
    envelope_from_frame, envelope_from_iq, envelope_from_rf, log_compress, scan_convert,
    BmodeFrame, LogCompressor, PolarGeometry, MAX_BMODE_PIXELS, MAX_LINE_SAMPLES,
};
pub use doppler::{
    autocorrelation_r1, mean_doppler_frequency, nyquist_velocity, remove_clutter_mean,
    spectral_doppler, velocity_from_iq, DopplerConfig, WallFilter, MAX_ENSEMBLE,
};
pub use pcg::{HeartSound, HeartSoundEvent, LungSoundClass, LungSoundDetector, PcgProcessor};

/// Semantic version of the acoustic crate.
pub const ACOUSTIC_VERSION: &str = "0.1.0";

/// Nominal speed of sound in soft tissue (m/s), the default used by the
/// beamforming and Doppler models.
pub const SPEED_OF_SOUND_M_S: f32 = 1540.0;
