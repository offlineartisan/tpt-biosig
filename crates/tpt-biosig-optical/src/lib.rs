//! `tpt-biosig-optical` — optical signal processing.
//!
//! Phase 3 implements the PPG pipeline (bandpass → peak detection → BPM and
//! SpO2). Phase 5 implements the NIR vein segmentation pipeline (`vein`
//! module): preprocessing, adaptive thresholding, morphological cleanup,
//! skeletonization, and vessel topology.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]
#![allow(clippy::approx_constant, clippy::excessive_precision)]

extern crate tpt_biosig_dsp as dsp;
extern crate tpt_biosig_math as math;

pub mod ppg;
pub mod vein;

pub use ppg::PpgProcessor;
pub use vein::{
    rle_vein_map, sto2, NirFrame, VesselTopology,
};
