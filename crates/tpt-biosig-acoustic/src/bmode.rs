//! B-mode (brightness mode) image formation chain.
//!
//! ```text
//! beamformed RF ──► envelope detection ──► log compression ──► scan conversion
//!    (or I/Q)        (Hilbert magnitude)     (dB, dynamic range)   (polar → Cartesian)
//! ```
//!
//! Envelope detection uses the FFT-based Hilbert transform from [`dsp`]: the analytic signal `x + j·H{x}` has the RF pulse as
//! its real part and the quadrature component as its imaginary part, so its
//! magnitude is exactly the demodulated echo amplitude. When the front end
//! already delivers baseband I/Q, [`envelope_from_iq`] skips the transform and
//! takes the magnitude directly.

use core_types::UltrasoundFrame;
use dsp::hilbert;
use heapless::Vec as HVec;
use math::complex::Complex32;
use math::scalar::{abs, atan2, cos, ln, sin, sqrt};

/// Maximum number of samples in one scan line handled by this module.
pub const MAX_LINE_SAMPLES: usize = 256;
/// Maximum number of scan lines in a polar (pre-scan-conversion) image.
pub const MAX_POLAR_LINES: usize = 64;
/// Maximum number of pixels in a [`BmodeFrame`] (64 × 64).
pub const MAX_BMODE_PIXELS: usize = 4096;

/// `ln(10)`, used to turn the natural logarithm into a base-10 one.
const LN10: f32 = core::f32::consts::LN_10;

/// A fixed-capacity 8-bit greyscale B-mode image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BmodeFrame {
    /// Row-major greyscale pixels, `width * height` entries.
    pub pixels: HVec<u8, MAX_BMODE_PIXELS>,
    /// Image width in pixels.
    pub width: u16,
    /// Image height in pixels (depth axis).
    pub height: u16,
    /// Acquisition timestamp copied from the source frame (microseconds).
    pub timestamp_us: u64,
}

impl Default for BmodeFrame {
    fn default() -> Self {
        Self::new()
    }
}

impl BmodeFrame {
    /// An empty 0 × 0 frame.
    pub const fn new() -> Self {
        Self {
            pixels: HVec::new(),
            width: 0,
            height: 0,
            timestamp_us: 0,
        }
    }

    /// Allocate a zero-filled `width × height` frame.
    ///
    /// Returns `Err(())` when `width * height` exceeds [`MAX_BMODE_PIXELS`].
    pub fn with_size(width: u16, height: u16) -> Result<Self, ()> {
        let count = (width as usize) * (height as usize);
        if count > MAX_BMODE_PIXELS {
            return Err(());
        }
        let mut pixels = HVec::new();
        for _ in 0..count {
            pixels.push(0).map_err(|_| ())?;
        }
        Ok(Self {
            pixels,
            width,
            height,
            timestamp_us: 0,
        })
    }

    /// Pixel at `(x, y)`, or `0` when out of bounds.
    pub fn pixel(&self, x: usize, y: usize) -> u8 {
        if x >= self.width as usize || y >= self.height as usize {
            return 0;
        }
        self.pixels[y * self.width as usize + x]
    }

    /// Write the pixel at `(x, y)`; out-of-bounds writes are ignored.
    pub fn set_pixel(&mut self, x: usize, y: usize, value: u8) {
        if x >= self.width as usize || y >= self.height as usize {
            return;
        }
        let w = self.width as usize;
        self.pixels[y * w + x] = value;
    }

    /// `(x, y)` of the brightest pixel and its value, or `None` when empty.
    pub fn brightest(&self) -> Option<(usize, usize, u8)> {
        let w = self.width as usize;
        if w == 0 {
            return None;
        }
        let mut best = None;
        let mut best_v = 0u8;
        for (i, &v) in self.pixels.iter().enumerate() {
            if best.is_none() || v > best_v {
                best_v = v;
                best = Some((i % w, i / w));
            }
        }
        best.map(|(x, y)| (x, y, best_v))
    }

    /// Compress the greyscale pixels with run-length encoding for transmission
    /// over the link layer ([`link::rle_encode`]).
    ///
    /// Writes pairs of `[value, count]` into `out` and returns the number of
    /// bytes written. The frame's `width`/`height`/`timestamp_us` must be sent
    /// separately (e.g. as framing metadata) so the receiver can size and
    /// [`BmodeFrame::from_rle`] the image.
    pub fn compress_rle(&self, out: &mut [u8]) -> usize {
        link::rle_encode(&self.pixels, out)
    }

    /// Reconstruct a frame from an RLE-compressed payload produced by
    /// [`BmodeFrame::compress_rle`].
    ///
    /// `rle` must decode to exactly `width * height` pixels. Returns `Err(())`
    /// on a size mismatch or buffer overflow.
    pub fn from_rle(width: u16, height: u16, timestamp_us: u64, rle: &[u8]) -> Result<Self, ()> {
        let count = (width as usize) * (height as usize);
        if count > MAX_BMODE_PIXELS {
            return Err(());
        }
        let mut pixels = HVec::new();
        for _ in 0..count {
            pixels.push(0).map_err(|_| ())?;
        }
        let written = link::rle_decode(rle, &mut pixels);
        if written != count {
            return Err(());
        }
        Ok(Self {
            pixels,
            width,
            height,
            timestamp_us,
        })
    }
}

/// Envelope-detect a real RF scan line via the Hilbert transform.
///
/// `rf.len()` must be a power of two in `2..=`[`MAX_LINE_SAMPLES`]; `out`
/// receives `rf.len()` magnitude samples.
///
/// # Panics
/// Panics if the length constraints or `out.len() >= rf.len()` are violated.
pub fn envelope_from_rf(rf: &[f32], out: &mut [f32]) {
    let n = rf.len();
    assert!(
        n >= 2 && n <= MAX_LINE_SAMPLES && n.is_power_of_two(),
        "RF line length must be a power of two <= MAX_LINE_SAMPLES"
    );
    assert!(out.len() >= n, "envelope output buffer too small");

    let mut spectrum = [Complex32::ZERO; MAX_LINE_SAMPLES];
    let mut real = [0.0f32; MAX_LINE_SAMPLES];
    let mut imag = [0.0f32; MAX_LINE_SAMPLES];
    hilbert(rf, &mut spectrum[..n], &mut real[..n], &mut imag[..n]);
    for i in 0..n {
        out[i] = sqrt(real[i] * real[i] + imag[i] * imag[i]);
    }
}

/// Envelope of a baseband I/Q scan line: the sample-wise magnitude.
///
/// Returns the number of samples written (`min(iq.len(), out.len())`).
pub fn envelope_from_iq(iq: &[Complex32], out: &mut [f32]) -> usize {
    let n = iq.len().min(out.len());
    for i in 0..n {
        out[i] = iq[i].magnitude();
    }
    n
}

/// Envelope of the I/Q payload carried by a [`UltrasoundFrame`].
///
/// Returns the number of samples written.
pub fn envelope_from_frame(frame: &UltrasoundFrame, out: &mut [f32]) -> usize {
    envelope_from_iq(&frame.iq_data, out)
}

/// Amplitude ratio expressed in decibels: `20 · log10(value / reference)`.
///
/// Returns `f32::NEG_INFINITY` for a non-positive value or reference.
pub fn amplitude_db(value: f32, reference: f32) -> f32 {
    if value <= 0.0 || reference <= 0.0 {
        return f32::NEG_INFINITY;
    }
    20.0 * ln(value / reference) / LN10
}

/// Log compression with dynamic-range control.
///
/// Maps an envelope onto 8-bit display values: the reference amplitude becomes
/// `255` and anything `dynamic_range_db` below it (or quieter) becomes `0`,
/// linearly in dB in between. `gain_db` brightens (`> 0`) or darkens (`< 0`) the
/// whole image before clamping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LogCompressor {
    /// Displayed dynamic range in dB (typically 40–60 dB).
    pub dynamic_range_db: f32,
    /// Constant dB offset applied before clamping.
    pub gain_db: f32,
}

impl Default for LogCompressor {
    fn default() -> Self {
        Self::new(60.0)
    }
}

impl LogCompressor {
    /// Build a compressor with the given dynamic range and no extra gain.
    pub const fn new(dynamic_range_db: f32) -> Self {
        Self {
            dynamic_range_db,
            gain_db: 0.0,
        }
    }

    /// Map one envelope amplitude to an 8-bit display value.
    pub fn compress_sample(&self, value: f32, reference: f32) -> u8 {
        let dr = if self.dynamic_range_db > 0.0 {
            self.dynamic_range_db
        } else {
            1.0
        };
        let db = amplitude_db(value, reference) + self.gain_db;
        if !(db > -dr) {
            // Covers -inf, NaN-free underflow, and everything below the range.
            return 0;
        }
        let db = if db > 0.0 { 0.0 } else { db };
        let scaled = (db + dr) / dr * 255.0;
        if scaled >= 255.0 {
            255
        } else {
            scaled as u8
        }
    }

    /// Compress an envelope line against an explicit reference amplitude.
    pub fn compress(&self, envelope: &[f32], reference: f32, out: &mut [u8]) -> usize {
        let n = envelope.len().min(out.len());
        for i in 0..n {
            out[i] = self.compress_sample(envelope[i], reference);
        }
        n
    }

    /// Compress an envelope line using its own peak as the reference. Returns
    /// the reference amplitude that was used.
    pub fn compress_auto(&self, envelope: &[f32], out: &mut [u8]) -> f32 {
        let mut reference = 0.0f32;
        for &v in envelope {
            if v > reference {
                reference = v;
            }
        }
        self.compress(envelope, reference, out);
        reference
    }
}

/// Convenience wrapper: peak-referenced log compression with `dynamic_range_db`.
pub fn log_compress(envelope: &[f32], dynamic_range_db: f32, out: &mut [u8]) -> f32 {
    LogCompressor::new(dynamic_range_db).compress_auto(envelope, out)
}

/// Polar sampling grid of a pre-scan-conversion image.
///
/// The image is stored row-major as `polar[line * n_samples + sample]`, where
/// `line` indexes the steering angle and `sample` the range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PolarGeometry {
    /// Number of scan lines (angles).
    pub n_lines: usize,
    /// Number of range samples per line.
    pub n_samples: usize,
    /// Angle of the first line (radians from the array normal).
    pub angle_start_rad: f32,
    /// Angle increment between lines (radians).
    pub angle_step_rad: f32,
    /// Range of the first sample (m).
    pub r_start_m: f32,
    /// Range increment between samples (m).
    pub r_step_m: f32,
}

impl PolarGeometry {
    /// Angle (radians) of scan line `line`.
    pub fn angle_at(&self, line: usize) -> f32 {
        self.angle_start_rad + (line as f32) * self.angle_step_rad
    }

    /// Range (m) of sample `sample`.
    pub fn range_at(&self, sample: usize) -> f32 {
        self.r_start_m + (sample as f32) * self.r_step_m
    }

    /// Largest range covered by the grid (m).
    pub fn r_max_m(&self) -> f32 {
        self.range_at(self.n_samples.saturating_sub(1))
    }

    /// Angle of the last scan line (radians).
    pub fn angle_end_rad(&self) -> f32 {
        self.angle_at(self.n_lines.saturating_sub(1))
    }

    /// Cartesian bounding box `(x_min, x_max, z_min, z_max)` of the sector, in
    /// metres, with `z` the depth axis.
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        let r_max = self.r_max_m();
        let a0 = self.angle_start_rad;
        let a1 = self.angle_end_rad();
        let x0 = r_max * sin(a0);
        let x1 = r_max * sin(a1);
        let (x_min, x_max) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
        // Shallowest point of the sector is the near edge of the outermost line.
        let widest = if abs(a0) > abs(a1) { a0 } else { a1 };
        let z_min = (self.r_start_m * cos(widest)).max(0.0);
        (x_min, x_max, z_min, r_max)
    }

    /// Convert a Cartesian point `(x, z)` (metres) into fractional
    /// `(line, sample)` grid coordinates.
    pub fn to_grid(&self, x: f32, z: f32) -> (f32, f32) {
        let r = sqrt(x * x + z * z);
        let theta = atan2(x, z);
        let line = if abs(self.angle_step_rad) < 1e-12 {
            0.0
        } else {
            (theta - self.angle_start_rad) / self.angle_step_rad
        };
        let sample = if abs(self.r_step_m) < 1e-12 {
            0.0
        } else {
            (r - self.r_start_m) / self.r_step_m
        };
        (line, sample)
    }
}

/// Bilinearly sample the row-major polar image at fractional grid coordinates,
/// returning `0` outside the sector.
fn bilinear(polar: &[u8], geom: &PolarGeometry, line: f32, sample: f32) -> u8 {
    if line < 0.0 || sample < 0.0 {
        return 0;
    }
    let l0 = line as usize;
    let s0 = sample as usize;
    if l0 >= geom.n_lines || s0 >= geom.n_samples {
        return 0;
    }
    let l1 = (l0 + 1).min(geom.n_lines - 1);
    let s1 = (s0 + 1).min(geom.n_samples - 1);
    let fl = line - (l0 as f32);
    let fs = sample - (s0 as f32);

    let at = |l: usize, s: usize| -> f32 {
        let idx = l * geom.n_samples + s;
        if idx < polar.len() {
            polar[idx] as f32
        } else {
            0.0
        }
    };
    let top = at(l0, s0) * (1.0 - fs) + at(l0, s1) * fs;
    let bottom = at(l1, s0) * (1.0 - fs) + at(l1, s1) * fs;
    let v = top * (1.0 - fl) + bottom * fl;
    if v >= 255.0 {
        255
    } else if v <= 0.0 {
        0
    } else {
        (v + 0.5) as u8
    }
}

/// Scan conversion: resample a polar `(r, θ)` image onto a Cartesian `(x, z)`
/// raster using bilinear interpolation.
///
/// `polar` is row-major `[line][sample]`. Pixels whose Cartesian position falls
/// outside the sector are left at `0`.
///
/// Returns `Err(())` if `width * height` exceeds [`MAX_BMODE_PIXELS`].
pub fn scan_convert(
    polar: &[u8],
    geom: &PolarGeometry,
    width: u16,
    height: u16,
) -> Result<BmodeFrame, ()> {
    let mut frame = BmodeFrame::with_size(width, height)?;
    if width == 0 || height == 0 || geom.n_lines == 0 || geom.n_samples == 0 {
        return Ok(frame);
    }
    let (x_min, x_max, z_min, z_max) = geom.bounds();
    let w = width as f32;
    let h = height as f32;
    let dx = if w > 0.0 { (x_max - x_min) / w } else { 0.0 };
    let dz = if h > 0.0 { (z_max - z_min) / h } else { 0.0 };

    for py in 0..height as usize {
        let z = z_min + ((py as f32) + 0.5) * dz;
        for px in 0..width as usize {
            let x = x_min + ((px as f32) + 0.5) * dx;
            let (line, sample) = geom.to_grid(x, z);
            let v = bilinear(polar, geom, line, sample);
            frame.set_pixel(px, py, v);
        }
    }
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_types::MAX_SAMPLES;
    use math::scalar::{exp, TWO_PI};

    fn argmax(v: &[f32]) -> usize {
        let mut best = 0;
        let mut best_v = f32::NEG_INFINITY;
        for (i, &x) in v.iter().enumerate() {
            if x > best_v {
                best_v = x;
                best = i;
            }
        }
        best
    }

    #[test]
    fn rf_envelope_peaks_at_reflector_depth() {
        // 64-sample RF line: a 4-samples-per-cycle tone burst at depth 20.
        const N: usize = 64;
        let depth = 20.0f32;
        let sigma = 2.0f32;
        let mut rf = [0.0f32; N];
        for (n, slot) in rf.iter_mut().enumerate() {
            let dt = (n as f32) - depth;
            *slot = exp(-(dt * dt) / (2.0 * sigma * sigma)) * cos(TWO_PI * dt / 4.0);
        }
        let mut env = [0.0f32; N];
        envelope_from_rf(&rf, &mut env);
        let peak = argmax(&env);
        assert!(
            (peak as i32 - 20).abs() <= 1,
            "envelope peak at {peak}, expected 20"
        );
        assert!(env[peak] > 0.9, "peak envelope {} too small", env[peak]);
        // Far from the reflector the envelope must collapse.
        assert!(env[0] < 0.05 && env[N - 1] < 0.05);
    }

    #[test]
    fn iq_envelope_peaks_at_reflector_depth() {
        const N: usize = 64;
        let depth = 12.0f32;
        let sigma = 2.5f32;
        let mut iq = [Complex32::ZERO; N];
        for (n, slot) in iq.iter_mut().enumerate() {
            let dt = (n as f32) - depth;
            let mag = exp(-(dt * dt) / (2.0 * sigma * sigma));
            *slot = Complex32::from_polar(mag, 0.7 * dt);
        }
        let mut env = [0.0f32; N];
        let written = envelope_from_iq(&iq, &mut env);
        assert_eq!(written, N);
        assert_eq!(argmax(&env), 12);
        assert!((env[12] - 1.0).abs() < 1e-3);
    }

    #[test]
    fn envelope_from_ultrasound_frame() {
        let mut iq = heapless::Vec::<Complex32, MAX_SAMPLES>::new();
        for n in 0..32 {
            let dt = (n as f32) - 8.0;
            let mag = exp(-(dt * dt) / 8.0);
            iq.push(Complex32::from_polar(mag, 0.3 * dt)).unwrap();
        }
        let frame = UltrasoundFrame {
            iq_data: iq,
            timestamp_us: 42,
        };
        let mut env = [0.0f32; 32];
        let n = envelope_from_frame(&frame, &mut env);
        assert_eq!(n, 32);
        assert_eq!(argmax(&env), 8);
    }

    #[test]
    fn log_compression_maps_dynamic_range() {
        let env = [1.0f32, 0.1, 0.01, 0.001, 0.0001];
        let mut out = [0u8; 5];
        let reference = log_compress(&env, 60.0, &mut out);
        assert!((reference - 1.0).abs() < 1e-6);
        // 0 dB, -20 dB, -40 dB, -60 dB, below range.
        assert_eq!(out[0], 255);
        assert!((out[1] as i32 - 170).abs() <= 2, "got {}", out[1]);
        assert!((out[2] as i32 - 85).abs() <= 2, "got {}", out[2]);
        assert!(out[3] <= 2, "got {}", out[3]);
        assert_eq!(out[4], 0);
    }

    #[test]
    fn log_compression_gain_and_range() {
        let c = LogCompressor {
            dynamic_range_db: 40.0,
            gain_db: 20.0,
        };
        // -20 dB plus 20 dB of gain saturates at full brightness.
        assert_eq!(c.compress_sample(0.1, 1.0), 255);
        // -60 dB plus 20 dB of gain is -40 dB: exactly at the floor.
        assert!(c.compress_sample(0.001, 1.0) <= 2);
        assert_eq!(c.compress_sample(0.0, 1.0), 0);
    }

    #[test]
    fn amplitude_db_known_ratios() {
        assert!(amplitude_db(1.0, 1.0).abs() < 1e-4);
        assert!((amplitude_db(0.5, 1.0) + 6.0206).abs() < 1e-2);
        assert!(amplitude_db(0.0, 1.0).is_infinite());
    }

    #[test]
    fn scan_conversion_places_target_at_cartesian_position() {
        let geom = PolarGeometry {
            n_lines: 8,
            n_samples: 16,
            angle_start_rad: -0.4,
            angle_step_rad: 0.1,
            r_start_m: 0.010,
            r_step_m: 0.001,
        };
        // Bright 3x3 blob centred on line 4 (theta = 0.0), sample 8 (r = 18 mm).
        let mut polar = [0u8; 8 * 16];
        for (dl, lw) in [(-1i32, 120u8), (0, 255), (1, 120)] {
            for (ds, sw) in [(-1i32, 120u8), (0, 255), (1, 120)] {
                let l = 4 + dl;
                let s = 8 + ds;
                let v = ((lw as u32 * sw as u32) / 255) as u8;
                polar[(l as usize) * geom.n_samples + s as usize] = v;
            }
        }

        let frame = scan_convert(&polar, &geom, 32, 32).unwrap();
        assert_eq!(frame.width, 32);
        assert_eq!(frame.height, 32);
        assert_eq!(frame.pixels.len(), 32 * 32);

        // Expected Cartesian location of (r = 18 mm, theta = 0).
        let (x_min, x_max, z_min, z_max) = geom.bounds();
        let expect_x = (0.0 - x_min) / (x_max - x_min) * 32.0;
        let expect_y = (0.018 - z_min) / (z_max - z_min) * 32.0;

        let (bx, by, bv) = frame.brightest().unwrap();
        assert!(bv > 200, "brightest pixel only {bv}");
        assert!(
            (bx as f32 - expect_x).abs() <= 3.0 && (by as f32 - expect_y).abs() <= 3.0,
            "target at ({bx}, {by}), expected ~({expect_x:.1}, {expect_y:.1})"
        );
        // Corners lie outside the sector and must stay black.
        assert_eq!(frame.pixel(0, 0), 0);
        assert_eq!(frame.pixel(31, 0), 0);
    }

    #[test]
    fn scan_conversion_rejects_oversized_frames() {
        let geom = PolarGeometry {
            n_lines: 4,
            n_samples: 4,
            angle_start_rad: 0.0,
            angle_step_rad: 0.1,
            r_start_m: 0.01,
            r_step_m: 0.001,
        };
        let polar = [0u8; 16];
        assert!(scan_convert(&polar, &geom, 128, 128).is_err());
    }

    #[test]
    fn frame_pixel_accessors() {
        let mut f = BmodeFrame::with_size(4, 3).unwrap();
        assert_eq!(f.pixels.len(), 12);
        f.set_pixel(2, 1, 200);
        assert_eq!(f.pixel(2, 1), 200);
        assert_eq!(f.pixel(9, 9), 0);
        f.set_pixel(9, 9, 5); // ignored
        assert_eq!(f.brightest(), Some((2, 1, 200)));
    }

    #[test]
    fn full_pipeline_rf_to_frame() {
        // Four identical scan lines, each with one reflector -> a bright arc.
        const N: usize = 32;
        let mut polar = [0u8; 4 * N];
        for line in 0..4 {
            let mut rf = [0.0f32; N];
            for (n, slot) in rf.iter_mut().enumerate() {
                let dt = (n as f32) - 10.0;
                *slot = exp(-(dt * dt) / 8.0) * cos(TWO_PI * dt / 4.0);
            }
            let mut env = [0.0f32; N];
            envelope_from_rf(&rf, &mut env);
            let mut row = [0u8; N];
            log_compress(&env, 40.0, &mut row);
            polar[line * N..(line + 1) * N].copy_from_slice(&row);
        }
        let geom = PolarGeometry {
            n_lines: 4,
            n_samples: N,
            angle_start_rad: -0.15,
            angle_step_rad: 0.1,
            r_start_m: 0.005,
            r_step_m: 0.0005,
        };
        let frame = scan_convert(&polar, &geom, 24, 24).unwrap();
        let (_, _, bv) = frame.brightest().unwrap();
        assert!(bv > 200, "expected a bright reflector arc, got {bv}");
    }

    #[test]
    fn bmode_rle_transport_roundtrip() {
        let mut frame = BmodeFrame::with_size(8, 8).unwrap();
        frame.timestamp_us = 42;
        for y in 0..8 {
            for x in 0..8 {
                frame.set_pixel(x, y, ((x * 16 + y * 3) % 256) as u8);
            }
        }
        // Compress for transmission (RLE may expand non-repeating data; it is
        // still a valid, decodable framing).
        let mut rle = [0u8; 256];
        let n = frame.compress_rle(&mut rle);
        assert!(n > 0, "RLE produced no bytes");
        // Reconstruct on the receiver from framing metadata + RLE payload.
        let back = BmodeFrame::from_rle(frame.width, frame.height, frame.timestamp_us, &rle[..n])
            .expect("decode");
        assert_eq!(back, frame);
    }

    #[test]
    fn bmode_rle_rejects_size_mismatch() {
        let frame = BmodeFrame::with_size(4, 4).unwrap();
        let mut rle = [0u8; 64];
        let n = frame.compress_rle(&mut rle);
        // Claiming a larger size than the RLE decodes to must fail.
        assert!(BmodeFrame::from_rle(8, 8, 0, &rle[..n]).is_err());
    }
}
