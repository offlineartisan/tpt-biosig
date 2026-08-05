//! Pupil tracking and gaze estimation for small near-infrared (NIR) eye
//! cameras.
//!
//! The pipeline is deliberately allocation-free and single-buffer: the caller
//! owns the grayscale frame and the tracker only keeps a 256-bin histogram plus
//! a handful of accumulators on the stack.
//!
//! Stages performed by [`PupilTracker::track`]:
//!
//! 1. **Histogram** — one pass over the frame builds a 256-bin intensity
//!    histogram.
//! 2. **IR-glare isolation** — corneal specular reflections from the IR
//!    illuminator saturate a *small* number of pixels. The top of the histogram
//!    is walked downwards and the brightest levels whose cumulative population
//!    stays below [`PupilTrackerConfig::max_glare_fraction`] (and which sit at
//!    or above [`PupilTrackerConfig::min_glare_level`]) are declared glare and
//!    removed from the statistics, so they cannot bias the threshold.
//! 3. **Adaptive threshold** — Otsu's method (maximum between-class variance)
//!    on the de-glared histogram.
//! 4. **Polarity resolution** — the smaller of the two classes is taken as the
//!    pupil blob ([`Polarity::Auto`]), which handles both dark pupils in bright
//!    irides and bright-blob calibration targets. It can be pinned with
//!    [`Polarity::Bright`] / [`Polarity::Dark`].
//! 5. **Centre-of-mass** — a soft-membership weighted first-moment pass gives a
//!    sub-pixel centroid; the weighted area gives an equivalent-disk radius
//!    `r = sqrt(area / pi)`.
//! 6. **Windowed refinement** — the moments are recomputed a few times inside a
//!    circular window around the current estimate, which rejects scattered
//!    background clutter without needing a labelled connected-component buffer.
//!    Inside that window glare pixels are re-attached to a dark pupil, because
//!    a specular highlight lies *on* the pupil/cornea.
//!
//! If de-glaring destroys the contrast of the frame (i.e. the "glare" was in
//! fact the target itself, such as a small saturated calibration disk) the
//! analysis is automatically retried with glare isolation disabled.
//!
//! [`GazeEstimator`] converts the resulting [`PupilMetrics`] into a gaze
//! direction using a single-sphere eye model.

use core_types::raw::{BiometricPacket, PupilMetrics};
use math::scalar::{abs, atan2, cos, sin, sqrt, PI};

/// Which intensity class contains the pupil / tracked blob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Polarity {
    /// Pick the smaller of the two Otsu classes (default).
    Auto,
    /// The blob is brighter than the background (e.g. a retro-reflective or
    /// bright-pupil illumination scheme, or a calibration target).
    Bright,
    /// The blob is darker than the background (classic dark-pupil NIR imaging).
    Dark,
}

/// Tunable parameters of [`PupilTracker`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PupilTrackerConfig {
    /// Which class holds the pupil. See [`Polarity`].
    pub polarity: Polarity,
    /// Pixels below this intensity are never considered IR glare.
    pub min_glare_level: u8,
    /// Maximum fraction of the frame that specular glare may occupy (0..1).
    pub max_glare_fraction: f32,
    /// Minimum weighted area (in pixels) for a detection to be reported valid.
    pub min_area_px: f32,
    /// Minimum mean-intensity separation of the two classes for a valid frame.
    pub min_contrast: f32,
    /// Number of windowed refinement iterations (0 disables refinement).
    pub refine_iterations: u8,
    /// Refinement window radius as a multiple of the current pupil radius.
    pub refine_window_scale: f32,
    /// Timestamp increment applied after every tracked frame, microseconds.
    pub frame_period_us: u64,
}

impl Default for PupilTrackerConfig {
    fn default() -> Self {
        Self {
            polarity: Polarity::Auto,
            min_glare_level: 200,
            max_glare_fraction: 0.02,
            min_area_px: 6.0,
            min_contrast: 12.0,
            refine_iterations: 3,
            refine_window_scale: 2.0,
            frame_period_us: 33_333,
        }
    }
}

/// Full result of a tracking pass, including diagnostics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PupilObservation {
    /// Centroid / radius / timestamp in the shared core representation.
    pub metrics: PupilMetrics,
    /// `true` when a plausible pupil blob was found.
    pub valid: bool,
    /// Heuristic quality in `0..=1` (circularity times normalised contrast).
    pub confidence: f32,
    /// Polarity actually used (never [`Polarity::Auto`] for a valid result).
    pub polarity: Polarity,
    /// Adaptive (Otsu) threshold used for this frame.
    pub threshold: u8,
    /// Lowest intensity classified as IR glare, if glare was isolated.
    pub glare_level: Option<u8>,
    /// Number of pixels classified as IR glare.
    pub glare_pixels: u32,
    /// Weighted blob area in pixels.
    pub area_px: f32,
}

impl PupilObservation {
    /// An empty, invalid observation carrying only a timestamp.
    fn invalid(timestamp_us: u64) -> Self {
        Self {
            metrics: PupilMetrics {
                centroid_x: 0.0,
                centroid_y: 0.0,
                radius: 0.0,
                timestamp_us,
            },
            valid: false,
            confidence: 0.0,
            polarity: Polarity::Auto,
            threshold: 0,
            glare_level: None,
            glare_pixels: 0,
            area_px: 0.0,
        }
    }
}

/// Allocation-free pupil tracker for 8-bit grayscale NIR frames.
///
/// ```
/// use tpt_biosig_vision::eye::PupilTracker;
///
/// // 32x32 frame with a bright disk of radius 5 centred on (16, 12).
/// let (w, h) = (32u16, 32u16);
/// let mut frame = [10u8; 32 * 32];
/// for y in 0..h as i32 {
///     for x in 0..w as i32 {
///         let (dx, dy) = ((x - 16) as f32, (y - 12) as f32);
///         if dx * dx + dy * dy <= 25.0 {
///             frame[(y as usize) * 32 + x as usize] = 230;
///         }
///     }
/// }
///
/// let mut tracker = PupilTracker::new();
/// let m = tracker.track(&frame, w, h);
/// assert!((m.centroid_x - 16.0).abs() < 1.0);
/// assert!((m.centroid_y - 12.0).abs() < 1.0);
/// ```
#[derive(Clone, Copy, Debug)]
pub struct PupilTracker {
    config: PupilTrackerConfig,
    timestamp_us: u64,
    last: Option<PupilMetrics>,
}

impl Default for PupilTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl PupilTracker {
    /// Create a tracker with the default configuration.
    pub fn new() -> Self {
        Self::with_config(PupilTrackerConfig::default())
    }

    /// Create a tracker with an explicit configuration.
    pub const fn with_config(config: PupilTrackerConfig) -> Self {
        Self {
            config,
            timestamp_us: 0,
            last: None,
        }
    }

    /// Current configuration.
    pub const fn config(&self) -> &PupilTrackerConfig {
        &self.config
    }

    /// Replace the configuration.
    pub fn set_config(&mut self, config: PupilTrackerConfig) {
        self.config = config;
    }

    /// Timestamp (microseconds) that the next tracked frame will carry.
    pub const fn timestamp_us(&self) -> u64 {
        self.timestamp_us
    }

    /// Set the timestamp of the next frame, e.g. from a hardware capture stamp.
    pub fn set_timestamp_us(&mut self, timestamp_us: u64) {
        self.timestamp_us = timestamp_us;
    }

    /// Metrics produced by the most recent *valid* frame, if any.
    pub const fn last(&self) -> Option<PupilMetrics> {
        self.last
    }

    /// Track the pupil in a row-major, tightly packed grayscale frame.
    ///
    /// `frame_pixels` must contain at least `w * h` samples. When no plausible
    /// blob is found (blink, lens cap, uniform frame) the returned metrics are
    /// zeroed apart from the timestamp; use [`PupilTracker::track_detailed`] to
    /// distinguish that case explicitly.
    pub fn track(&mut self, frame_pixels: &[u8], w: u16, h: u16) -> PupilMetrics {
        self.track_detailed(frame_pixels, w, h).metrics
    }

    /// Track the pupil and return the full [`PupilObservation`] diagnostics.
    pub fn track_detailed(&mut self, frame_pixels: &[u8], w: u16, h: u16) -> PupilObservation {
        let timestamp_us = self.timestamp_us;
        self.timestamp_us = self.timestamp_us.wrapping_add(self.config.frame_period_us);

        let mut obs = analyze(frame_pixels, w, h, &self.config, timestamp_us, true);
        if !obs.valid {
            // The "glare" may have been the target itself (small saturated
            // blob); retry without glare isolation.
            obs = analyze(frame_pixels, w, h, &self.config, timestamp_us, false);
        }
        if obs.valid {
            self.last = Some(obs.metrics);
        }
        obs
    }

    /// Track and wrap the result in the transport-level [`BiometricPacket`].
    pub fn track_packet(&mut self, frame_pixels: &[u8], w: u16, h: u16) -> BiometricPacket {
        BiometricPacket::Pupil(self.track(frame_pixels, w, h))
    }
}

/// One complete analysis pass over a frame.
fn analyze(
    frame_pixels: &[u8],
    w: u16,
    h: u16,
    cfg: &PupilTrackerConfig,
    timestamp_us: u64,
    use_glare: bool,
) -> PupilObservation {
    let width = w as usize;
    let height = h as usize;
    let n = width.saturating_mul(height);
    if width == 0 || height == 0 || frame_pixels.len() < n {
        return PupilObservation::invalid(timestamp_us);
    }
    let pixels = &frame_pixels[..n];

    // --- 1. histogram -----------------------------------------------------
    let mut hist = [0u32; 256];
    for &p in pixels {
        hist[p as usize] += 1;
    }

    // --- 2. IR-glare isolation -------------------------------------------
    let glare_level = if use_glare {
        find_glare_level(&hist, n as u32, cfg)
    } else {
        None
    };
    let mut clean = hist;
    let mut glare_pixels = 0u32;
    if let Some(g) = glare_level {
        for level in (g as usize)..256 {
            glare_pixels += clean[level];
            clean[level] = 0;
        }
    }
    let counted = n as u32 - glare_pixels;
    if counted == 0 {
        return PupilObservation::invalid(timestamp_us);
    }

    // --- 3. adaptive threshold -------------------------------------------
    let threshold = otsu(&clean, counted);
    let (n_dark, mean_dark, n_bright, mean_bright) = class_stats(&clean, threshold);
    if n_dark == 0 || n_bright == 0 || mean_bright - mean_dark < cfg.min_contrast {
        return PupilObservation::invalid(timestamp_us);
    }

    // --- 4. polarity ------------------------------------------------------
    let polarity = match cfg.polarity {
        Polarity::Auto => {
            if n_bright <= n_dark {
                Polarity::Bright
            } else {
                Polarity::Dark
            }
        }
        explicit => explicit,
    };
    let bright_fg = polarity == Polarity::Bright;
    let (fg_mean, bg_mean) = if bright_fg {
        (mean_bright, mean_dark)
    } else {
        (mean_dark, mean_bright)
    };

    // Decision level for the soft membership. Otsu's `threshold` can coincide
    // with the foreground intensity itself (a single-spike class), so the
    // midpoint between the two class means is used instead; it is always
    // strictly between them.
    let level = 0.5 * (mean_dark + mean_bright);
    let scale = {
        let s = abs(fg_mean - level) * 0.5;
        if s < 1.0 {
            1.0
        } else {
            s
        }
    };
    // Soft membership: 0 outside the class, ramping to 1 well inside it. This
    // yields sub-pixel accurate moments on anti-aliased edges while behaving
    // exactly like a binary mask for hard-edged blobs.
    let weight = |p: u8| -> f32 {
        let dev = if bright_fg {
            p as f32 - level
        } else {
            level - p as f32
        };
        if dev <= 0.0 {
            0.0
        } else if dev >= scale {
            1.0
        } else {
            dev / scale
        }
    };
    let is_glare = |p: u8| -> bool { glare_level.map_or(false, |g| p >= g) };

    // --- 5. global centre of mass ----------------------------------------
    let mut sum_w = 0.0f32;
    let mut sum_wx = 0.0f32;
    let mut sum_wy = 0.0f32;
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let p = pixels[row + x];
            if is_glare(p) {
                continue;
            }
            let wgt = weight(p);
            if wgt <= 0.0 {
                continue;
            }
            sum_w += wgt;
            sum_wx += wgt * x as f32;
            sum_wy += wgt * y as f32;
        }
    }
    if sum_w < cfg.min_area_px {
        return PupilObservation::invalid(timestamp_us);
    }
    let mut cx = sum_wx / sum_w;
    let mut cy = sum_wy / sum_w;
    let mut area = sum_w;
    let mut radius = sqrt(area / PI);
    let mut sigma_x = 0.0f32;
    let mut sigma_y = 0.0f32;

    // --- 6. windowed refinement ------------------------------------------
    for _ in 0..cfg.refine_iterations {
        let win = cfg.refine_window_scale * radius + 2.0;
        let x0 = lower_bound(cx - win);
        let x1 = upper_bound(cx + win, width);
        let y0 = lower_bound(cy - win);
        let y1 = upper_bound(cy + win, height);
        if x0 > x1 || y0 > y1 {
            break;
        }
        let win2 = win * win;
        let mut sw = 0.0f32;
        let mut swx = 0.0f32;
        let mut swy = 0.0f32;
        let mut swxx = 0.0f32;
        let mut swyy = 0.0f32;
        for y in y0..=y1 {
            let dy = y as f32 - cy;
            let row = y * width;
            for x in x0..=x1 {
                let dx = x as f32 - cx;
                if dx * dx + dy * dy > win2 {
                    continue;
                }
                let p = pixels[row + x];
                let wgt = if is_glare(p) {
                    // A specular highlight sits on the pupil: re-attach it.
                    if bright_fg {
                        0.0
                    } else {
                        1.0
                    }
                } else {
                    weight(p)
                };
                if wgt <= 0.0 {
                    continue;
                }
                sw += wgt;
                swx += wgt * dx;
                swy += wgt * dy;
                swxx += wgt * dx * dx;
                swyy += wgt * dy * dy;
            }
        }
        if sw < cfg.min_area_px {
            break;
        }
        let mx = swx / sw;
        let my = swy / sw;
        cx += mx;
        cy += my;
        area = sw;
        radius = sqrt(area / PI);
        sigma_x = sqrt(nonneg(swxx / sw - mx * mx));
        sigma_y = sqrt(nonneg(swyy / sw - my * my));
    }

    // --- quality ----------------------------------------------------------
    let circularity = {
        let (lo, hi) = if sigma_x <= sigma_y {
            (sigma_x, sigma_y)
        } else {
            (sigma_y, sigma_x)
        };
        if hi <= 1e-6 {
            0.0
        } else {
            lo / hi
        }
    };
    let contrast = clamp01(abs(fg_mean - bg_mean) / 64.0);
    let confidence = clamp01(circularity * contrast);

    PupilObservation {
        metrics: PupilMetrics {
            centroid_x: cx,
            centroid_y: cy,
            radius,
            timestamp_us,
        },
        valid: true,
        confidence,
        polarity,
        threshold,
        glare_level,
        glare_pixels,
        area_px: area,
    }
}

/// Lowest intensity level considered IR glare, if any.
///
/// Walks the histogram from 255 downwards while the accumulated population
/// remains a plausible specular highlight.
fn find_glare_level(hist: &[u32; 256], total: u32, cfg: &PupilTrackerConfig) -> Option<u8> {
    if total == 0 {
        return None;
    }
    let budget = cfg.max_glare_fraction * total as f32;
    if budget < 1.0 {
        return None;
    }
    let mut acc = 0u32;
    let mut level: Option<u8> = None;
    let mut idx = 255i32;
    while idx >= cfg.min_glare_level as i32 {
        let count = hist[idx as usize];
        if (acc + count) as f32 > budget {
            break;
        }
        acc += count;
        if count > 0 {
            level = Some(idx as u8);
        }
        idx -= 1;
    }
    level
}

/// Otsu's between-class-variance threshold over a (possibly de-glared)
/// histogram containing `total` samples. Pixels `> t` are the bright class.
fn otsu(hist: &[u32; 256], total: u32) -> u8 {
    if total == 0 {
        return 0;
    }
    let mut sum_all = 0u64;
    for (i, &c) in hist.iter().enumerate() {
        sum_all += i as u64 * c as u64;
    }
    let mut sum_b = 0u64;
    let mut w_b = 0u32;
    let mut best_t = 0u8;
    let mut best_var = -1.0f32;
    for t in 0..256usize {
        w_b += hist[t];
        sum_b += t as u64 * hist[t] as u64;
        if w_b == 0 {
            continue;
        }
        if w_b >= total {
            break;
        }
        let w_f = total - w_b;
        let m_b = sum_b as f32 / w_b as f32;
        let m_f = (sum_all - sum_b) as f32 / w_f as f32;
        let diff = m_b - m_f;
        let var = w_b as f32 * w_f as f32 * diff * diff;
        if var > best_var {
            best_var = var;
            best_t = t as u8;
        }
    }
    best_t
}

/// `(count<=t, mean<=t, count>t, mean>t)` for a histogram.
fn class_stats(hist: &[u32; 256], t: u8) -> (u32, f32, u32, f32) {
    let mut n_lo = 0u32;
    let mut s_lo = 0u64;
    let mut n_hi = 0u32;
    let mut s_hi = 0u64;
    for (i, &c) in hist.iter().enumerate() {
        if i <= t as usize {
            n_lo += c;
            s_lo += i as u64 * c as u64;
        } else {
            n_hi += c;
            s_hi += i as u64 * c as u64;
        }
    }
    let m_lo = if n_lo == 0 {
        0.0
    } else {
        s_lo as f32 / n_lo as f32
    };
    let m_hi = if n_hi == 0 {
        0.0
    } else {
        s_hi as f32 / n_hi as f32
    };
    (n_lo, m_lo, n_hi, m_hi)
}

#[inline]
fn lower_bound(v: f32) -> usize {
    if v <= 0.0 {
        0
    } else {
        v as usize
    }
}

#[inline]
fn upper_bound(v: f32, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    if v <= 0.0 {
        0
    } else if (v as usize) >= len - 1 {
        len - 1
    } else {
        v as usize + 1
    }
}

#[inline]
fn nonneg(v: f32) -> f32 {
    if v < 0.0 {
        0.0
    } else {
        v
    }
}

#[inline]
fn clamp01(v: f32) -> f32 {
    if v < 0.0 {
        0.0
    } else if v > 1.0 {
        1.0
    } else {
        v
    }
}

/// A gaze direction derived from a pupil observation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GazeVector {
    /// Horizontal gaze angle, radians, positive towards +x in image space.
    pub yaw_rad: f32,
    /// Vertical gaze angle, radians, positive upwards.
    pub pitch_rad: f32,
    /// Horizontal pupil offset normalised by the eye radius, clamped to ±1.
    pub x_norm: f32,
    /// Vertical pupil offset normalised by the eye radius, clamped to ±1.
    pub y_norm: f32,
    /// Timestamp copied from the source [`PupilMetrics`].
    pub timestamp_us: u64,
}

/// Single-sphere gaze model: the pupil rides on a sphere of radius
/// `eye_radius_px` (in image pixels) whose projection centre is the calibrated
/// straight-ahead pupil position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GazeEstimator {
    /// Image x of the pupil when looking straight ahead.
    pub center_x: f32,
    /// Image y of the pupil when looking straight ahead.
    pub center_y: f32,
    /// Effective eyeball radius in pixels (rotation lever arm).
    pub eye_radius_px: f32,
}

impl GazeEstimator {
    /// Create an estimator from a calibrated centre and eyeball radius.
    pub const fn new(center_x: f32, center_y: f32, eye_radius_px: f32) -> Self {
        Self {
            center_x,
            center_y,
            eye_radius_px,
        }
    }

    /// Re-calibrate the straight-ahead reference from a live observation.
    pub fn calibrate_center(&mut self, metrics: &PupilMetrics) {
        self.center_x = metrics.centroid_x;
        self.center_y = metrics.centroid_y;
    }

    /// Estimate gaze angles from pupil metrics.
    ///
    /// Image `y` grows downwards, so an upward gaze yields a positive
    /// `pitch_rad`.
    pub fn estimate(&self, metrics: &PupilMetrics) -> GazeVector {
        let r = if self.eye_radius_px > 1e-3 {
            self.eye_radius_px
        } else {
            1e-3
        };
        let dx = metrics.centroid_x - self.center_x;
        let dy = metrics.centroid_y - self.center_y;
        GazeVector {
            yaw_rad: atan2(dx, r),
            pitch_rad: atan2(-dy, r),
            x_norm: clamp_unit(dx / r),
            y_norm: clamp_unit(-dy / r),
            timestamp_us: metrics.timestamp_us,
        }
    }

    /// Convert gaze angles into a right-handed unit direction vector
    /// `(x, y, z)` with `z` pointing away from the camera.
    pub fn unit_vector(gaze: &GazeVector) -> (f32, f32, f32) {
        let cp = cos(gaze.pitch_rad);
        (
            sin(gaze.yaw_rad) * cp,
            sin(gaze.pitch_rad),
            cos(gaze.yaw_rad) * cp,
        )
    }
}

#[inline]
fn clamp_unit(v: f32) -> f32 {
    if v < -1.0 {
        -1.0
    } else if v > 1.0 {
        1.0
    } else {
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 64;
    const H: usize = 48;

    fn disk(buf: &mut [u8], w: usize, h: usize, cx: f32, cy: f32, r: f32, val: u8) {
        let r2 = r * r;
        for y in 0..h {
            for x in 0..w {
                let dx = x as f32 - cx;
                let dy = y as f32 - cy;
                if dx * dx + dy * dy <= r2 {
                    buf[y * w + x] = val;
                }
            }
        }
    }

    fn rect(buf: &mut [u8], w: usize, x0: usize, y0: usize, sw: usize, sh: usize, val: u8) {
        for y in y0..y0 + sh {
            for x in x0..x0 + sw {
                buf[y * w + x] = val;
            }
        }
    }

    #[test]
    fn bright_disk_centroid_and_radius() {
        let mut frame = [12u8; W * H];
        disk(&mut frame, W, H, 20.0, 14.0, 7.0, 240);

        let mut tracker = PupilTracker::new();
        let obs = tracker.track_detailed(&frame, W as u16, H as u16);

        assert!(obs.valid);
        assert_eq!(obs.polarity, Polarity::Bright);
        assert!(
            abs(obs.metrics.centroid_x - 20.0) < 1.0,
            "cx = {}",
            obs.metrics.centroid_x
        );
        assert!(
            abs(obs.metrics.centroid_y - 14.0) < 1.0,
            "cy = {}",
            obs.metrics.centroid_y
        );
        assert!(
            abs(obs.metrics.radius - 7.0) < 1.0,
            "r = {}",
            obs.metrics.radius
        );
        assert!(obs.confidence > 0.7, "confidence = {}", obs.confidence);
    }

    #[test]
    fn bright_disk_off_center_and_small() {
        let mut frame = [8u8; W * H];
        disk(&mut frame, W, H, 47.0, 33.0, 4.5, 200);

        let mut tracker = PupilTracker::new();
        let m = tracker.track(&frame, W as u16, H as u16);
        assert!(abs(m.centroid_x - 47.0) < 1.0, "cx = {}", m.centroid_x);
        assert!(abs(m.centroid_y - 33.0) < 1.0, "cy = {}", m.centroid_y);
        assert!(abs(m.radius - 4.5) < 1.0, "r = {}", m.radius);
    }

    #[test]
    fn dark_pupil_with_ir_glare() {
        // Bright iris/skin background, dark pupil, saturated specular highlight
        // offset inside the pupil.
        let mut frame = [190u8; W * H];
        disk(&mut frame, W, H, 30.0, 18.0, 6.0, 18);
        rect(&mut frame, W, 31, 15, 3, 3, 255);

        let mut tracker = PupilTracker::new();
        let obs = tracker.track_detailed(&frame, W as u16, H as u16);

        assert!(obs.valid);
        assert_eq!(obs.polarity, Polarity::Dark);
        assert_eq!(obs.glare_level, Some(255));
        assert_eq!(obs.glare_pixels, 9);
        assert!(
            abs(obs.metrics.centroid_x - 30.0) < 1.0,
            "cx = {}",
            obs.metrics.centroid_x
        );
        assert!(
            abs(obs.metrics.centroid_y - 18.0) < 1.0,
            "cy = {}",
            obs.metrics.centroid_y
        );
        assert!(
            abs(obs.metrics.radius - 6.0) < 1.0,
            "r = {}",
            obs.metrics.radius
        );
    }

    #[test]
    fn saturated_small_disk_falls_back_when_deglaring_kills_contrast() {
        // A tiny fully saturated disk looks like glare; the retry path must
        // still find it.
        let mut frame = [10u8; W * H];
        disk(&mut frame, W, H, 25.0, 25.0, 3.0, 255);

        let mut tracker = PupilTracker::new();
        let obs = tracker.track_detailed(&frame, W as u16, H as u16);
        assert!(obs.valid);
        assert_eq!(obs.glare_level, None);
        assert!(abs(obs.metrics.centroid_x - 25.0) < 1.0);
        assert!(abs(obs.metrics.centroid_y - 25.0) < 1.0);
        assert!(
            abs(obs.metrics.radius - 3.0) < 1.0,
            "r = {}",
            obs.metrics.radius
        );
    }

    #[test]
    fn background_clutter_is_rejected_by_windowed_refinement() {
        let mut frame = [15u8; W * H];
        disk(&mut frame, W, H, 18.0, 20.0, 6.0, 230);
        // Sparse bright speckle far from the pupil.
        for (x, y) in [(58usize, 4usize), (60, 44), (5, 45), (62, 24)] {
            frame[y * W + x] = 240;
        }

        let mut tracker = PupilTracker::new();
        let m = tracker.track(&frame, W as u16, H as u16);
        assert!(abs(m.centroid_x - 18.0) < 1.0, "cx = {}", m.centroid_x);
        assert!(abs(m.centroid_y - 20.0) < 1.0, "cy = {}", m.centroid_y);
        assert!(abs(m.radius - 6.0) < 1.0, "r = {}", m.radius);
    }

    #[test]
    fn uniform_frame_is_invalid() {
        let frame = [77u8; W * H];
        let mut tracker = PupilTracker::new();
        let obs = tracker.track_detailed(&frame, W as u16, H as u16);
        assert!(!obs.valid);
        assert_eq!(obs.metrics.radius, 0.0);
        assert_eq!(obs.confidence, 0.0);
    }

    #[test]
    fn short_buffer_is_invalid() {
        let frame = [0u8; 16];
        let mut tracker = PupilTracker::new();
        assert!(!tracker.track_detailed(&frame, W as u16, H as u16).valid);
    }

    #[test]
    fn timestamps_advance_and_packet_wraps_metrics() {
        let mut frame = [12u8; W * H];
        disk(&mut frame, W, H, 20.0, 14.0, 6.0, 240);

        let mut tracker = PupilTracker::new();
        tracker.set_timestamp_us(1_000);
        let a = tracker.track(&frame, W as u16, H as u16);
        let packet = tracker.track_packet(&frame, W as u16, H as u16);
        assert_eq!(a.timestamp_us, 1_000);
        match packet {
            BiometricPacket::Pupil(b) => {
                assert_eq!(b.timestamp_us, 1_000 + 33_333);
                assert!(abs(b.centroid_x - a.centroid_x) < 1e-3);
            }
            _ => panic!("expected a pupil packet"),
        }
        assert!(tracker.last().is_some());
    }

    #[test]
    fn explicit_polarity_overrides_auto() {
        let mut frame = [190u8; W * H];
        disk(&mut frame, W, H, 30.0, 18.0, 6.0, 18);

        let cfg = PupilTrackerConfig {
            polarity: Polarity::Dark,
            ..Default::default()
        };
        let mut tracker = PupilTracker::with_config(cfg);
        let obs = tracker.track_detailed(&frame, W as u16, H as u16);
        assert_eq!(obs.polarity, Polarity::Dark);
        assert!(abs(obs.metrics.centroid_x - 30.0) < 1.0);
    }

    #[test]
    fn gaze_from_pupil_offset() {
        let est = GazeEstimator::new(30.0, 20.0, 60.0);
        let straight = PupilMetrics {
            centroid_x: 30.0,
            centroid_y: 20.0,
            radius: 5.0,
            timestamp_us: 7,
        };
        let g0 = est.estimate(&straight);
        assert!(abs(g0.yaw_rad) < 1e-4);
        assert!(abs(g0.pitch_rad) < 1e-4);
        assert_eq!(g0.timestamp_us, 7);

        let right_and_up = PupilMetrics {
            centroid_x: 38.0,
            centroid_y: 14.0,
            radius: 5.0,
            timestamp_us: 8,
        };
        let g = est.estimate(&right_and_up);
        // atan(8/60) = 0.13255, atan(6/60) = 0.09967
        assert!(abs(g.yaw_rad - 0.13255) < 5e-3, "yaw = {}", g.yaw_rad);
        assert!(abs(g.pitch_rad - 0.09967) < 5e-3, "pitch = {}", g.pitch_rad);
        assert!(g.x_norm > 0.0 && g.y_norm > 0.0);

        let (ux, uy, uz) = GazeEstimator::unit_vector(&g);
        let norm = sqrt(ux * ux + uy * uy + uz * uz);
        assert!(abs(norm - 1.0) < 1e-3, "norm = {}", norm);
        assert!(ux > 0.0 && uy > 0.0 && uz > 0.9);
    }

    #[test]
    fn gaze_tracks_a_moving_pupil_end_to_end() {
        let mut est = GazeEstimator::new(0.0, 0.0, 50.0);
        let mut tracker = PupilTracker::new();

        let mut frame = [12u8; W * H];
        disk(&mut frame, W, H, 32.0, 24.0, 6.0, 235);
        est.calibrate_center(&tracker.track(&frame, W as u16, H as u16));

        let mut shifted = [12u8; W * H];
        disk(&mut shifted, W, H, 42.0, 24.0, 6.0, 235);
        let g = est.estimate(&tracker.track(&shifted, W as u16, H as u16));
        assert!(g.yaw_rad > 0.15, "yaw = {}", g.yaw_rad);
        assert!(abs(g.pitch_rad) < 0.03, "pitch = {}", g.pitch_rad);
    }
}
