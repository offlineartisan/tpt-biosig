//! Spatial and volumetric types.

use serde::{Deserialize, Serialize};

/// A point in 3D space (sensor-native units, e.g. mm).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SpatialCoordinate {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl SpatialCoordinate {
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    /// Euclidean distance to another coordinate.
    pub fn distance(&self, o: &Self) -> f32 {
        let dx = self.x - o.x;
        let dy = self.y - o.y;
        let dz = self.z - o.z;
        crate::math::scalar::sqrt(dx * dx + dy * dy + dz * dz)
    }
}

/// A 3D tissue volume. Voxel data is stored gateway-side (heap) for large
/// volumes; on-device this type carries only the grid dimensions and a
/// reference index. The `dims` are (width, height, depth).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TissueVolume {
    pub dims: (u16, u16, u16),
    /// Number of voxels (dims product) for quick sizing. Not allocated here.
    pub voxel_count: u32,
}

impl TissueVolume {
    pub const fn new(dims: (u16, u16, u16)) -> Self {
        let voxel_count = dims.0 as u32 * dims.1 as u32 * dims.2 as u32;
        Self { dims, voxel_count }
    }
}

/// A 2D conductivity grid produced by EIT reconstruction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConductivityMap2D {
    pub width: u16,
    pub height: u16,
    /// Row-major conductivity values (S/m), one per cell.
    pub cells: heapless::Vec<f32, 256>,
}

impl ConductivityMap2D {
    pub fn new(width: u16, height: u16) -> Self {
        Self {
            width,
            height,
            cells: heapless::Vec::new(),
        }
    }

    /// Mean conductivity (used as a sanity check in tests).
    pub fn mean(&self) -> f32 {
        if self.cells.is_empty() {
            return 0.0;
        }
        let mut s = 0.0;
        for c in &self.cells {
            s += *c;
        }
        s / self.cells.len() as f32
    }
}
