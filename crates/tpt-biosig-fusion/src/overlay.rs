//! Multi-modal overlay: sampling heterogeneous planar modalities in one frame.
//!
//! [`MultiModalOverlay`] bundles the three planar products of the band —
//! vascular imagery from the NIR camera, tissue composition from the electrode
//! array's EIT reconstruction, and B-mode from the ultrasound probe — each with
//! its own placement in the shared world frame. A single world coordinate can
//! then be sampled across all three modalities at once, which is what an
//! anatomical overlay or a joint classifier consumes.
//!
//! Fields borrow their pixel data (`&[f32]` / `&ConductivityMap2D`), so no
//! copies and no allocations are made.

use crate::calibration::{CalibrationSet, Modality};
use crate::transform::CoordinateTransformer;
use crate::FusionError;
use core_types::{ConductivityMap2D, SpatialCoordinate};
use math::scalar::{abs, floor};

/// Tolerance, in pixels, for accepting samples that land marginally outside a
/// field because of floating-point error at the boundary.
const EDGE_EPS: f32 = 1e-3;

/// Default half-thickness of the slab a planar modality is considered to
/// represent, in millimetres.
pub const DEFAULT_SLAB_HALF_THICKNESS_MM: f32 = 1.0;

/// Bilinear lookup in a row-major `width x height` grid at fractional pixel
/// coordinates, or `None` outside the grid.
fn bilinear(data: &[f32], width: u16, height: u16, fx: f32, fy: f32) -> Option<f32> {
    if width == 0 || height == 0 {
        return None;
    }
    let (w, h) = (width as f32 - 1.0, height as f32 - 1.0);
    if fx < -EDGE_EPS || fy < -EDGE_EPS || fx > w + EDGE_EPS || fy > h + EDGE_EPS {
        return None;
    }
    let cx = if fx < 0.0 {
        0.0
    } else if fx > w {
        w
    } else {
        fx
    };
    let cy = if fy < 0.0 {
        0.0
    } else if fy > h {
        h
    } else {
        fy
    };
    let x0 = floor(cx) as usize;
    let y0 = floor(cy) as usize;
    let x1 = if x0 + 1 < width as usize { x0 + 1 } else { x0 };
    let y1 = if y0 + 1 < height as usize { y0 + 1 } else { y0 };
    let tx = cx - x0 as f32;
    let ty = cy - y0 as f32;
    let stride = width as usize;
    let v00 = *data.get(y0 * stride + x0)?;
    let v10 = *data.get(y0 * stride + x1)?;
    let v01 = *data.get(y1 * stride + x0)?;
    let v11 = *data.get(y1 * stride + x1)?;
    let top = v00 + tx * (v10 - v00);
    let bottom = v01 + tx * (v11 - v01);
    Some(top + ty * (bottom - top))
}

/// A planar scalar field placed in the world frame.
///
/// Pixel `(col, row)` sits at local `(col * pitch, row * pitch, 0)`; the
/// transform maps that local frame into the world frame. A world point is
/// considered to hit the field when it lies within `slab_half_thickness_mm` of
/// the plane and inside the pixel extent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanarField<'a> {
    width: u16,
    height: u16,
    pixel_pitch_mm: f32,
    slab_half_thickness_mm: f32,
    transform: CoordinateTransformer,
    data: &'a [f32],
}

impl<'a> PlanarField<'a> {
    /// Build a planar field.
    ///
    /// # Errors
    ///
    /// [`FusionError::DimensionMismatch`] if `data.len() != width * height`, if
    /// either dimension is zero, or if `pixel_pitch_mm` is not positive.
    pub fn new(
        width: u16,
        height: u16,
        pixel_pitch_mm: f32,
        transform: CoordinateTransformer,
        data: &'a [f32],
    ) -> Result<Self, FusionError> {
        if width == 0
            || height == 0
            || !(pixel_pitch_mm > 0.0)
            || data.len() != width as usize * height as usize
        {
            return Err(FusionError::DimensionMismatch);
        }
        Ok(Self {
            width,
            height,
            pixel_pitch_mm,
            slab_half_thickness_mm: DEFAULT_SLAB_HALF_THICKNESS_MM,
            transform,
            data,
        })
    }

    /// Override the slab half-thickness (mm) this plane is taken to represent.
    pub fn with_slab_half_thickness_mm(mut self, half_thickness_mm: f32) -> Self {
        self.slab_half_thickness_mm = if half_thickness_mm >= 0.0 {
            half_thickness_mm
        } else {
            0.0
        };
        self
    }

    /// Field width in pixels.
    #[inline]
    pub const fn width(&self) -> u16 {
        self.width
    }

    /// Field height in pixels.
    #[inline]
    pub const fn height(&self) -> u16 {
        self.height
    }

    /// Distance between adjacent pixel centres, in millimetres.
    #[inline]
    pub const fn pixel_pitch_mm(&self) -> f32 {
        self.pixel_pitch_mm
    }

    /// Half-thickness of the represented slab, in millimetres.
    #[inline]
    pub const fn slab_half_thickness_mm(&self) -> f32 {
        self.slab_half_thickness_mm
    }

    /// The local-to-world transform.
    #[inline]
    pub const fn transform(&self) -> CoordinateTransformer {
        self.transform
    }

    /// The borrowed, row-major pixel data.
    #[inline]
    pub const fn data(&self) -> &'a [f32] {
        self.data
    }

    /// World position of pixel `(col, row)`.
    pub fn world_point(&self, col: u16, row: u16) -> SpatialCoordinate {
        self.transform.transform_point(&SpatialCoordinate::new(
            col as f32 * self.pixel_pitch_mm,
            row as f32 * self.pixel_pitch_mm,
            0.0,
        ))
    }

    /// Bilinearly sample the field at a world position.
    ///
    /// Returns `None` if the point is off the plane's slab or outside the
    /// pixel extent.
    pub fn sample_world(&self, p: &SpatialCoordinate) -> Option<f32> {
        let local = self.transform.inverse_transform_point(p);
        if abs(local.z) > self.slab_half_thickness_mm {
            return None;
        }
        let fx = local.x / self.pixel_pitch_mm;
        let fy = local.y / self.pixel_pitch_mm;
        bilinear(self.data, self.width, self.height, fx, fy)
    }
}

/// A [`ConductivityMap2D`] placed in the world frame.
///
/// Behaves like [`PlanarField`] but reads directly from the EIT product type,
/// so no copy of the conductivity grid is required.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConductivityField<'a> {
    map: &'a ConductivityMap2D,
    cell_pitch_mm: f32,
    slab_half_thickness_mm: f32,
    transform: CoordinateTransformer,
}

impl<'a> ConductivityField<'a> {
    /// Build a conductivity field.
    ///
    /// # Errors
    ///
    /// [`FusionError::DimensionMismatch`] if the map's cell count does not
    /// match `width * height`, if either dimension is zero, or if
    /// `cell_pitch_mm` is not positive.
    pub fn new(
        map: &'a ConductivityMap2D,
        cell_pitch_mm: f32,
        transform: CoordinateTransformer,
    ) -> Result<Self, FusionError> {
        if map.width == 0
            || map.height == 0
            || !(cell_pitch_mm > 0.0)
            || map.cells.len() != map.width as usize * map.height as usize
        {
            return Err(FusionError::DimensionMismatch);
        }
        Ok(Self {
            map,
            cell_pitch_mm,
            slab_half_thickness_mm: DEFAULT_SLAB_HALF_THICKNESS_MM,
            transform,
        })
    }

    /// Override the slab half-thickness (mm) this map is taken to represent.
    pub fn with_slab_half_thickness_mm(mut self, half_thickness_mm: f32) -> Self {
        self.slab_half_thickness_mm = if half_thickness_mm >= 0.0 {
            half_thickness_mm
        } else {
            0.0
        };
        self
    }

    /// The borrowed conductivity map.
    #[inline]
    pub const fn map(&self) -> &'a ConductivityMap2D {
        self.map
    }

    /// Distance between adjacent cell centres, in millimetres.
    #[inline]
    pub const fn cell_pitch_mm(&self) -> f32 {
        self.cell_pitch_mm
    }

    /// The local-to-world transform.
    #[inline]
    pub const fn transform(&self) -> CoordinateTransformer {
        self.transform
    }

    /// Bilinearly sample conductivity (S/m) at a world position.
    pub fn sample_world(&self, p: &SpatialCoordinate) -> Option<f32> {
        let local = self.transform.inverse_transform_point(p);
        if abs(local.z) > self.slab_half_thickness_mm {
            return None;
        }
        let fx = local.x / self.cell_pitch_mm;
        let fy = local.y / self.cell_pitch_mm;
        bilinear(&self.map.cells, self.map.width, self.map.height, fx, fy)
    }
}

/// The three modality values sampled at one world position.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OverlaySample {
    /// Vascular / vein density from the NIR camera (normalised intensity).
    pub vascular: Option<f32>,
    /// Tissue composition from the electrode array (conductivity, S/m).
    pub composition: Option<f32>,
    /// B-mode echogenicity from the ultrasound probe (normalised amplitude).
    pub acoustic: Option<f32>,
}

impl OverlaySample {
    /// Whether every modality produced a value at this position.
    #[inline]
    pub const fn is_complete(&self) -> bool {
        self.vascular.is_some() && self.composition.is_some() && self.acoustic.is_some()
    }

    /// Whether at least one modality produced a value.
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.vascular.is_none() && self.composition.is_none() && self.acoustic.is_none()
    }

    /// Number of modalities that produced a value, in `0..=3`.
    pub const fn coverage(&self) -> u8 {
        let mut n = 0;
        if self.vascular.is_some() {
            n += 1;
        }
        if self.composition.is_some() {
            n += 1;
        }
        if self.acoustic.is_some() {
            n += 1;
        }
        n
    }

    /// Collapse to a plain tuple, substituting `fallback` for missing values.
    pub fn to_tuple_or(&self, fallback: f32) -> (f32, f32, f32) {
        (
            self.vascular.unwrap_or(fallback),
            self.composition.unwrap_or(fallback),
            self.acoustic.unwrap_or(fallback),
        )
    }
}

/// Vascular, tissue-composition and B-mode data co-registered in the world frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MultiModalOverlay<'a> {
    /// Optical (NIR) vascular field.
    pub vascular: PlanarField<'a>,
    /// Impedance (EIT) tissue-composition field.
    pub composition: ConductivityField<'a>,
    /// Acoustic (B-mode) field.
    pub acoustic: PlanarField<'a>,
}

impl<'a> MultiModalOverlay<'a> {
    /// Bundle three already-placed fields.
    pub const fn new(
        vascular: PlanarField<'a>,
        composition: ConductivityField<'a>,
        acoustic: PlanarField<'a>,
    ) -> Self {
        Self {
            vascular,
            composition,
            acoustic,
        }
    }

    /// Bundle three sensor-local products, placing each with the extrinsics
    /// held in `calibration`.
    ///
    /// The caller supplies the pixel/cell pitch of each modality; placement
    /// comes from [`CalibrationSet`], so the modalities land in the shared
    /// world frame without the caller handling transforms directly.
    #[allow(clippy::too_many_arguments)]
    pub fn from_calibration(
        calibration: &CalibrationSet,
        vascular: &'a [f32],
        vascular_dims: (u16, u16),
        vascular_pitch_mm: f32,
        composition: &'a ConductivityMap2D,
        composition_pitch_mm: f32,
        acoustic: &'a [f32],
        acoustic_dims: (u16, u16),
        acoustic_pitch_mm: f32,
    ) -> Result<Self, FusionError> {
        Ok(Self::new(
            PlanarField::new(
                vascular_dims.0,
                vascular_dims.1,
                vascular_pitch_mm,
                calibration.to_world(Modality::NirCamera),
                vascular,
            )?,
            ConductivityField::new(
                composition,
                composition_pitch_mm,
                calibration.to_world(Modality::ElectrodeArray),
            )?,
            PlanarField::new(
                acoustic_dims.0,
                acoustic_dims.1,
                acoustic_pitch_mm,
                calibration.to_world(Modality::UltrasoundProbe),
                acoustic,
            )?,
        ))
    }

    /// Sample all three modalities at a world position.
    ///
    /// Missing modalities read as `0.0`; use
    /// [`Self::sample_world_checked`] when the distinction matters.
    pub fn sample_world(&self, p: &SpatialCoordinate) -> (f32, f32, f32) {
        self.sample_world_checked(p).to_tuple_or(0.0)
    }

    /// Sample all three modalities at a world position, preserving coverage
    /// information.
    pub fn sample_world_checked(&self, p: &SpatialCoordinate) -> OverlaySample {
        OverlaySample {
            vascular: self.vascular.sample_world(p),
            composition: self.composition.sample_world(p),
            acoustic: self.acoustic.sample_world(p),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use math::scalar::abs;

    fn ramp16() -> [f32; 16] {
        let mut v = [0.0f32; 16];
        for (i, s) in v.iter_mut().enumerate() {
            *s = i as f32;
        }
        v
    }

    fn map4x4(scale: f32) -> ConductivityMap2D {
        let mut m = ConductivityMap2D::new(4, 4);
        for i in 0..16 {
            m.cells.push(i as f32 * scale).unwrap();
        }
        m
    }

    #[test]
    fn planar_field_samples_pixel_centres() {
        let data = ramp16();
        let f = PlanarField::new(4, 4, 1.0, CoordinateTransformer::IDENTITY, &data).unwrap();
        // Pixel (2, 1) holds 1 * 4 + 2 = 6 at local/world (2, 1, 0).
        let v = f
            .sample_world(&SpatialCoordinate::new(2.0, 1.0, 0.0))
            .unwrap();
        assert!(abs(v - 6.0) < 1e-4, "v = {}", v);
    }

    #[test]
    fn planar_field_interpolates_and_bounds_check() {
        let data = ramp16();
        let f = PlanarField::new(4, 4, 1.0, CoordinateTransformer::IDENTITY, &data).unwrap();
        let mid = f
            .sample_world(&SpatialCoordinate::new(0.5, 0.0, 0.0))
            .unwrap();
        assert!(abs(mid - 0.5) < 1e-4, "mid = {}", mid);
        // Off the plane's slab.
        assert!(f
            .sample_world(&SpatialCoordinate::new(0.0, 0.0, 5.0))
            .is_none());
        // Outside the pixel extent.
        assert!(f
            .sample_world(&SpatialCoordinate::new(9.0, 0.0, 0.0))
            .is_none());
    }

    #[test]
    fn planar_field_honours_its_transform() {
        let data = ramp16();
        let f = PlanarField::new(
            4,
            4,
            1.0,
            CoordinateTransformer::from_translation_mm(10.0, 0.0, 0.0),
            &data,
        )
        .unwrap();
        // Local (2, 1) is now world (12, 1).
        let v = f
            .sample_world(&SpatialCoordinate::new(12.0, 1.0, 0.0))
            .unwrap();
        assert!(abs(v - 6.0) < 1e-4);
        assert!(f
            .sample_world(&SpatialCoordinate::new(2.0, 1.0, 0.0))
            .is_none());
    }

    #[test]
    fn slab_thickness_is_configurable() {
        let data = ramp16();
        let f = PlanarField::new(4, 4, 1.0, CoordinateTransformer::IDENTITY, &data)
            .unwrap()
            .with_slab_half_thickness_mm(6.0);
        assert!(f
            .sample_world(&SpatialCoordinate::new(0.0, 0.0, 5.0))
            .is_some());
    }

    #[test]
    fn conductivity_field_samples_the_map() {
        let map = map4x4(0.5);
        let f = ConductivityField::new(&map, 1.0, CoordinateTransformer::IDENTITY).unwrap();
        // Cell (2, 1) holds 6 * 0.5 = 3.0.
        let v = f
            .sample_world(&SpatialCoordinate::new(2.0, 1.0, 0.0))
            .unwrap();
        assert!(abs(v - 3.0) < 1e-4, "v = {}", v);
        assert!(abs(map.mean() - 3.75) < 1e-4);
    }

    #[test]
    fn field_construction_validates_dimensions() {
        let data = ramp16();
        assert!(PlanarField::new(5, 4, 1.0, CoordinateTransformer::IDENTITY, &data).is_err());
        assert!(PlanarField::new(4, 4, 0.0, CoordinateTransformer::IDENTITY, &data).is_err());
        let mut bad = ConductivityMap2D::new(4, 4);
        bad.cells.push(1.0).unwrap();
        assert!(ConductivityField::new(&bad, 1.0, CoordinateTransformer::IDENTITY).is_err());
    }

    #[test]
    fn overlay_samples_all_three_modalities() {
        let vasc = ramp16();
        let bmode = [2.0f32; 16];
        let map = map4x4(0.25);
        let overlay = MultiModalOverlay::new(
            PlanarField::new(4, 4, 1.0, CoordinateTransformer::IDENTITY, &vasc).unwrap(),
            ConductivityField::new(&map, 1.0, CoordinateTransformer::IDENTITY).unwrap(),
            PlanarField::new(4, 4, 1.0, CoordinateTransformer::IDENTITY, &bmode).unwrap(),
        );
        let s = overlay.sample_world_checked(&SpatialCoordinate::new(2.0, 1.0, 0.0));
        assert!(s.is_complete());
        assert_eq!(s.coverage(), 3);
        assert!(abs(s.vascular.unwrap() - 6.0) < 1e-4);
        assert!(abs(s.composition.unwrap() - 1.5) < 1e-4);
        assert!(abs(s.acoustic.unwrap() - 2.0) < 1e-4);

        let (v, c, a) = overlay.sample_world(&SpatialCoordinate::new(2.0, 1.0, 0.0));
        assert!(abs(v - 6.0) < 1e-4 && abs(c - 1.5) < 1e-4 && abs(a - 2.0) < 1e-4);
    }

    #[test]
    fn overlay_reports_partial_coverage() {
        let vasc = ramp16();
        let bmode = [2.0f32; 16];
        let map = map4x4(0.25);
        let overlay = MultiModalOverlay::new(
            PlanarField::new(4, 4, 1.0, CoordinateTransformer::IDENTITY, &vasc).unwrap(),
            ConductivityField::new(
                &map,
                1.0,
                CoordinateTransformer::from_translation_mm(100.0, 0.0, 0.0),
            )
            .unwrap(),
            PlanarField::new(4, 4, 1.0, CoordinateTransformer::IDENTITY, &bmode).unwrap(),
        );
        let s = overlay.sample_world_checked(&SpatialCoordinate::new(2.0, 1.0, 0.0));
        assert!(!s.is_complete());
        assert!(!s.is_empty());
        assert_eq!(s.coverage(), 2);
        assert_eq!(s.composition, None);
        // The tuple form substitutes zero.
        assert_eq!(
            overlay
                .sample_world(&SpatialCoordinate::new(2.0, 1.0, 0.0))
                .1,
            0.0
        );
    }

    #[test]
    fn overlay_from_calibration_places_each_modality() {
        let vasc = ramp16();
        let bmode = ramp16();
        let map = map4x4(1.0);
        let cal = CalibrationSet::standard();
        let overlay = MultiModalOverlay::from_calibration(
            &cal,
            &vasc,
            (4, 4),
            1.0,
            &map,
            1.0,
            &bmode,
            (4, 4),
            1.0,
        )
        .unwrap();

        // Electrode cell (0, 0) is at world (-16, 0, 0) per the calibration.
        let s = overlay.sample_world_checked(&SpatialCoordinate::new(-16.0, 0.0, 0.0));
        assert_eq!(s.composition, Some(0.0));

        // Ultrasound pixel (1, 2) is 2 mm deep, 1 mm lateral of the probe
        // origin at world (18, 0, 0) -> world (19, 0, -2), value 2 * 4 + 1 = 9.
        let s = overlay.sample_world_checked(&SpatialCoordinate::new(19.0, 0.0, -2.0));
        let a = s.acoustic.expect("acoustic sample");
        assert!(abs(a - 9.0) < 1e-2, "a = {}", a);
    }
}
