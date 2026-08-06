//! `tpt-biosig-fusion` — multi-modal sensor fusion and spatial alignment.
//!
//! Phase 8 brings the band's heterogeneous modalities into one shared frame of
//! reference, in space and in time:
//!
//! * [`transform`] — rigid-body ([`CoordinateTransformer`]) transforms between
//!   sensor frames, with Euler and axis-angle rotation builders.
//! * [`calibration`] — the shared world frame plus the factory extrinsics of
//!   the NIR camera, ultrasound probe and electrode array ([`CalibrationSet`]).
//! * [`temporal`] — per-modality clock models and cross-modal timestamp
//!   synchronisation, pairing and resampling ([`TemporalAligner`]).
//! * [`volume`] — voxel reconstruction from oriented 2D slices
//!   ([`VolumetricReconstructor`]).
//! * [`overlay`] — co-registered sampling of vascular, tissue-composition and
//!   B-mode data ([`MultiModalOverlay`]).
//!
//! The crate is `no_std` / `no_alloc`: every buffer is either a fixed-size
//! array, a [`heapless`] container, or borrowed from the caller.
//!
//! ```
//! use tpt_biosig_fusion::{CalibrationSet, Modality, SpatialCoordinate};
//!
//! let cal = CalibrationSet::standard();
//! // 10 mm along the probe's axial (depth) axis is 10 mm below the skin.
//! let world = cal
//!     .to_world(Modality::UltrasoundProbe)
//!     .transform_point(&SpatialCoordinate::new(0.0, 10.0, 0.0));
//! assert!((world.z + 10.0).abs() < 1e-3);
//! ```

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate heapless;
// Reachable as `core_types::` / `math::` from every submodule.
extern crate tpt_biosig_core as core_types;
extern crate tpt_biosig_math as math;

#[cfg(test)]
extern crate std;

pub mod calibration;
pub mod overlay;
pub mod temporal;
pub mod transform;
pub mod volume;

pub use calibration::{CalibrationSet, Modality};
pub use overlay::{ConductivityField, MultiModalOverlay, OverlaySample, PlanarField};
pub use temporal::{ClockModel, NearestMatch, SamplePair, TemporalAligner};
pub use transform::{CoordinateTransformer, Rotation3, Translation3};
pub use volume::{SliceGeometry, StandardReconstructor, VolumetricReconstructor};

/// Re-exported spatial types so downstream crates need not depend on
/// `tpt-biosig-core` directly for fusion work.
pub use core_types::{ConductivityMap2D, SpatialCoordinate, TissueVolume};

/// Crate version marker, mirrored by the other workspace crates.
pub const FUSION_VERSION: &str = "0.1.0";

/// Failure modes of the fusion pipeline.
///
/// Every fallible operation in this crate is infallible-by-construction apart
/// from geometry and capacity validation, so this enum stays small and
/// `Copy`-cheap for firmware error propagation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FusionError {
    /// Input dimensions disagree (e.g. sample count vs slice geometry) or a
    /// geometric parameter such as a pixel pitch is non-positive.
    DimensionMismatch,
    /// A fixed-size buffer cannot hold the requested result.
    CapacityExceeded,
    /// A coordinate lies outside the region the operation is defined on.
    OutOfBounds,
}

impl core::fmt::Display for FusionError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let s = match self {
            FusionError::DimensionMismatch => "dimension mismatch",
            FusionError::CapacityExceeded => "capacity exceeded",
            FusionError::OutOfBounds => "coordinate out of bounds",
        };
        f.write_str(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_exposed() {
        assert_eq!(FUSION_VERSION, "0.1.0");
    }

    #[test]
    fn errors_are_displayable() {
        use std::string::ToString;
        assert_eq!(
            FusionError::CapacityExceeded.to_string(),
            "capacity exceeded"
        );
        assert_ne!(FusionError::OutOfBounds, FusionError::DimensionMismatch);
    }
}
