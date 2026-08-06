//! Imaging-frame extraction for `GET /api/sessions/{id}/frame/{type}/{index}`.
//!
//! Every frame type is reduced to a common [`FrameView`] envelope — a
//! row-major `f32` grid plus dimensions and a value range — so the WASM
//! frontend can drive all of its viewers (NIR vein map, EIT heatmap,
//! ultrasound B-mode, 3D tissue volume, biopotential waveform) from a single
//! decoder.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use tpt_biosig_core::raw::BiometricPacket;

use crate::store::{PacketQuery, SessionStore, StoreError};

/// The imaging/derived frame types exposed by the REST API.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FrameKind {
    /// Grayscale near-infrared frame (vein map source).
    Nir,
    /// Log-compressed ultrasound envelope (B-mode scanline).
    Bmode,
    /// EIT conductivity grid reconstructed from impedance measurements.
    Eit,
    /// 3D tissue volume assembled by stacking NIR frames.
    Volume,
    /// Biopotential-style waveform derived from the PPG stream (ECG/EMG viewer
    /// source until a dedicated biopotential packet exists in
    /// `tpt-biosig-core`).
    Waveform,
}

impl FrameKind {
    /// Canonical lowercase name, as used in the URL path.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            FrameKind::Nir => "nir",
            FrameKind::Bmode => "bmode",
            FrameKind::Eit => "eit",
            FrameKind::Volume => "volume",
            FrameKind::Waveform => "waveform",
        }
    }
}

impl fmt::Display for FrameKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Returned when a frame type in the URL is not recognised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownFrameKind(pub String);

impl fmt::Display for UnknownFrameKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "unknown frame type '{}' (expected nir|bmode|eit|volume|waveform)",
            self.0
        )
    }
}

impl std::error::Error for UnknownFrameKind {}

impl FromStr for FrameKind {
    type Err = UnknownFrameKind;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "nir" | "vein" => Ok(FrameKind::Nir),
            "bmode" | "b-mode" | "ultrasound" | "us" => Ok(FrameKind::Bmode),
            "eit" | "conductivity" => Ok(FrameKind::Eit),
            "volume" | "voxel" | "tissue" => Ok(FrameKind::Volume),
            "waveform" | "ecg" | "emg" => Ok(FrameKind::Waveform),
            other => Err(UnknownFrameKind(other.to_string())),
        }
    }
}

/// A frame rendered into a normalised, JSON-friendly grid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrameView {
    /// Frame type.
    pub kind: FrameKind,
    /// Zero-based index of the frame within its modality stream.
    pub index: usize,
    /// Grid width in cells.
    pub width: u16,
    /// Grid height in cells.
    pub height: u16,
    /// Grid depth in slices (`1` for 2D frames).
    pub depth: u16,
    /// Source timestamp in microseconds (`0` when the modality carries none).
    pub timestamp_us: u64,
    /// Physical unit of `values` (e.g. `"dB"`, `"S/m"`, `"counts"`).
    pub units: String,
    /// Minimum value in `values`.
    pub min: f32,
    /// Maximum value in `values`.
    pub max: f32,
    /// Row-major (then slice-major) cell values.
    pub values: Vec<f32>,
    /// Optional binary overlay (e.g. NIR vein skeleton candidates), same
    /// layout as `values`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mask: Option<Vec<u8>>,
}

impl FrameView {
    fn new(
        kind: FrameKind,
        index: usize,
        width: u16,
        height: u16,
        depth: u16,
        timestamp_us: u64,
        units: &str,
        values: Vec<f32>,
    ) -> Self {
        let (min, max) = min_max(&values);
        Self {
            kind,
            index,
            width,
            height,
            depth,
            timestamp_us,
            units: units.to_string(),
            min,
            max,
            values,
            mask: None,
        }
    }

    /// Number of cells in the frame.
    #[must_use]
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// `true` when the frame carries no cells.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

fn min_max(values: &[f32]) -> (f32, f32) {
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    for v in values {
        if *v < min {
            min = *v;
        }
        if *v > max {
            max = *v;
        }
    }
    if values.is_empty() {
        (0.0, 0.0)
    } else {
        (min, max)
    }
}

/// Errors from frame extraction.
#[derive(Debug)]
pub enum FrameError {
    /// The store could not be read.
    Store(StoreError),
    /// The requested index does not exist for that modality.
    OutOfRange {
        /// Requested index.
        index: usize,
        /// Number of frames available.
        available: usize,
    },
    /// No source packets of the required modality exist in the session.
    NoData(FrameKind),
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameError::Store(e) => write!(f, "{e}"),
            FrameError::OutOfRange { index, available } => {
                write!(
                    f,
                    "frame index {index} out of range (available: {available})"
                )
            }
            FrameError::NoData(k) => write!(f, "no {k} data in session"),
        }
    }
}

impl std::error::Error for FrameError {}

impl From<StoreError> for FrameError {
    fn from(e: StoreError) -> Self {
        FrameError::Store(e)
    }
}

/// Number of samples per synthetic biopotential waveform window.
pub const WAVEFORM_WINDOW: usize = 512;
/// EIT reconstruction grid edge length (cells per side).
pub const EIT_GRID: u16 = 8;

/// Extract one frame of `kind` at `index` from session `session_id`.
///
/// # Errors
/// [`FrameError::Store`] when the session is unknown, [`FrameError::NoData`]
/// when the modality is absent and [`FrameError::OutOfRange`] when `index`
/// exceeds the number of available frames.
pub fn extract_frame(
    store: &dyn SessionStore,
    session_id: &str,
    kind: FrameKind,
    index: usize,
) -> Result<FrameView, FrameError> {
    match kind {
        FrameKind::Nir => nir_frame(store, session_id, index),
        FrameKind::Bmode => bmode_frame(store, session_id, index),
        FrameKind::Eit => eit_frame(store, session_id, index),
        FrameKind::Volume => volume_frame(store, session_id, index),
        FrameKind::Waveform => waveform_frame(store, session_id, index),
    }
}

fn fetch(
    store: &dyn SessionStore,
    session_id: &str,
    modality: &str,
) -> Result<Vec<BiometricPacket>, FrameError> {
    Ok(store.query_packets(session_id, &PacketQuery::all().with_modality(modality))?)
}

fn nir_frame(
    store: &dyn SessionStore,
    session_id: &str,
    index: usize,
) -> Result<FrameView, FrameError> {
    let packets = fetch(store, session_id, "nir")?;
    if packets.is_empty() {
        return Err(FrameError::NoData(FrameKind::Nir));
    }
    let pkt = packets.get(index).ok_or(FrameError::OutOfRange {
        index,
        available: packets.len(),
    })?;
    let BiometricPacket::Nir(img) = pkt else {
        return Err(FrameError::NoData(FrameKind::Nir));
    };
    let values: Vec<f32> = img.pixels.iter().map(|p| f32::from(*p)).collect();
    let mut view = FrameView::new(
        FrameKind::Nir,
        index,
        img.width,
        img.height,
        1,
        0,
        "counts",
        values,
    );
    view.mask = Some(vein_mask(&view.values));
    Ok(view)
}

/// Simple vein-candidate mask: pixels darker than the frame mean minus a
/// quarter of the dynamic range are flagged (NIR veins absorb more light and
/// therefore appear darker). Used as the skeleton overlay in the viewer.
fn vein_mask(values: &[f32]) -> Vec<u8> {
    if values.is_empty() {
        return Vec::new();
    }
    let (min, max) = min_max(values);
    let mean = values.iter().sum::<f32>() / values.len() as f32;
    let threshold = mean - (max - min) * 0.25;
    values.iter().map(|v| u8::from(*v <= threshold)).collect()
}

fn bmode_frame(
    store: &dyn SessionStore,
    session_id: &str,
    index: usize,
) -> Result<FrameView, FrameError> {
    let packets = fetch(store, session_id, "ultrasound")?;
    if packets.is_empty() {
        return Err(FrameError::NoData(FrameKind::Bmode));
    }
    let pkt = packets.get(index).ok_or(FrameError::OutOfRange {
        index,
        available: packets.len(),
    })?;
    let BiometricPacket::Ultrasound(frame) = pkt else {
        return Err(FrameError::NoData(FrameKind::Bmode));
    };
    // Envelope detection + 20*log10 compression, one scanline per frame.
    let values: Vec<f32> = frame
        .iq_data
        .iter()
        .map(|c| 20.0 * (c.magnitude() + 1e-6).log10())
        .collect();
    let width = u16::try_from(values.len()).unwrap_or(u16::MAX);
    Ok(FrameView::new(
        FrameKind::Bmode,
        index,
        width,
        1,
        1,
        frame.timestamp_us,
        "dB",
        values,
    ))
}

fn eit_frame(
    store: &dyn SessionStore,
    session_id: &str,
    index: usize,
) -> Result<FrameView, FrameError> {
    let packets = fetch(store, session_id, "impedance")?;
    if packets.is_empty() {
        return Err(FrameError::NoData(FrameKind::Eit));
    }
    // One "frame" is a sweep of `EIT_GRID` measurements; back-project each
    // measurement's conductivity (1/|Z|) onto the row addressed by its
    // electrode pair. This is a deliberately simple reconstruction — the full
    // solver lives in `tpt-biosig-impedance`.
    let per_frame = usize::from(EIT_GRID);
    let frames = packets.len().div_ceil(per_frame);
    if index >= frames {
        return Err(FrameError::OutOfRange {
            index,
            available: frames,
        });
    }
    let start = index * per_frame;
    let end = (start + per_frame).min(packets.len());
    let side = usize::from(EIT_GRID);
    let mut values = vec![0.0f32; side * side];
    for (row, pkt) in packets[start..end].iter().enumerate() {
        let BiometricPacket::Impedance(m) = pkt else {
            continue;
        };
        let sigma = if m.magnitude.abs() > f32::EPSILON {
            1.0 / m.magnitude
        } else {
            0.0
        };
        let (a, b) = m.electrode_pair;
        let ca = usize::from(a) % side;
        let cb = usize::from(b) % side;
        for col in 0..side {
            // Sensitivity falls off with distance from the driven pair.
            let da = col.abs_diff(ca) as f32;
            let db = col.abs_diff(cb) as f32;
            let w = 1.0 / (1.0 + da.min(db));
            values[row * side + col] += sigma * w;
        }
    }
    Ok(FrameView::new(
        FrameKind::Eit,
        index,
        EIT_GRID,
        EIT_GRID,
        1,
        0,
        "S/m",
        values,
    ))
}

fn volume_frame(
    store: &dyn SessionStore,
    session_id: &str,
    index: usize,
) -> Result<FrameView, FrameError> {
    let packets = fetch(store, session_id, "nir")?;
    let slices: Vec<&tpt_biosig_core::raw::NirImage> = packets
        .iter()
        .filter_map(|p| match p {
            BiometricPacket::Nir(img) => Some(img),
            _ => None,
        })
        .collect();
    if slices.is_empty() {
        return Err(FrameError::NoData(FrameKind::Volume));
    }
    if index >= slices.len() {
        return Err(FrameError::OutOfRange {
            index,
            available: slices.len(),
        });
    }
    // The volume starts at `index` and stacks every remaining NIR slice that
    // shares the first slice's geometry.
    let width = slices[index].width;
    let height = slices[index].height;
    let mut values = Vec::new();
    let mut depth = 0u16;
    for img in &slices[index..] {
        if img.width != width || img.height != height {
            break;
        }
        values.extend(img.pixels.iter().map(|p| f32::from(*p)));
        depth = depth.saturating_add(1);
    }
    Ok(FrameView::new(
        FrameKind::Volume,
        index,
        width,
        height,
        depth,
        0,
        "counts",
        values,
    ))
}

fn waveform_frame(
    store: &dyn SessionStore,
    session_id: &str,
    index: usize,
) -> Result<FrameView, FrameError> {
    let packets = fetch(store, session_id, "ppg")?;
    if packets.is_empty() {
        return Err(FrameError::NoData(FrameKind::Waveform));
    }
    let windows = packets.len().div_ceil(WAVEFORM_WINDOW);
    if index >= windows {
        return Err(FrameError::OutOfRange {
            index,
            available: windows,
        });
    }
    let start = index * WAVEFORM_WINDOW;
    let end = (start + WAVEFORM_WINDOW).min(packets.len());
    let slice = &packets[start..end];
    let mut timestamp_us = 0;
    let mut values = Vec::with_capacity(slice.len());
    for (i, pkt) in slice.iter().enumerate() {
        if let BiometricPacket::Ppg(s) = pkt {
            if i == 0 {
                timestamp_us = s.timestamp_us;
            }
            // AC component proxy: IR minus Red keeps the pulsatile term and
            // suppresses the DC perfusion offset.
            values.push(s.ir as f32 - s.red as f32);
        }
    }
    let width = u16::try_from(values.len()).unwrap_or(u16::MAX);
    Ok(FrameView::new(
        FrameKind::Waveform,
        index,
        width,
        1,
        1,
        timestamp_us,
        "counts",
        values,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{seed_demo_session, BackendSessionStore};

    fn store() -> BackendSessionStore {
        let s = BackendSessionStore::in_memory();
        seed_demo_session(&s, "s1", 32).expect("seed");
        s
    }

    #[test]
    fn parses_kinds() {
        assert_eq!(FrameKind::from_str("NIR"), Ok(FrameKind::Nir));
        assert_eq!(FrameKind::from_str("b-mode"), Ok(FrameKind::Bmode));
        assert_eq!(FrameKind::from_str("ecg"), Ok(FrameKind::Waveform));
        assert!(FrameKind::from_str("bogus").is_err());
    }

    #[test]
    fn nir_frame_has_mask() {
        let s = store();
        let f = extract_frame(&s, "s1", FrameKind::Nir, 0).expect("frame");
        assert_eq!(f.width, 8);
        assert_eq!(f.height, 8);
        assert_eq!(f.len(), 64);
        let mask = f.mask.expect("mask");
        assert_eq!(mask.len(), 64);
        assert!(mask.iter().any(|m| *m == 1));
    }

    #[test]
    fn bmode_is_log_compressed() {
        let s = store();
        let f = extract_frame(&s, "s1", FrameKind::Bmode, 0).expect("frame");
        assert_eq!(f.units, "dB");
        assert_eq!(f.len(), 64);
        assert!(f.max >= f.min);
    }

    #[test]
    fn eit_grid_shape() {
        let s = store();
        let f = extract_frame(&s, "s1", FrameKind::Eit, 0).expect("frame");
        assert_eq!(f.width, EIT_GRID);
        assert_eq!(f.len(), usize::from(EIT_GRID) * usize::from(EIT_GRID));
        assert!(f.max > 0.0);
    }

    #[test]
    fn volume_stacks_slices() {
        let s = store();
        let f = extract_frame(&s, "s1", FrameKind::Volume, 0).expect("frame");
        assert_eq!(f.depth, 1);
        assert_eq!(f.len(), 64);
    }

    #[test]
    fn waveform_window() {
        let s = store();
        let f = extract_frame(&s, "s1", FrameKind::Waveform, 0).expect("frame");
        assert_eq!(f.len(), 32);
    }

    #[test]
    fn out_of_range_index() {
        let s = store();
        assert!(matches!(
            extract_frame(&s, "s1", FrameKind::Nir, 9),
            Err(FrameError::OutOfRange { .. })
        ));
    }

    #[test]
    fn missing_modality() {
        let s = BackendSessionStore::in_memory();
        s.create_session("empty", "e", "subj").expect("create");
        assert!(matches!(
            extract_frame(&s, "empty", FrameKind::Nir, 0),
            Err(FrameError::NoData(FrameKind::Nir))
        ));
    }
}
