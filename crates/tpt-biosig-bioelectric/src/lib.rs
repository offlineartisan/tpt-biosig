//! `tpt-biosig-bioelectric` — ECG and EMG processing.
//!
//! Phase 3 provides an `EcgProcessor` (baseline removal → bandpass → R-peak
//! detection → HRV) and an `EmgProcessor` (envelope + activation + force).

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate tpt_biosig_math as math;
extern crate tpt_biosig_dsp as dsp;

pub mod ecg;
pub mod emg;

pub use ecg::EcgProcessor;
pub use emg::EmgProcessor;
