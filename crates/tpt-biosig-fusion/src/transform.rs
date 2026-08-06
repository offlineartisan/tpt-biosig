//! Rigid-body coordinate transforms between sensor frames.
//!
//! A [`CoordinateTransformer`] stores a 3x3 rotation `R` and a 3-vector
//! translation `t` and maps a point `p` expressed in the *source* frame into
//! the *destination* frame as `p' = R * p + t`.
//!
//! Everything here is stack-allocated (`Matrix<f32, 3, 3>` / `Vector<f32, 3>`)
//! and trigonometry comes from [`math::scalar`], so the module is usable in
//! `no_std` / `no_alloc` firmware builds.

use core_types::SpatialCoordinate;
use math::matrix::{Matrix, Vector};
use math::scalar::{abs, cos, sin, sqrt};

/// A 3x3 rotation matrix (row-major, `data[row][col]`).
pub type Rotation3 = Matrix<f32, 3, 3>;

/// A 3-element translation vector, in millimetres.
pub type Translation3 = Vector<f32, 3>;

/// The identity rotation, usable in `const` contexts.
pub const IDENTITY_ROTATION: Rotation3 =
    Matrix::new([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);

/// The zero translation, usable in `const` contexts.
pub const ZERO_TRANSLATION: Translation3 = Vector::new([0.0, 0.0, 0.0]);

/// Convert a [`SpatialCoordinate`] into a column [`Vector`].
#[inline]
pub fn coord_to_vector(p: &SpatialCoordinate) -> Vector<f32, 3> {
    Vector::new([p.x, p.y, p.z])
}

/// Convert a column [`Vector`] into a [`SpatialCoordinate`].
#[inline]
pub fn vector_to_coord(v: &Vector<f32, 3>) -> SpatialCoordinate {
    SpatialCoordinate::new(v.data[0], v.data[1], v.data[2])
}

/// Right-handed rotation of `angle_rad` about the X axis.
pub fn rotation_x(angle_rad: f32) -> Rotation3 {
    let (s, c) = (sin(angle_rad), cos(angle_rad));
    Matrix::new([[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]])
}

/// Right-handed rotation of `angle_rad` about the Y axis.
pub fn rotation_y(angle_rad: f32) -> Rotation3 {
    let (s, c) = (sin(angle_rad), cos(angle_rad));
    Matrix::new([[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]])
}

/// Right-handed rotation of `angle_rad` about the Z axis.
pub fn rotation_z(angle_rad: f32) -> Rotation3 {
    let (s, c) = (sin(angle_rad), cos(angle_rad));
    Matrix::new([[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]])
}

/// Rotation from intrinsic Euler angles applied X then Y then Z, i.e. the
/// composed matrix `Rz(yaw) * Ry(pitch) * Rx(roll)`.
///
/// All angles are radians.
pub fn rotation_from_euler_xyz(roll_rad: f32, pitch_rad: f32, yaw_rad: f32) -> Rotation3 {
    rotation_z(yaw_rad) * rotation_y(pitch_rad) * rotation_x(roll_rad)
}

/// Rotation of `angle_rad` about an arbitrary `axis`, via Rodrigues' formula.
///
/// The axis is normalised internally; a degenerate (near-zero) axis yields the
/// identity rotation rather than a NaN-filled matrix.
pub fn rotation_from_axis_angle(axis: &Vector<f32, 3>, angle_rad: f32) -> Rotation3 {
    let n = axis.norm();
    if n < 1e-9 {
        return IDENTITY_ROTATION;
    }
    let inv = 1.0 / n;
    let (x, y, z) = (axis.data[0] * inv, axis.data[1] * inv, axis.data[2] * inv);
    let s = sin(angle_rad);
    let c = cos(angle_rad);
    let k = 1.0 - c;
    Matrix::new([
        [c + x * x * k, x * y * k - z * s, x * z * k + y * s],
        [y * x * k + z * s, c + y * y * k, y * z * k - x * s],
        [z * x * k - y * s, z * y * k + x * s, c + z * z * k],
    ])
}

/// A rigid-body (rotation + translation) transform between two sensor frames.
///
/// The transform maps a point from its *source* frame into its *destination*
/// frame: `p_dst = R * p_src + t`. Because `R` is expected to be orthonormal,
/// [`CoordinateTransformer::inverse`] is computed analytically as
/// `(Rᵀ, -Rᵀ t)` without a general matrix inversion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoordinateTransformer {
    rotation: Rotation3,
    translation: Translation3,
}

impl CoordinateTransformer {
    /// The identity transform (no rotation, no translation).
    pub const IDENTITY: Self = Self::new(IDENTITY_ROTATION, ZERO_TRANSLATION);

    /// Build a transform from an explicit rotation and translation.
    pub const fn new(rotation: Rotation3, translation: Translation3) -> Self {
        Self {
            rotation,
            translation,
        }
    }

    /// The identity transform.
    pub const fn identity() -> Self {
        Self::IDENTITY
    }

    /// A pure translation (millimetres), with no rotation.
    pub const fn from_translation(translation: Translation3) -> Self {
        Self::new(IDENTITY_ROTATION, translation)
    }

    /// A pure translation given as three millimetre components.
    pub const fn from_translation_mm(x: f32, y: f32, z: f32) -> Self {
        Self::new(IDENTITY_ROTATION, Vector::new([x, y, z]))
    }

    /// A pure rotation, with no translation.
    pub const fn from_rotation(rotation: Rotation3) -> Self {
        Self::new(rotation, ZERO_TRANSLATION)
    }

    /// Build from Euler angles (radians, `Rz * Ry * Rx`) plus a translation.
    pub fn from_euler_translation(
        roll_rad: f32,
        pitch_rad: f32,
        yaw_rad: f32,
        translation: Translation3,
    ) -> Self {
        Self::new(
            rotation_from_euler_xyz(roll_rad, pitch_rad, yaw_rad),
            translation,
        )
    }

    /// Build from an axis-angle rotation plus a translation.
    pub fn from_axis_angle_translation(
        axis: &Vector<f32, 3>,
        angle_rad: f32,
        translation: Translation3,
    ) -> Self {
        Self::new(rotation_from_axis_angle(axis, angle_rad), translation)
    }

    /// The rotation component.
    #[inline]
    pub fn rotation(&self) -> Rotation3 {
        self.rotation
    }

    /// The translation component, in millimetres.
    #[inline]
    pub fn translation(&self) -> Translation3 {
        self.translation
    }

    /// Map a point from the source frame into the destination frame.
    pub fn transform_point(&self, p: &SpatialCoordinate) -> SpatialCoordinate {
        let v = coord_to_vector(p);
        let rotated = (self.rotation * v.as_matrix()).column(0);
        vector_to_coord(&(rotated + self.translation))
    }

    /// Map a free vector (a direction/offset) into the destination frame.
    ///
    /// Unlike [`Self::transform_point`] the translation is not applied.
    pub fn transform_vector(&self, v: &Vector<f32, 3>) -> Vector<f32, 3> {
        (self.rotation * v.as_matrix()).column(0)
    }

    /// Map a point from the destination frame back into the source frame.
    ///
    /// Equivalent to `self.inverse().transform_point(p)` but avoids
    /// materialising the inverse transform.
    pub fn inverse_transform_point(&self, p: &SpatialCoordinate) -> SpatialCoordinate {
        let d = Vector::new([
            p.x - self.translation.data[0],
            p.y - self.translation.data[1],
            p.z - self.translation.data[2],
        ]);
        let v = (self.rotation.transpose() * d.as_matrix()).column(0);
        vector_to_coord(&v)
    }

    /// The inverse transform, `(Rᵀ, -Rᵀ t)`.
    ///
    /// Exact only for orthonormal rotations; see
    /// [`Self::orthonormality_error`] to validate a calibration.
    pub fn inverse(&self) -> Self {
        let rt = self.rotation.transpose();
        let t = (rt * self.translation.as_matrix()).column(0);
        Self::new(rt, -t)
    }

    /// Composition: the transform equivalent to applying `self` first and then
    /// `other`.
    ///
    /// `self.then(other).transform_point(p) == other.transform_point(&self.transform_point(p))`
    pub fn then(&self, other: &Self) -> Self {
        let rotation = other.rotation * self.rotation;
        let translation =
            (other.rotation * self.translation.as_matrix()).column(0) + other.translation;
        Self::new(rotation, translation)
    }

    /// Frobenius norm of `Rᵀ R - I`; zero for a perfectly orthonormal rotation.
    pub fn orthonormality_error(&self) -> f32 {
        let e = self.rotation.transpose() * self.rotation - IDENTITY_ROTATION;
        e.norm()
    }

    /// Whether the rotation is orthonormal to within `tolerance`.
    pub fn is_rigid(&self, tolerance: f32) -> bool {
        self.orthonormality_error() <= tolerance
    }

    /// Distance between the two frames' origins, in millimetres.
    pub fn translation_magnitude(&self) -> f32 {
        sqrt(self.translation.dot(&self.translation))
    }

    /// Whether two transforms agree to within `tolerance` on every rotation and
    /// translation element. Useful for calibration regression checks.
    pub fn approx_eq(&self, other: &Self, tolerance: f32) -> bool {
        for r in 0..3 {
            for c in 0..3 {
                if abs(self.rotation.data[r][c] - other.rotation.data[r][c]) > tolerance {
                    return false;
                }
            }
            if abs(self.translation.data[r] - other.translation.data[r]) > tolerance {
                return false;
            }
        }
        true
    }
}

impl Default for CoordinateTransformer {
    fn default() -> Self {
        Self::IDENTITY
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use math::scalar::{FRAC_PI_2, PI};

    fn assert_close(a: &SpatialCoordinate, x: f32, y: f32, z: f32, tol: f32) {
        assert!(abs(a.x - x) < tol, "x: {} vs {}", a.x, x);
        assert!(abs(a.y - y) < tol, "y: {} vs {}", a.y, y);
        assert!(abs(a.z - z) < tol, "z: {} vs {}", a.z, z);
    }

    #[test]
    fn known_rotation_and_translation() {
        // 90 degrees about Z maps +X onto +Y, then shift by (1, 2, 3).
        let tf = CoordinateTransformer::new(rotation_z(FRAC_PI_2), Vector::new([1.0, 2.0, 3.0]));
        let p = SpatialCoordinate::new(1.0, 0.0, 0.0);
        assert_close(&tf.transform_point(&p), 1.0, 3.0, 3.0, 1e-4);

        // +Y maps onto -X.
        let q = SpatialCoordinate::new(0.0, 2.0, 0.0);
        assert_close(&tf.transform_point(&q), -1.0, 2.0, 3.0, 1e-4);
    }

    #[test]
    fn inverse_round_trips() {
        let tf = CoordinateTransformer::from_euler_translation(
            0.3,
            -0.7,
            1.1,
            Vector::new([4.0, -2.5, 9.0]),
        );
        let inv = tf.inverse();
        for p in [
            SpatialCoordinate::new(0.0, 0.0, 0.0),
            SpatialCoordinate::new(1.0, 2.0, 3.0),
            SpatialCoordinate::new(-7.5, 0.25, 12.0),
        ] {
            let back = inv.transform_point(&tf.transform_point(&p));
            assert_close(&back, p.x, p.y, p.z, 1e-3);
        }
    }

    #[test]
    fn inverse_transform_point_matches_inverse() {
        let tf = CoordinateTransformer::from_euler_translation(
            -0.4,
            0.2,
            0.9,
            Vector::new([1.0, 1.0, -3.0]),
        );
        let p = SpatialCoordinate::new(2.0, -1.0, 0.5);
        let world = tf.transform_point(&p);
        let a = tf.inverse().transform_point(&world);
        let b = tf.inverse_transform_point(&world);
        assert_close(&a, b.x, b.y, b.z, 1e-5);
        assert_close(&b, p.x, p.y, p.z, 1e-3);
    }

    #[test]
    fn composition_matches_sequential_application() {
        let a = CoordinateTransformer::new(rotation_x(0.6), Vector::new([1.0, 0.0, 0.0]));
        let b = CoordinateTransformer::new(rotation_z(-1.2), Vector::new([0.0, 5.0, 2.0]));
        let ab = a.then(&b);
        let p = SpatialCoordinate::new(3.0, -1.0, 2.0);
        let expected = b.transform_point(&a.transform_point(&p));
        assert_close(
            &ab.transform_point(&p),
            expected.x,
            expected.y,
            expected.z,
            1e-4,
        );
    }

    #[test]
    fn composition_with_inverse_is_identity() {
        let a = CoordinateTransformer::from_axis_angle_translation(
            &Vector::new([1.0, 1.0, 0.0]),
            0.85,
            Vector::new([2.0, -3.0, 4.0]),
        );
        let id = a.then(&a.inverse());
        assert!(id.approx_eq(&CoordinateTransformer::IDENTITY, 1e-3));
    }

    #[test]
    fn axis_angle_matches_axis_rotations() {
        let from_axis = rotation_from_axis_angle(&Vector::new([0.0, 0.0, 2.0]), 0.75);
        let direct = rotation_z(0.75);
        for r in 0..3 {
            for c in 0..3 {
                assert!(abs(from_axis.data[r][c] - direct.data[r][c]) < 1e-4);
            }
        }
        // Degenerate axis falls back to identity.
        let degenerate = rotation_from_axis_angle(&Vector::new([0.0, 0.0, 0.0]), 1.0);
        assert_eq!(degenerate, IDENTITY_ROTATION);
    }

    #[test]
    fn rotations_stay_orthonormal() {
        let tf = CoordinateTransformer::from_euler_translation(
            PI / 5.0,
            PI / 7.0,
            PI / 3.0,
            ZERO_TRANSLATION,
        );
        assert!(tf.is_rigid(1e-3), "error {}", tf.orthonormality_error());
    }

    #[test]
    fn translation_magnitude_is_euclidean() {
        let tf = CoordinateTransformer::from_translation_mm(3.0, 4.0, 0.0);
        assert!(abs(tf.translation_magnitude() - 5.0) < 1e-4);
    }
}
