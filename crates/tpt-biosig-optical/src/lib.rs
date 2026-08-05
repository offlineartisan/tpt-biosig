//! `tpt-biosig-optical` — optical signal processing.
//!
//! Phase 3 implements the PPG pipeline (bandpass → peak detection → BPM and
//! SpO2). NIR vein segmentation (Phase 5) builds on the DSP crate and will live
//! in this crate's `vein` module.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate tpt_biosig_math as math;
extern crate tpt_biosig_dsp as dsp;

pub mod ppg;

pub use ppg::PpgProcessor;
