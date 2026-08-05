//! Fixed extrinsic calibration between the sensor frames of the band.
//!
//! Every modality measures in its own local frame. Fusion needs one shared
//! *world* frame; this module defines that frame and the factory-calibrated
//! rigid transforms that map each sensor into it.
//!
//! # World frame
//!
//! The world frame is anchored to the wrist-worn band's dorsal reference
//! fiducial:
//!
//! * `+X` — along the forearm, pointing distally (towards the hand)
//! * `+Y` — across the wrist, pointing from the ulnar to the radial side
//! * `+Z` — outward, away from the skin surface
//!
//! Units are millimetres. The skin surface is nominally the `z = 0` plane, so
//! tissue depth is negative `z`.

use crate::transform::{
    rotation_from_euler_xyz, CoordinateTransformer, Rotation3, Translation3, IDENTITY_ROTATION,
};
use math::matrix::Vector;
use math::scalar::FRAC_PI_2;

/// The sensing modalities that participate in fusion.
///
/// Each variant identifies both a physical sensor frame (see
/// [`CalibrationSet`]) and a clock domain (see
/// [`crate::temporal::TemporalAligner`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Modality {
    /// Near-infrared camera producing vascular / vein-density imagery.
    NirCamera,
    /// Ultrasound probe producing B-mode acoustic slices.
    UltrasoundProbe,
    /// Electrode array producing EIT conductivity maps.
    ElectrodeArray,
}

impl Modality {
    /// Number of distinct modalities.
    pub const COUNT: usize = 3;

    /// All modalities, in dense-index order.
    pub const ALL: [Modality; Self::COUNT] = [
        Modality::NirCamera,
        Modality::UltrasoundProbe,
        Modality::ElectrodeArray,
    ];

    /// Dense array index for this modality, in `0..COUNT`.
    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Modality::NirCamera => 0,
            Modality::UltrasoundProbe => 1,
            Modality::ElectrodeArray => 2,
        }
    }

    /// Short, stable identifier suitable for logs and telemetry tags.
    pub const fn name(self) -> &'static str {
        match self {
            Modality::NirCamera => "nir_camera",
            Modality::UltrasoundProbe => "ultrasound_probe",
            Modality::ElectrodeArray => "electrode_array",
        }
    }
}

/// Origin of the NIR camera frame in world coordinates (mm): the sensor sits on
/// the band's inner rim, 40 mm above the skin surface, centred on the fiducial.
pub const NIR_CAMERA_TRANSLATION_MM: [f32; 3] = [0.0, 0.0, 40.0];

/// Euler angles (roll, pitch, yaw in radians) of the NIR camera frame.
///
/// The camera looks back down at the skin, so its optical axis is world `-Z`;
/// a 180 degree roll about `X` flips the image `y` axis accordingly.
pub const NIR_CAMERA_EULER_RAD: [f32; 3] = [math::scalar::PI, 0.0, 0.0];

/// Origin of the ultrasound probe frame in world coordinates (mm): the probe
/// footprint contacts the skin 18 mm distal of the fiducial.
pub const ULTRASOUND_PROBE_TRANSLATION_MM: [f32; 3] = [18.0, 0.0, 0.0];

/// Euler angles (roll, pitch, yaw in radians) of the ultrasound probe frame.
///
/// The probe's scan plane is spanned by its local `x` (lateral, along the
/// forearm) and local `y` (axial depth). A -90 degree roll about `X` maps that
/// local `+y` depth axis onto world `-Z`, i.e. into the tissue.
pub const ULTRASOUND_PROBE_EULER_RAD: [f32; 3] = [-FRAC_PI_2, 0.0, 0.0];

/// Origin of the electrode array frame in world coordinates (mm): the array is
/// flush with the skin, 16 mm proximal of the fiducial.
pub const ELECTRODE_ARRAY_TRANSLATION_MM: [f32; 3] = [-16.0, 0.0, 0.0];

/// Euler angles (roll, pitch, yaw in radians) of the electrode array frame.
///
/// The array is coplanar with the skin, so its local plane is the world `XY`
/// plane and no rotation is required.
pub const ELECTRODE_ARRAY_EULER_RAD: [f32; 3] = [0.0, 0.0, 0.0];

/// Build a translation vector from a millimetre triple.
#[inline]
pub const fn translation_mm(t: [f32; 3]) -> Translation3 {
    Vector::new([t[0], t[1], t[2]])
}

/// Build a rotation from a `[roll, pitch, yaw]` radian triple.
#[inline]
pub fn rotation_euler(e: [f32; 3]) -> Rotation3 {
    if e[0] == 0.0 && e[1] == 0.0 && e[2] == 0.0 {
        return IDENTITY_ROTATION;
    }
    rotation_from_euler_xyz(e[0], e[1], e[2])
}

/// Factory calibration mapping the NIR camera frame into the world frame.
pub fn nir_camera_to_world() -> CoordinateTransformer {
    CoordinateTransformer::new(
        rotation_euler(NIR_CAMERA_EULER_RAD),
        translation_mm(NIR_CAMERA_TRANSLATION_MM),
    )
}

/// Factory calibration mapping the ultrasound probe frame into the world frame.
pub fn ultrasound_probe_to_world() -> CoordinateTransformer {
    CoordinateTransformer::new(
        rotation_euler(ULTRASOUND_PROBE_EULER_RAD),
        translation_mm(ULTRASOUND_PROBE_TRANSLATION_MM),
    )
}

/// Factory calibration mapping the electrode array frame into the world frame.
pub fn electrode_array_to_world() -> CoordinateTransformer {
    CoordinateTransformer::new(
        rotation_euler(ELECTRODE_ARRAY_EULER_RAD),
        translation_mm(ELECTRODE_ARRAY_TRANSLATION_MM),
    )
}

/// Factory calibration for a single [`Modality`].
pub fn to_world(modality: Modality) -> CoordinateTransformer {
    match modality {
        Modality::NirCamera => nir_camera_to_world(),
        Modality::UltrasoundProbe => ultrasound_probe_to_world(),
        Modality::ElectrodeArray => electrode_array_to_world(),
    }
}

/// The complete set of sensor-to-world extrinsics.
///
/// [`CalibrationSet::standard`] returns the factory geometry; individual
/// transforms can be overridden after an in-field calibration routine via
/// [`CalibrationSet::set`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CalibrationSet {
    transforms: [CoordinateTransformer; Modality::COUNT],
}

impl CalibrationSet {
    /// Build from explicit sensor-to-world transforms, in [`Modality::ALL`] order.
    pub const fn new(transforms: [CoordinateTransformer; Modality::COUNT]) -> Self {
        Self { transforms }
    }

    /// The factory calibration described by this module's constants.
    pub fn standard() -> Self {
        Self::new([
            nir_camera_to_world(),
            ultrasound_probe_to_world(),
            electrode_array_to_world(),
        ])
    }

    /// A calibration where every sensor frame coincides with the world frame.
    ///
    /// Useful for tests and for bring-up before extrinsics are measured.
    pub const fn identity() -> Self {
        Self::new([CoordinateTransformer::IDENTITY; Modality::COUNT])
    }

    /// Sensor-to-world transform for `modality`.
    #[inline]
    pub fn to_world(&self, modality: Modality) -> CoordinateTransformer {
        self.transforms[modality.index()]
    }

    /// World-to-sensor transform for `modality`.
    #[inline]
    pub fn from_world(&self, modality: Modality) -> CoordinateTransformer {
        self.transforms[modality.index()].inverse()
    }

    /// Transform mapping points from the `from` sensor frame directly into the
    /// `to` sensor frame, routed through the shared world frame.
    pub fn between(&self, from: Modality, to: Modality) -> CoordinateTransformer {
        self.to_world(from).then(&self.from_world(to))
    }

    /// Override the extrinsics of one modality (e.g. after re-calibration).
    #[inline]
    pub fn set(&mut self, modality: Modality, transform: CoordinateTransformer) {
        self.transforms[modality.index()] = transform;
    }

    /// Builder-style variant of [`Self::set`].
    pub fn with_transform(mut self, modality: Modality, transform: CoordinateTransformer) -> Self {
        self.set(modality, transform);
        self
    }

    /// Whether every stored rotation is orthonormal to within `tolerance`.
    pub fn is_valid(&self, tolerance: f32) -> bool {
        let mut i = 0;
        while i < Modality::COUNT {
            if !self.transforms[i].is_rigid(tolerance) {
                return false;
            }
            i += 1;
        }
        true
    }
}

impl Default for CalibrationSet {
    fn default() -> Self {
        Self::standard()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_types::SpatialCoordinate;
    use math::scalar::abs;

    #[test]
    fn modality_indices_are_dense_and_unique() {
        for (i, m) in Modality::ALL.iter().enumerate() {
            assert_eq!(m.index(), i);
            assert!(!m.name().is_empty());
        }
    }

    #[test]
    fn standard_calibration_is_rigid() {
        let cal = CalibrationSet::standard();
        assert!(cal.is_valid(1e-3));
    }

    #[test]
    fn electrode_array_origin_maps_to_its_world_offset() {
        let cal = CalibrationSet::standard();
        let p = cal
            .to_world(Modality::ElectrodeArray)
            .transform_point(&SpatialCoordinate::new(0.0, 0.0, 0.0));
        assert!(abs(p.x - ELECTRODE_ARRAY_TRANSLATION_MM[0]) < 1e-4);
        assert!(abs(p.y) < 1e-4);
        assert!(abs(p.z) < 1e-4);
    }

    #[test]
    fn ultrasound_depth_axis_points_into_tissue() {
        let cal = CalibrationSet::standard();
        // 10 mm along the probe's local +y (axial depth) must land 10 mm below
        // the skin surface, i.e. at world z = -10.
        let p = cal
            .to_world(Modality::UltrasoundProbe)
            .transform_point(&SpatialCoordinate::new(0.0, 10.0, 0.0));
        assert!(abs(p.x - 18.0) < 1e-3, "x = {}", p.x);
        assert!(abs(p.y) < 1e-3, "y = {}", p.y);
        assert!(abs(p.z + 10.0) < 1e-3, "z = {}", p.z);
    }

    #[test]
    fn nir_camera_sits_above_the_skin() {
        let cal = CalibrationSet::standard();
        let p = cal
            .to_world(Modality::NirCamera)
            .transform_point(&SpatialCoordinate::new(0.0, 0.0, 0.0));
        assert!(abs(p.z - 40.0) < 1e-3);
    }

    #[test]
    fn between_round_trips_through_world() {
        let cal = CalibrationSet::standard();
        let a_to_b = cal.between(Modality::NirCamera, Modality::UltrasoundProbe);
        let b_to_a = cal.between(Modality::UltrasoundProbe, Modality::NirCamera);
        let p = SpatialCoordinate::new(2.0, -3.0, 1.5);
        let back = b_to_a.transform_point(&a_to_b.transform_point(&p));
        assert!(abs(back.x - p.x) < 1e-3);
        assert!(abs(back.y - p.y) < 1e-3);
        assert!(abs(back.z - p.z) < 1e-3);
    }

    #[test]
    fn between_matches_manual_world_routing() {
        let cal = CalibrationSet::standard();
        let p = SpatialCoordinate::new(1.0, 4.0, -2.0);
        let via_world = cal
            .from_world(Modality::ElectrodeArray)
            .transform_point(&cal.to_world(Modality::NirCamera).transform_point(&p));
        let direct = cal
            .between(Modality::NirCamera, Modality::ElectrodeArray)
            .transform_point(&p);
        assert!(abs(direct.x - via_world.x) < 1e-3);
        assert!(abs(direct.y - via_world.y) < 1e-3);
        assert!(abs(direct.z - via_world.z) < 1e-3);
    }

    #[test]
    fn overrides_are_applied() {
        let cal = CalibrationSet::identity()
            .with_transform(
                Modality::NirCamera,
                CoordinateTransformer::from_translation_mm(1.0, 2.0, 3.0),
            );
        let p = cal
            .to_world(Modality::NirCamera)
            .transform_point(&SpatialCoordinate::new(0.0, 0.0, 0.0));
        assert_eq!((p.x, p.y, p.z), (1.0, 2.0, 3.0));
    }
}
