//! `tpt-biosig-vision` — edge computer vision for wearable biosensing
//! (Phase 5).
//!
//! Two `no_std` / `no_alloc` pipelines that run directly on small grayscale
//! camera frames owned by the caller:
//!
//! * [`eye`] — [`PupilTracker`]: IR-glare isolation, Otsu-adaptive
//!   thresholding, sub-pixel pupil centroid extraction by weighted centre of
//!   mass, equivalent-disk radius estimation, and [`GazeEstimator`] gaze
//!   angles from [`PupilMetrics`](core_types::raw::PupilMetrics).
//! * [`optical_flow`] — [`BlockMatcher`] (SAD block matching with parabolic
//!   sub-pixel fit) and [`LucasKanade`] (iterative differential estimator with
//!   bilinear warping) producing a [`Displacement`] between two frames, plus a
//!   coarse-to-fine [`estimate_refined`] helper and a caller-buffered
//!   [`BlockMatcher::flow_field`].
//!
//! Nothing in the library allocates, no `unsafe` is used, and every
//! floating-point routine comes from
//! [`tpt_biosig_math::scalar`](math::scalar).

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate tpt_biosig_core as core_types;
extern crate tpt_biosig_math as math;

#[cfg(test)]
extern crate std;

pub mod eye;
pub mod optical_flow;

pub use eye::{
    GazeEstimator, GazeVector, Polarity, PupilObservation, PupilTracker, PupilTrackerConfig,
};
pub use optical_flow::{estimate_refined, BlockMatcher, Displacement, LucasKanade, Roi};

/// Semantic version of this crate's vision API.
pub const VISION_VERSION: &str = "0.1.0";
