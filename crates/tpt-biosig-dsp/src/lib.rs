//! `tpt-biosig-dsp` — `no_std` / `no_alloc` DSP primitives shared by the
//! optical, bioelectric and acoustic domain crates.
//!
//! Includes biquad IIR filters, FIR filters, moving averages, peak/zero-crossing
//! detectors, AC/DC separation, envelope detection, an FFT-based Hilbert
//! transform, and window functions.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate tpt_biosig_math as math;

pub mod acdc;
pub mod biquad;
pub mod envelope;
pub mod fir;
pub mod hilbert;
pub mod moving_average;
pub mod peak;
pub mod window;
pub mod zero_cross;

pub use acdc::AcDcSeparator;
pub use biquad::{BandpassFilter, Biquad, HighpassFilter, LowpassFilter};
pub use envelope::EnvelopeDetector;
pub use fir::FirFilter;
pub use hilbert::hilbert;
pub use moving_average::MovingAverage;
pub use peak::PeakDetector;
pub use window::{blackman, hamming, hann};
pub use zero_cross::ZeroCrossingDetector;
