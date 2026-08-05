//! Volumetric reconstruction from arbitrarily oriented 2D slices.
//!
//! Modalities such as EIT and B-mode ultrasound produce planar images. Each
//! plane carries a [`CoordinateTransformer`] placing it in the shared world
//! frame; [`VolumetricReconstructor`] splats those samples onto a regular
//! voxel lattice and reports the resulting [`TissueVolume`].
//!
//! # Lattice
//!
//! Voxels are anchored to a *global* lattice: voxel index `i` along an axis
//! covers `[i * voxel_size, (i + 1) * voxel_size)` in world millimetres. The
//! reconstructor stores only the axis-aligned bounding box of the slices seen
//! so far, so adding a slice can grow the grid. Because the lattice is global,
//! growing is a pure integer re-indexing of the existing buffer and never
//! resamples or degrades already-accumulated data.
//!
//! Storage is a pair of fixed-size `[f32; NV]` buffers (accumulated value and
//! accumulated weight), so the type is `no_alloc`; `NV` bounds the number of
//! voxels and [`crate::FusionError::CapacityExceeded`] is returned if the
//! bounding box would need more.

use crate::transform::CoordinateTransformer;
use crate::FusionError;
use core_types::{SpatialCoordinate, TissueVolume};
use math::scalar::floor;

/// Default voxel budget: a 16x16x16 volume, or any other shape up to 4096 voxels.
pub const DEFAULT_MAX_VOXELS: usize = 4096;

/// Fractional tolerance (in voxel units) applied before flooring a world
/// coordinate onto the lattice.
///
/// Slice corners frequently land exactly on a voxel boundary, where the small
/// error of the `no_std` trigonometric approximations could otherwise drop the
/// point into the previous voxel and shrink the bounding box by one.
const SNAP_EPS: f32 = 1e-3;

/// Global lattice index of a world coordinate along one axis.
#[inline]
pub fn lattice_index(value_mm: f32, voxel_size_mm: f32) -> i32 {
    floor(value_mm / voxel_size_mm + SNAP_EPS) as i32
}

/// Placement and sampling geometry of one 2D slice.
///
/// Slice-local coordinates are `(col * pitch, row * pitch, 0)`, i.e. the image
/// lies in the local `z = 0` plane with its first pixel at the local origin.
/// `transform` maps that local frame into the shared world frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliceGeometry {
    width: u16,
    height: u16,
    pixel_pitch_mm: f32,
    transform: CoordinateTransformer,
}

impl SliceGeometry {
    /// Build a slice geometry. `pixel_pitch_mm` must be positive.
    pub fn new(
        width: u16,
        height: u16,
        pixel_pitch_mm: f32,
        transform: CoordinateTransformer,
    ) -> Result<Self, FusionError> {
        if width == 0 || height == 0 || !(pixel_pitch_mm > 0.0) {
            return Err(FusionError::DimensionMismatch);
        }
        Ok(Self {
            width,
            height,
            pixel_pitch_mm,
            transform,
        })
    }

    /// Number of pixels in the slice.
    #[inline]
    pub const fn sample_count(&self) -> usize {
        self.width as usize * self.height as usize
    }

    /// Slice width in pixels.
    #[inline]
    pub const fn width(&self) -> u16 {
        self.width
    }

    /// Slice height in pixels.
    #[inline]
    pub const fn height(&self) -> u16 {
        self.height
    }

    /// Distance between adjacent pixel centres, in millimetres.
    #[inline]
    pub const fn pixel_pitch_mm(&self) -> f32 {
        self.pixel_pitch_mm
    }

    /// The slice-local to world transform.
    #[inline]
    pub const fn transform(&self) -> CoordinateTransformer {
        self.transform
    }

    /// Position of pixel `(col, row)` in the slice-local frame.
    pub fn local_point(&self, col: u16, row: u16) -> SpatialCoordinate {
        SpatialCoordinate::new(
            col as f32 * self.pixel_pitch_mm,
            row as f32 * self.pixel_pitch_mm,
            0.0,
        )
    }

    /// Position of pixel `(col, row)` in the world frame.
    pub fn world_point(&self, col: u16, row: u16) -> SpatialCoordinate {
        self.transform.transform_point(&self.local_point(col, row))
    }

    /// The four slice corners in the world frame.
    ///
    /// A rigid transform maps the rectangle to a planar parallelogram, so the
    /// corners bound the whole slice exactly.
    pub fn world_corners(&self) -> [SpatialCoordinate; 4] {
        let (w, h) = (self.width - 1, self.height - 1);
        [
            self.world_point(0, 0),
            self.world_point(w, 0),
            self.world_point(0, h),
            self.world_point(w, h),
        ]
    }

    /// Inclusive global lattice index bounds `(min, max)` covered by the slice.
    pub fn lattice_bounds(&self, voxel_size_mm: f32) -> ([i32; 3], [i32; 3]) {
        let corners = self.world_corners();
        let first = [corners[0].x, corners[0].y, corners[0].z];
        let mut lo = [
            lattice_index(first[0], voxel_size_mm),
            lattice_index(first[1], voxel_size_mm),
            lattice_index(first[2], voxel_size_mm),
        ];
        let mut hi = lo;
        for c in corners.iter().skip(1) {
            let idx = [
                lattice_index(c.x, voxel_size_mm),
                lattice_index(c.y, voxel_size_mm),
                lattice_index(c.z, voxel_size_mm),
            ];
            for a in 0..3 {
                if idx[a] < lo[a] {
                    lo[a] = idx[a];
                }
                if idx[a] > hi[a] {
                    hi[a] = idx[a];
                }
            }
        }
        (lo, hi)
    }
}

/// Accumulates oriented 2D slices into a regular 3D voxel grid.
///
/// `NV` is the voxel capacity; use [`StandardReconstructor`] for the default.
#[derive(Clone, Debug)]
pub struct VolumetricReconstructor<const NV: usize> {
    voxel_size_mm: f32,
    /// Global lattice index of local voxel `(0, 0, 0)`.
    origin_index: [i32; 3],
    dims: [u16; 3],
    values: [f32; NV],
    weights: [f32; NV],
    slice_count: u16,
    has_data: bool,
}

/// A [`VolumetricReconstructor`] with the default voxel budget.
pub type StandardReconstructor = VolumetricReconstructor<DEFAULT_MAX_VOXELS>;

impl<const NV: usize> VolumetricReconstructor<NV> {
    /// Create an empty reconstructor with the given isotropic voxel size (mm).
    ///
    /// A non-positive `voxel_size_mm` is clamped to 1 mm.
    pub fn new(voxel_size_mm: f32) -> Self {
        Self {
            voxel_size_mm: if voxel_size_mm > 0.0 { voxel_size_mm } else { 1.0 },
            origin_index: [0; 3],
            dims: [0; 3],
            values: [0.0; NV],
            weights: [0.0; NV],
            slice_count: 0,
            has_data: false,
        }
    }

    /// Voxel capacity of this reconstructor.
    #[inline]
    pub const fn capacity(&self) -> usize {
        NV
    }

    /// The isotropic voxel edge length, in millimetres.
    #[inline]
    pub const fn voxel_size_mm(&self) -> f32 {
        self.voxel_size_mm
    }

    /// Number of slices accumulated so far.
    #[inline]
    pub const fn slice_count(&self) -> u16 {
        self.slice_count
    }

    /// Grid dimensions `(width, height, depth)` in voxels.
    #[inline]
    pub const fn dims(&self) -> (u16, u16, u16) {
        (self.dims[0], self.dims[1], self.dims[2])
    }

    /// The reconstructed volume descriptor.
    #[inline]
    pub const fn volume(&self) -> TissueVolume {
        TissueVolume::new(self.dims())
    }

    /// Number of voxels currently addressed by the grid.
    #[inline]
    pub const fn voxel_count(&self) -> usize {
        self.dims[0] as usize * self.dims[1] as usize * self.dims[2] as usize
    }

    /// World position of the minimum corner of voxel `(0, 0, 0)`.
    pub fn origin_world(&self) -> SpatialCoordinate {
        SpatialCoordinate::new(
            self.origin_index[0] as f32 * self.voxel_size_mm,
            self.origin_index[1] as f32 * self.voxel_size_mm,
            self.origin_index[2] as f32 * self.voxel_size_mm,
        )
    }

    /// World position of the maximum corner of the grid's bounding box.
    pub fn extent_world(&self) -> SpatialCoordinate {
        let o = self.origin_world();
        SpatialCoordinate::new(
            o.x + self.dims[0] as f32 * self.voxel_size_mm,
            o.y + self.dims[1] as f32 * self.voxel_size_mm,
            o.z + self.dims[2] as f32 * self.voxel_size_mm,
        )
    }

    /// World position of the centre of voxel `(i, j, k)`.
    pub fn voxel_center(&self, i: u16, j: u16, k: u16) -> SpatialCoordinate {
        let o = self.origin_world();
        let s = self.voxel_size_mm;
        SpatialCoordinate::new(
            o.x + (i as f32 + 0.5) * s,
            o.y + (j as f32 + 0.5) * s,
            o.z + (k as f32 + 0.5) * s,
        )
    }

    /// Discard all accumulated data and reset the bounding box.
    pub fn reset(&mut self) {
        self.origin_index = [0; 3];
        self.dims = [0; 3];
        self.slice_count = 0;
        self.has_data = false;
        for i in 0..NV {
            self.values[i] = 0.0;
            self.weights[i] = 0.0;
        }
    }

    /// Accumulate one 2D slice into the volume.
    ///
    /// `samples` is row-major with `geom.width() * geom.height()` entries. The
    /// grid grows to cover the slice's world bounding box, then each pixel is
    /// splatted into the voxel containing its world position; voxels receiving
    /// several samples hold their mean.
    ///
    /// # Errors
    ///
    /// * [`FusionError::DimensionMismatch`] if `samples` has the wrong length.
    /// * [`FusionError::CapacityExceeded`] if the grown grid needs more than
    ///   `NV` voxels or exceeds `u16` in any dimension.
    pub fn add_slice(
        &mut self,
        geom: &SliceGeometry,
        samples: &[f32],
    ) -> Result<(), FusionError> {
        if samples.len() != geom.sample_count() {
            return Err(FusionError::DimensionMismatch);
        }
        let (lo, hi) = geom.lattice_bounds(self.voxel_size_mm);
        self.grow_to_include(lo, hi)?;

        let width = geom.width();
        for row in 0..geom.height() {
            for col in 0..width {
                let world = geom.world_point(col, row);
                if let Some(idx) = self.linear_index_of(&world) {
                    let s = samples[row as usize * width as usize + col as usize];
                    self.values[idx] += s;
                    self.weights[idx] += 1.0;
                }
            }
        }
        self.slice_count = self.slice_count.saturating_add(1);
        Ok(())
    }

    /// Grow the grid so the inclusive lattice range `lo..=hi` fits.
    fn grow_to_include(&mut self, lo: [i32; 3], hi: [i32; 3]) -> Result<(), FusionError> {
        let (new_origin, new_dims) = if self.has_data {
            let mut origin = self.origin_index;
            let mut end = [0i32; 3];
            for a in 0..3 {
                let cur_end = self.origin_index[a] + self.dims[a] as i32 - 1;
                origin[a] = if lo[a] < origin[a] { lo[a] } else { origin[a] };
                end[a] = if hi[a] > cur_end { hi[a] } else { cur_end };
            }
            (origin, Self::span(origin, end)?)
        } else {
            (lo, Self::span(lo, hi)?)
        };

        let total = new_dims[0] as usize * new_dims[1] as usize * new_dims[2] as usize;
        if total > NV {
            return Err(FusionError::CapacityExceeded);
        }
        if self.has_data && new_origin == self.origin_index && new_dims == self.dims {
            return Ok(());
        }

        if self.has_data {
            self.remap(new_origin, new_dims, total);
        }
        self.origin_index = new_origin;
        self.dims = new_dims;
        self.has_data = true;
        Ok(())
    }

    /// Inclusive index span `hi - lo + 1` per axis, validated against `u16`.
    fn span(lo: [i32; 3], hi: [i32; 3]) -> Result<[u16; 3], FusionError> {
        let mut dims = [0u16; 3];
        for a in 0..3 {
            let n = hi[a] as i64 - lo[a] as i64 + 1;
            if n <= 0 || n > u16::MAX as i64 {
                return Err(FusionError::CapacityExceeded);
            }
            dims[a] = n as u16;
        }
        Ok(dims)
    }

    /// Re-index the buffers from the current grid onto a strictly larger one.
    ///
    /// Every voxel's new linear index is greater than or equal to its old one
    /// (the origin only moves towards negative indices and the strides only
    /// grow), so walking the old indices in descending order can never
    /// overwrite a value that has not been moved yet. This keeps the operation
    /// in place, with no scratch buffer.
    fn remap(&mut self, new_origin: [i32; 3], new_dims: [u16; 3], new_total: usize) {
        let old_dims = self.dims;
        let old_total = old_dims[0] as usize * old_dims[1] as usize * old_dims[2] as usize;
        let shift = [
            (self.origin_index[0] - new_origin[0]) as usize,
            (self.origin_index[1] - new_origin[1]) as usize,
            (self.origin_index[2] - new_origin[2]) as usize,
        ];

        // Cells beyond the old grid have never been written.
        for i in old_total..new_total {
            self.values[i] = 0.0;
            self.weights[i] = 0.0;
        }

        let ow = old_dims[0] as usize;
        let oh = old_dims[1] as usize;
        for old in (0..old_total).rev() {
            let x = old % ow;
            let y = (old / ow) % oh;
            let z = old / (ow * oh);
            let new = Self::linear(new_dims, x + shift[0], y + shift[1], z + shift[2]);
            if new != old {
                self.values[new] = self.values[old];
                self.weights[new] = self.weights[old];
                self.values[old] = 0.0;
                self.weights[old] = 0.0;
            }
        }
    }

    /// Row-major linear index within a grid of `dims`.
    #[inline]
    fn linear(dims: [u16; 3], x: usize, y: usize, z: usize) -> usize {
        (z * dims[1] as usize + y) * dims[0] as usize + x
    }

    /// Local voxel coordinates of a world point, if it lies inside the grid.
    pub fn voxel_of(&self, p: &SpatialCoordinate) -> Option<(u16, u16, u16)> {
        if !self.has_data {
            return None;
        }
        let mut out = [0u16; 3];
        let world = [p.x, p.y, p.z];
        for a in 0..3 {
            let idx = lattice_index(world[a], self.voxel_size_mm) - self.origin_index[a];
            if idx < 0 || idx >= self.dims[a] as i32 {
                return None;
            }
            out[a] = idx as u16;
        }
        Some((out[0], out[1], out[2]))
    }

    /// Linear buffer index of a world point, if inside the grid.
    fn linear_index_of(&self, p: &SpatialCoordinate) -> Option<usize> {
        let (i, j, k) = self.voxel_of(p)?;
        Some(Self::linear(
            self.dims,
            i as usize,
            j as usize,
            k as usize,
        ))
    }

    /// Mean value accumulated in voxel `(i, j, k)`.
    ///
    /// Returns `None` for out-of-range indices or voxels no slice reached.
    pub fn voxel(&self, i: u16, j: u16, k: u16) -> Option<f32> {
        if i >= self.dims[0] || j >= self.dims[1] || k >= self.dims[2] {
            return None;
        }
        let idx = Self::linear(self.dims, i as usize, j as usize, k as usize);
        let w = self.weights[idx];
        if w <= 0.0 {
            None
        } else {
            Some(self.values[idx] / w)
        }
    }

    /// Number of samples accumulated in voxel `(i, j, k)`.
    pub fn voxel_weight(&self, i: u16, j: u16, k: u16) -> f32 {
        if i >= self.dims[0] || j >= self.dims[1] || k >= self.dims[2] {
            return 0.0;
        }
        self.weights[Self::linear(self.dims, i as usize, j as usize, k as usize)]
    }

    /// Nearest-voxel sample of the reconstructed volume at a world position.
    ///
    /// Returns `0.0` outside the volume or in unfilled voxels; use
    /// [`Self::value_at_checked`] to distinguish those cases.
    pub fn value_at(&self, p: &SpatialCoordinate) -> f32 {
        self.value_at_checked(p).unwrap_or(0.0)
    }

    /// Nearest-voxel sample, or `None` when the position is outside the volume
    /// or falls in a voxel that no slice reached.
    pub fn value_at_checked(&self, p: &SpatialCoordinate) -> Option<f32> {
        let (i, j, k) = self.voxel_of(p)?;
        self.voxel(i, j, k)
    }

    /// Trilinearly interpolated sample at a world position.
    ///
    /// Neighbours outside the grid, or with zero weight, contribute `0.0`.
    pub fn sample_trilinear(&self, p: &SpatialCoordinate) -> f32 {
        if !self.has_data {
            return 0.0;
        }
        let o = self.origin_world();
        let s = self.voxel_size_mm;
        // Continuous voxel-centre coordinates.
        let fx = (p.x - o.x) / s - 0.5;
        let fy = (p.y - o.y) / s - 0.5;
        let fz = (p.z - o.z) / s - 0.5;
        let bx = floor(fx);
        let by = floor(fy);
        let bz = floor(fz);
        let (tx, ty, tz) = (fx - bx, fy - by, fz - bz);
        let (ix, iy, iz) = (bx as i32, by as i32, bz as i32);

        let mut acc = 0.0;
        for dz in 0..2i32 {
            let wz = if dz == 0 { 1.0 - tz } else { tz };
            for dy in 0..2i32 {
                let wy = if dy == 0 { 1.0 - ty } else { ty };
                for dx in 0..2i32 {
                    let wx = if dx == 0 { 1.0 - tx } else { tx };
                    let w = wx * wy * wz;
                    if w == 0.0 {
                        continue;
                    }
                    acc += w * self.fetch(ix + dx, iy + dy, iz + dz);
                }
            }
        }
        acc
    }

    /// Voxel mean at signed local indices, or `0.0` when unavailable.
    fn fetch(&self, i: i32, j: i32, k: i32) -> f32 {
        if i < 0 || j < 0 || k < 0 {
            return 0.0;
        }
        if i >= self.dims[0] as i32 || j >= self.dims[1] as i32 || k >= self.dims[2] as i32 {
            return 0.0;
        }
        self.voxel(i as u16, j as u16, k as u16).unwrap_or(0.0)
    }
}

impl<const NV: usize> Default for VolumetricReconstructor<NV> {
    fn default() -> Self {
        Self::new(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transform::rotation_x;
    use math::matrix::Vector;
    use math::scalar::{abs, FRAC_PI_2};

    fn slice_at(z_mm: f32) -> SliceGeometry {
        SliceGeometry::new(
            4,
            4,
            1.0,
            CoordinateTransformer::from_translation_mm(0.0, 0.0, z_mm),
        )
        .unwrap()
    }

    #[test]
    fn empty_reconstructor_has_zero_volume() {
        let r = VolumetricReconstructor::<64>::new(1.0);
        assert_eq!(r.dims(), (0, 0, 0));
        assert_eq!(r.volume().voxel_count, 0);
        assert_eq!(r.value_at(&SpatialCoordinate::new(0.0, 0.0, 0.0)), 0.0);
    }

    #[test]
    fn two_parallel_slices_span_the_bounding_box() {
        // Two 4x4 slices at 1 mm pitch: local extent 0..3 mm in x and y.
        // Placed at z = 0 and z = 2 -> bounding box 4 x 4 x 3 voxels.
        let mut r = VolumetricReconstructor::<512>::new(1.0);
        r.add_slice(&slice_at(0.0), &[1.0; 16]).unwrap();
        r.add_slice(&slice_at(2.0), &[2.0; 16]).unwrap();

        assert_eq!(r.dims(), (4, 4, 3));
        let vol = r.volume();
        assert_eq!(vol.dims, (4, 4, 3));
        assert_eq!(vol.voxel_count, 48);
        assert_eq!(r.slice_count(), 2);
    }

    #[test]
    fn growing_preserves_previously_accumulated_voxels() {
        let mut r = VolumetricReconstructor::<512>::new(1.0);
        r.add_slice(&slice_at(0.0), &[1.0; 16]).unwrap();
        // Every voxel of the first plane holds 1.0.
        for j in 0..4 {
            for i in 0..4 {
                assert_eq!(r.voxel(i, j, 0), Some(1.0));
            }
        }
        r.add_slice(&slice_at(2.0), &[2.0; 16]).unwrap();
        for j in 0..4 {
            for i in 0..4 {
                assert_eq!(r.voxel(i, j, 0), Some(1.0), "lost ({}, {}, 0)", i, j);
                assert_eq!(r.voxel(i, j, 2), Some(2.0), "missing ({}, {}, 2)", i, j);
                assert_eq!(r.voxel(i, j, 1), None, "gap filled at ({}, {}, 1)", i, j);
            }
        }
    }

    #[test]
    fn growing_towards_negative_indices_shifts_the_origin() {
        let mut r = VolumetricReconstructor::<512>::new(1.0);
        r.add_slice(&slice_at(0.0), &[1.0; 16]).unwrap();
        assert_eq!(r.dims(), (4, 4, 1));

        // A slice 2 mm below the first extends the box downwards.
        r.add_slice(&slice_at(-2.0), &[3.0; 16]).unwrap();
        assert_eq!(r.dims(), (4, 4, 3));
        let o = r.origin_world();
        assert!(abs(o.z + 2.0) < 1e-4, "origin z = {}", o.z);
        // Original plane is now the top layer, still intact.
        assert_eq!(r.voxel(0, 0, 2), Some(1.0));
        assert_eq!(r.voxel(3, 3, 2), Some(1.0));
        assert_eq!(r.voxel(0, 0, 0), Some(3.0));
    }

    #[test]
    fn growing_sideways_preserves_data() {
        let mut r = VolumetricReconstructor::<512>::new(1.0);
        r.add_slice(&slice_at(0.0), &[1.0; 16]).unwrap();
        let shifted = SliceGeometry::new(
            4,
            4,
            1.0,
            CoordinateTransformer::from_translation_mm(-2.0, -1.0, 0.0),
        )
        .unwrap();
        r.add_slice(&shifted, &[5.0; 16]).unwrap();
        // x spans -2..3 (6), y spans -1..3 (5), z single layer.
        assert_eq!(r.dims(), (6, 5, 1));
        // Original corner (0, 0, 0) world is now local (2, 1, 0); it received
        // one sample of 1.0 and one of 5.0.
        assert_eq!(r.voxel(2, 1, 0), Some(3.0));
        assert_eq!(r.voxel(5, 4, 0), Some(1.0));
        assert_eq!(r.voxel(0, 0, 0), Some(5.0));
    }

    #[test]
    fn orthogonal_slices_produce_the_expected_bounding_box() {
        // Slice A in the world XY plane, 4x4 at 1 mm -> x,y in 0..3, z = 0.
        // Slice B rotated 90 degrees about X, so its local +y becomes world +z
        // -> x in 0..3, y = 0, z in 0..3.
        let mut r = VolumetricReconstructor::<512>::new(1.0);
        r.add_slice(&slice_at(0.0), &[1.0; 16]).unwrap();

        let rotated = SliceGeometry::new(
            4,
            4,
            1.0,
            CoordinateTransformer::new(rotation_x(FRAC_PI_2), Vector::new([0.0, 0.0, 0.0])),
        )
        .unwrap();
        r.add_slice(&rotated, &[7.0; 16]).unwrap();

        assert_eq!(r.dims(), (4, 4, 4));
        assert_eq!(r.volume().voxel_count, 64);
        // The rotated plane sits at y = 0 and climbs in z.
        assert_eq!(r.voxel(0, 0, 3), Some(7.0));
        assert_eq!(r.voxel(3, 0, 3), Some(7.0));
    }

    #[test]
    fn value_at_samples_the_containing_voxel() {
        let mut r = VolumetricReconstructor::<512>::new(1.0);
        let mut samples = [0.0f32; 16];
        for (i, s) in samples.iter_mut().enumerate() {
            *s = i as f32;
        }
        r.add_slice(&slice_at(0.0), &samples).unwrap();

        // Pixel (2, 1) has value 1 * 4 + 2 = 6 and sits at world (2, 1, 0).
        assert_eq!(r.value_at(&SpatialCoordinate::new(2.0, 1.0, 0.0)), 6.0);
        assert_eq!(r.value_at(&SpatialCoordinate::new(2.4, 1.4, 0.4)), 6.0);
        // Outside the box.
        assert_eq!(r.value_at(&SpatialCoordinate::new(50.0, 0.0, 0.0)), 0.0);
        assert!(r
            .value_at_checked(&SpatialCoordinate::new(50.0, 0.0, 0.0))
            .is_none());
    }

    #[test]
    fn trilinear_interpolates_between_voxel_centres() {
        let mut r = VolumetricReconstructor::<512>::new(1.0);
        let samples = [
            0.0, 10.0, 0.0, 0.0, //
            0.0, 0.0, 0.0, 0.0, //
            0.0, 0.0, 0.0, 0.0, //
            0.0, 0.0, 0.0, 0.0,
        ];
        r.add_slice(&slice_at(0.0), &samples).unwrap();
        // Voxel (0,0,0) holds 0 and (1,0,0) holds 10; their centres are at
        // world x = 0.5 and 1.5 (origin corner is x = 0).
        let mid = r.sample_trilinear(&SpatialCoordinate::new(1.0, 0.5, 0.5));
        assert!(abs(mid - 5.0) < 1e-3, "mid = {}", mid);
        let at_centre = r.sample_trilinear(&SpatialCoordinate::new(1.5, 0.5, 0.5));
        assert!(abs(at_centre - 10.0) < 1e-3, "centre = {}", at_centre);
    }

    #[test]
    fn capacity_is_enforced() {
        let mut r = VolumetricReconstructor::<8>::new(1.0);
        assert_eq!(
            r.add_slice(&slice_at(0.0), &[1.0; 16]),
            Err(FusionError::CapacityExceeded)
        );
        assert_eq!(r.dims(), (0, 0, 0));
    }

    #[test]
    fn sample_length_is_validated() {
        let mut r = VolumetricReconstructor::<512>::new(1.0);
        assert_eq!(
            r.add_slice(&slice_at(0.0), &[1.0; 4]),
            Err(FusionError::DimensionMismatch)
        );
    }

    #[test]
    fn degenerate_geometry_is_rejected() {
        assert!(SliceGeometry::new(0, 4, 1.0, CoordinateTransformer::IDENTITY).is_err());
        assert!(SliceGeometry::new(4, 4, 0.0, CoordinateTransformer::IDENTITY).is_err());
    }

    #[test]
    fn reset_clears_the_grid() {
        let mut r = VolumetricReconstructor::<512>::new(1.0);
        r.add_slice(&slice_at(0.0), &[1.0; 16]).unwrap();
        r.reset();
        assert_eq!(r.dims(), (0, 0, 0));
        assert_eq!(r.slice_count(), 0);
        r.add_slice(&slice_at(5.0), &[2.0; 16]).unwrap();
        assert_eq!(r.dims(), (4, 4, 1));
        assert_eq!(r.voxel(0, 0, 0), Some(2.0));
    }
}
