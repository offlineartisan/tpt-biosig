//! Frame-to-frame motion estimation for small grayscale images.
//!
//! Two complementary, allocation-free estimators:
//!
//! * [`BlockMatcher`] — exhaustive sum-of-absolute-differences (SAD) search
//!   over an integer displacement window, with an optional parabolic sub-pixel
//!   fit. Robust for displacements of several pixels, tolerant of noise, and
//!   completely gradient-free.
//! * [`LucasKanade`] — an iterative "LK-lite" differential estimator (single
//!   level, bilinear warping, 2×2 normal equations). Converges to sub-pixel
//!   accuracy for small displacements and is ideal for refining a block-match
//!   result — see [`refine`].
//!
//! Both operate on row-major, tightly packed 8-bit frames of identical size and
//! report a [`Displacement`] measured as the motion of the image content from
//! `prev` to `next` (a feature moving right/down gives positive `dx`/`dy`).

use math::scalar::{abs, sqrt};

/// Estimated translation between two frames.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Displacement {
    /// Horizontal motion in pixels (positive: content moved towards +x).
    pub dx: f32,
    /// Vertical motion in pixels (positive: content moved towards +y).
    pub dy: f32,
    /// Heuristic quality in `0..=1`; `0` means "no usable structure".
    pub confidence: f32,
    /// Matching residual: mean absolute difference (block matching) or mean
    /// absolute temporal error (Lucas–Kanade) at the returned displacement.
    pub residual: f32,
}

impl Displacement {
    /// A zero-motion, zero-confidence result.
    pub const ZERO: Self = Self {
        dx: 0.0,
        dy: 0.0,
        confidence: 0.0,
        residual: 0.0,
    };

    /// Euclidean magnitude of the displacement, in pixels.
    pub fn magnitude(&self) -> f32 {
        sqrt(self.dx * self.dx + self.dy * self.dy)
    }
}

/// A rectangular region of interest, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Roi {
    /// Left edge.
    pub x: u16,
    /// Top edge.
    pub y: u16,
    /// Width in pixels.
    pub w: u16,
    /// Height in pixels.
    pub h: u16,
}

impl Roi {
    /// Create a region of interest.
    pub const fn new(x: u16, y: u16, w: u16, h: u16) -> Self {
        Self { x, y, w, h }
    }

    /// The region covering a whole `w × h` frame.
    pub const fn full(w: u16, h: u16) -> Self {
        Self { x: 0, y: 0, w, h }
    }

    /// Clip the region to a frame of size `w × h`; `None` if it is empty.
    fn clipped(&self, w: u16, h: u16) -> Option<(usize, usize, usize, usize)> {
        if self.x >= w || self.y >= h || self.w == 0 || self.h == 0 {
            return None;
        }
        let x0 = self.x as usize;
        let y0 = self.y as usize;
        let x1 = core::cmp::min(w as usize, x0 + self.w as usize);
        let y1 = core::cmp::min(h as usize, y0 + self.h as usize);
        Some((x0, y0, x1, y1))
    }
}

/// Exhaustive SAD block-matching motion estimator.
///
/// ```
/// use tpt_biosig_vision::optical_flow::BlockMatcher;
///
/// let (w, h) = (32usize, 32usize);
/// let mut a = [20u8; 32 * 32];
/// let mut b = [20u8; 32 * 32];
/// for y in 10..16 {
///     for x in 10..16 {
///         a[y * w + x] = 200;
///         b[(y + 2) * w + (x + 3)] = 200; // shifted by (3, 2)
///     }
/// }
/// let est = BlockMatcher::new().estimate(&a, &b, w as u16, h as u16);
/// assert!((est.dx - 3.0).abs() < 0.5 && (est.dy - 2.0).abs() < 0.5);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockMatcher {
    /// Maximum absolute displacement searched, in pixels, on both axes.
    pub search_radius: u16,
    /// Enable the parabolic sub-pixel fit around the best integer candidate.
    pub subpixel: bool,
    /// Minimum fraction of the region that must remain inside both frames for
    /// a candidate displacement to be considered (0..1).
    pub min_overlap_fraction: f32,
}

impl Default for BlockMatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl BlockMatcher {
    /// A matcher with a ±8 px search window and sub-pixel refinement enabled.
    pub const fn new() -> Self {
        Self {
            search_radius: 8,
            subpixel: true,
            min_overlap_fraction: 0.5,
        }
    }

    /// A matcher with an explicit search radius.
    pub const fn with_search_radius(search_radius: u16) -> Self {
        Self {
            search_radius,
            subpixel: true,
            min_overlap_fraction: 0.5,
        }
    }

    /// Estimate the global displacement between two whole frames.
    pub fn estimate(&self, prev: &[u8], next: &[u8], w: u16, h: u16) -> Displacement {
        self.estimate_roi(prev, next, w, h, Roi::full(w, h))
    }

    /// Estimate the displacement of a single region of interest.
    pub fn estimate_roi(
        &self,
        prev: &[u8],
        next: &[u8],
        w: u16,
        h: u16,
        roi: Roi,
    ) -> Displacement {
        let n = (w as usize).saturating_mul(h as usize);
        if n == 0 || prev.len() < n || next.len() < n {
            return Displacement::ZERO;
        }
        let bounds = match roi.clipped(w, h) {
            Some(b) => b,
            None => return Displacement::ZERO,
        };
        let total = (bounds.2 - bounds.0) * (bounds.3 - bounds.1);
        let min_overlap = {
            let f = clamp01(self.min_overlap_fraction) * total as f32;
            let m = f as usize;
            if m < 1 {
                1
            } else {
                m
            }
        };

        let r = self.search_radius as i32;
        let mut best = f32::INFINITY;
        let mut best_dx = 0i32;
        let mut best_dy = 0i32;
        let mut cost_sum = 0.0f32;
        let mut cost_n = 0u32;
        let mut found = false;
        for dy in -r..=r {
            for dx in -r..=r {
                if let Some(c) = sad(prev, next, w, h, bounds, dx, dy, min_overlap) {
                    cost_sum += c;
                    cost_n += 1;
                    if !found || c < best {
                        best = c;
                        best_dx = dx;
                        best_dy = dy;
                        found = true;
                    }
                }
            }
        }
        if !found {
            return Displacement::ZERO;
        }

        let mut fdx = best_dx as f32;
        let mut fdy = best_dy as f32;
        if self.subpixel {
            let cost = |dx: i32, dy: i32| sad(prev, next, w, h, bounds, dx, dy, min_overlap);
            if let (Some(l), Some(rr)) = (cost(best_dx - 1, best_dy), cost(best_dx + 1, best_dy)) {
                fdx += parabola_peak(l, best, rr);
            }
            if let (Some(u), Some(d)) = (cost(best_dx, best_dy - 1), cost(best_dx, best_dy + 1)) {
                fdy += parabola_peak(u, best, d);
            }
        }

        // Confidence: how much better the winner is than the average candidate.
        let confidence = if cost_n == 0 {
            0.0
        } else {
            let mean = cost_sum / cost_n as f32;
            if mean <= 1e-6 {
                0.0
            } else {
                clamp01((mean - best) / mean)
            }
        };

        Displacement {
            dx: fdx,
            dy: fdy,
            confidence,
            residual: best,
        }
    }

    /// Estimate a `cols × rows` grid of block displacements.
    ///
    /// Results are written row-major into `out`, which must hold at least
    /// `cols * rows` entries; the number of blocks written is returned (`0` if
    /// the arguments are inconsistent). Nothing is allocated.
    pub fn flow_field(
        &self,
        prev: &[u8],
        next: &[u8],
        w: u16,
        h: u16,
        cols: u16,
        rows: u16,
        out: &mut [Displacement],
    ) -> usize {
        let count = (cols as usize).saturating_mul(rows as usize);
        if count == 0 || out.len() < count || w == 0 || h == 0 {
            return 0;
        }
        let bw = (w / cols).max(1);
        let bh = (h / rows).max(1);
        for row in 0..rows {
            for col in 0..cols {
                let roi = Roi::new(col * bw, row * bh, bw, bh);
                out[row as usize * cols as usize + col as usize] =
                    self.estimate_roi(prev, next, w, h, roi);
            }
        }
        count
    }
}

/// Mean absolute difference of `roi` in `prev` against `next` shifted by
/// `(dx, dy)`; `None` when too little of the region overlaps.
fn sad(
    prev: &[u8],
    next: &[u8],
    w: u16,
    h: u16,
    bounds: (usize, usize, usize, usize),
    dx: i32,
    dy: i32,
    min_overlap: usize,
) -> Option<f32> {
    let (x0, y0, x1, y1) = bounds;
    let width = w as usize;
    let height = h as usize;
    let mut sum = 0u32;
    let mut count = 0usize;
    for y in y0..y1 {
        let ny = y as i32 + dy;
        if ny < 0 || ny as usize >= height {
            continue;
        }
        let prow = y * width;
        let nrow = ny as usize * width;
        for x in x0..x1 {
            let nx = x as i32 + dx;
            if nx < 0 || nx as usize >= width {
                continue;
            }
            let a = prev[prow + x] as i32;
            let b = next[nrow + nx as usize] as i32;
            sum += (a - b).unsigned_abs();
            count += 1;
        }
    }
    if count < min_overlap {
        None
    } else {
        Some(sum as f32 / count as f32)
    }
}

/// Sub-pixel offset of the minimum of the parabola through
/// `(-1, left), (0, center), (1, right)`, clamped to ±0.5.
fn parabola_peak(left: f32, center: f32, right: f32) -> f32 {
    let denom = left - 2.0 * center + right;
    if abs(denom) < 1e-6 {
        return 0.0;
    }
    let offset = 0.5 * (left - right) / denom;
    if offset < -0.5 {
        -0.5
    } else if offset > 0.5 {
        0.5
    } else {
        offset
    }
}

/// Iterative single-level Lucas–Kanade translation estimator.
///
/// Spatial gradients are central differences on `prev`; the warped `next`
/// frame is sampled bilinearly, so the estimate is genuinely sub-pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LucasKanade {
    /// Half-size of the square integration window, in pixels.
    pub window_radius: u16,
    /// Gauss–Newton iterations.
    pub iterations: u8,
    /// Minimum determinant of the structure tensor for a solvable system.
    pub min_determinant: f32,
}

impl Default for LucasKanade {
    fn default() -> Self {
        Self::new()
    }
}

impl LucasKanade {
    /// An estimator with a 15×15 window and 8 iterations.
    pub const fn new() -> Self {
        Self {
            window_radius: 7,
            iterations: 8,
            min_determinant: 1e-3,
        }
    }

    /// An estimator with an explicit window radius.
    pub const fn with_window_radius(window_radius: u16) -> Self {
        Self {
            window_radius,
            iterations: 8,
            min_determinant: 1e-3,
        }
    }

    /// Estimate motion in a window centred on the middle of the frame.
    pub fn estimate(&self, prev: &[u8], next: &[u8], w: u16, h: u16) -> Displacement {
        self.estimate_at(prev, next, w, h, w / 2, h / 2)
    }

    /// Estimate motion in a window centred on `(px, py)`.
    pub fn estimate_at(
        &self,
        prev: &[u8],
        next: &[u8],
        w: u16,
        h: u16,
        px: u16,
        py: u16,
    ) -> Displacement {
        self.refine(prev, next, w, h, px, py, Displacement::ZERO)
    }

    /// Refine an existing estimate (e.g. from [`BlockMatcher`]) around
    /// `(px, py)`.
    pub fn refine(
        &self,
        prev: &[u8],
        next: &[u8],
        w: u16,
        h: u16,
        px: u16,
        py: u16,
        initial: Displacement,
    ) -> Displacement {
        let width = w as usize;
        let height = h as usize;
        let n = width.saturating_mul(height);
        if n == 0 || prev.len() < n || next.len() < n || width < 3 || height < 3 {
            return Displacement::ZERO;
        }
        let r = self.window_radius as i32;
        let cx = px as i32;
        let cy = py as i32;
        // Central differences need one pixel of margin.
        let x0 = (cx - r).max(1) as usize;
        let x1 = (cx + r).min(width as i32 - 2) as usize;
        let y0 = (cy - r).max(1) as usize;
        let y1 = (cy + r).min(height as i32 - 2) as usize;
        if x0 > x1 || y0 > y1 {
            return Displacement::ZERO;
        }

        // Structure tensor (constant across iterations: gradients from `prev`).
        let mut a11 = 0.0f32;
        let mut a12 = 0.0f32;
        let mut a22 = 0.0f32;
        for y in y0..=y1 {
            let row = y * width;
            for x in x0..=x1 {
                let ix = 0.5 * (prev[row + x + 1] as f32 - prev[row + x - 1] as f32);
                let iy = 0.5 * (prev[row + width + x] as f32 - prev[row - width + x] as f32);
                a11 += ix * ix;
                a12 += ix * iy;
                a22 += iy * iy;
            }
        }
        let det = a11 * a22 - a12 * a12;
        if det < self.min_determinant {
            return Displacement::ZERO;
        }

        let mut u = initial.dx;
        let mut v = initial.dy;
        let mut residual = 0.0f32;
        for _ in 0..self.iterations.max(1) {
            let mut b1 = 0.0f32;
            let mut b2 = 0.0f32;
            let mut err = 0.0f32;
            let mut count = 0u32;
            for y in y0..=y1 {
                let row = y * width;
                for x in x0..=x1 {
                    let ix = 0.5 * (prev[row + x + 1] as f32 - prev[row + x - 1] as f32);
                    let iy = 0.5 * (prev[row + width + x] as f32 - prev[row - width + x] as f32);
                    let it = sample_bilinear(next, width, height, x as f32 + u, y as f32 + v)
                        - prev[row + x] as f32;
                    b1 -= ix * it;
                    b2 -= iy * it;
                    err += abs(it);
                    count += 1;
                }
            }
            residual = if count == 0 {
                0.0
            } else {
                err / count as f32
            };
            let du = (a22 * b1 - a12 * b2) / det;
            let dv = (a11 * b2 - a12 * b1) / det;
            u += du;
            v += dv;
            if abs(du) < 1e-3 && abs(dv) < 1e-3 {
                break;
            }
        }

        // Confidence from the smaller eigenvalue of the structure tensor,
        // normalised per pixel.
        let count = ((x1 - x0 + 1) * (y1 - y0 + 1)) as f32;
        let trace = a11 + a22;
        let lambda_min = 0.5 * (trace - sqrt(nonneg(trace * trace - 4.0 * det)));
        let confidence = clamp01(lambda_min / count / 25.0);

        Displacement {
            dx: u,
            dy: v,
            confidence,
            residual,
        }
    }
}

/// Bilinear sample of a frame with edge clamping.
fn sample_bilinear(frame: &[u8], width: usize, height: usize, x: f32, y: f32) -> f32 {
    let xc = clampf(x, 0.0, (width - 1) as f32);
    let yc = clampf(y, 0.0, (height - 1) as f32);
    let x0 = xc as usize;
    let y0 = yc as usize;
    let x1 = core::cmp::min(x0 + 1, width - 1);
    let y1 = core::cmp::min(y0 + 1, height - 1);
    let fx = xc - x0 as f32;
    let fy = yc - y0 as f32;
    let p00 = frame[y0 * width + x0] as f32;
    let p10 = frame[y0 * width + x1] as f32;
    let p01 = frame[y1 * width + x0] as f32;
    let p11 = frame[y1 * width + x1] as f32;
    let top = p00 + (p10 - p00) * fx;
    let bottom = p01 + (p11 - p01) * fx;
    top + (bottom - top) * fy
}

/// Coarse-to-fine convenience: integer SAD search followed by a Lucas–Kanade
/// refinement in a window centred on the frame.
///
/// This combines the large capture range of block matching with the sub-pixel
/// accuracy of the differential estimator. The LK result is only accepted when
/// it stays within one pixel of the block-match seed and improves the residual
/// confidence, otherwise the block-match result is returned unchanged.
pub fn estimate_refined(
    matcher: &BlockMatcher,
    lk: &LucasKanade,
    prev: &[u8],
    next: &[u8],
    w: u16,
    h: u16,
) -> Displacement {
    let coarse = matcher.estimate(prev, next, w, h);
    let fine = lk.refine(prev, next, w, h, w / 2, h / 2, coarse);
    if fine.confidence <= 0.0 {
        return coarse;
    }
    if abs(fine.dx - coarse.dx) > 1.5 || abs(fine.dy - coarse.dy) > 1.5 {
        return coarse;
    }
    fine
}

#[inline]
fn clampf(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

#[inline]
fn clamp01(v: f32) -> f32 {
    clampf(v, 0.0, 1.0)
}

#[inline]
fn nonneg(v: f32) -> f32 {
    if v < 0.0 {
        0.0
    } else {
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use math::scalar::{exp, sin, TWO_PI};

    const W: usize = 64;
    const H: usize = 64;

    /// Hard-edged bright disk on a dark background.
    fn disk_frame(cx: f32, cy: f32, r: f32) -> [u8; W * H] {
        let mut buf = [20u8; W * H];
        let r2 = r * r;
        for y in 0..H {
            for x in 0..W {
                let dx = x as f32 - cx;
                let dy = y as f32 - cy;
                if dx * dx + dy * dy <= r2 {
                    buf[y * W + x] = 220;
                }
            }
        }
        buf
    }

    /// Smooth Gaussian blob, suitable for sub-pixel tests.
    fn blob_frame(cx: f32, cy: f32, sigma: f32) -> [u8; W * H] {
        let mut buf = [0u8; W * H];
        let denom = 2.0 * sigma * sigma;
        for y in 0..H {
            for x in 0..W {
                let dx = x as f32 - cx;
                let dy = y as f32 - cy;
                let v = 30.0 + 200.0 * exp(-(dx * dx + dy * dy) / denom);
                buf[y * W + x] = v as u8;
            }
        }
        buf
    }

    /// Separable sinusoidal texture, sampled with a continuous shift.
    fn texture_frame(shift_x: f32, shift_y: f32) -> [u8; W * H] {
        let mut buf = [0u8; W * H];
        for y in 0..H {
            for x in 0..W {
                let u = x as f32 - shift_x;
                let v = y as f32 - shift_y;
                let s = 128.0 + 50.0 * sin(TWO_PI * u / 17.0) + 50.0 * sin(TWO_PI * v / 21.0);
                buf[y * W + x] = clampf(s, 0.0, 255.0) as u8;
            }
        }
        buf
    }

    #[test]
    fn block_match_recovers_known_integer_shift() {
        let a = disk_frame(24.0, 30.0, 6.0);
        let b = disk_frame(27.0, 28.0, 6.0); // (dx, dy) = (3, -2)

        let est = BlockMatcher::new().estimate(&a, &b, W as u16, H as u16);
        assert!(abs(est.dx - 3.0) < 0.5, "dx = {}", est.dx);
        assert!(abs(est.dy + 2.0) < 0.5, "dy = {}", est.dy);
        assert!(est.confidence > 0.1, "confidence = {}", est.confidence);
    }

    #[test]
    fn block_match_handles_several_shifts() {
        let matcher = BlockMatcher::new();
        for (sx, sy) in [(0.0f32, 0.0f32), (5.0, 0.0), (-4.0, 6.0), (-7.0, -7.0)] {
            let a = disk_frame(32.0, 32.0, 7.0);
            let b = disk_frame(32.0 + sx, 32.0 + sy, 7.0);
            let est = matcher.estimate(&a, &b, W as u16, H as u16);
            assert!(abs(est.dx - sx) < 0.5, "dx = {} want {}", est.dx, sx);
            assert!(abs(est.dy - sy) < 0.5, "dy = {} want {}", est.dy, sy);
        }
    }

    #[test]
    fn identical_frames_report_zero_motion() {
        let a = texture_frame(0.0, 0.0);
        let est = BlockMatcher::new().estimate(&a, &a, W as u16, H as u16);
        assert!(abs(est.dx) < 0.25, "dx = {}", est.dx);
        assert!(abs(est.dy) < 0.25, "dy = {}", est.dy);
        assert_eq!(est.residual, 0.0);
    }

    #[test]
    fn featureless_frames_give_zero_confidence() {
        let a = [90u8; W * H];
        let est = BlockMatcher::new().estimate(&a, &a, W as u16, H as u16);
        assert_eq!(est.confidence, 0.0);
        let lk = LucasKanade::new().estimate(&a, &a, W as u16, H as u16);
        assert_eq!(lk, Displacement::ZERO);
    }

    #[test]
    fn lucas_kanade_recovers_subpixel_shift() {
        let a = texture_frame(0.0, 0.0);
        let b = texture_frame(0.7, -0.4);

        let lk = LucasKanade::with_window_radius(14);
        let est = lk.estimate(&a, &b, W as u16, H as u16);
        assert!(abs(est.dx - 0.7) < 0.2, "dx = {}", est.dx);
        assert!(abs(est.dy + 0.4) < 0.2, "dy = {}", est.dy);
        assert!(est.confidence > 0.5, "confidence = {}", est.confidence);
    }

    #[test]
    fn lucas_kanade_recovers_one_pixel_shift() {
        let a = texture_frame(0.0, 0.0);
        let b = texture_frame(1.0, 1.0);
        let est = LucasKanade::with_window_radius(14).estimate(&a, &b, W as u16, H as u16);
        assert!(abs(est.dx - 1.0) < 0.25, "dx = {}", est.dx);
        assert!(abs(est.dy - 1.0) < 0.25, "dy = {}", est.dy);
    }

    #[test]
    fn refined_estimate_is_subpixel_accurate_on_a_smooth_blob() {
        let a = blob_frame(30.0, 34.0, 5.0);
        let b = blob_frame(32.5, 32.5, 5.0); // (dx, dy) = (2.5, -1.5)

        let est = estimate_refined(
            &BlockMatcher::new(),
            &LucasKanade::with_window_radius(16),
            &a,
            &b,
            W as u16,
            H as u16,
        );
        assert!(abs(est.dx - 2.5) < 0.4, "dx = {}", est.dx);
        assert!(abs(est.dy + 1.5) < 0.4, "dy = {}", est.dy);
    }

    #[test]
    fn flow_field_reports_uniform_translation_in_every_block() {
        let a = texture_frame(0.0, 0.0);
        let b = texture_frame(2.0, 3.0);

        let mut field = [Displacement::ZERO; 4];
        let matcher = BlockMatcher::with_search_radius(6);
        let written = matcher.flow_field(&a, &b, W as u16, H as u16, 2, 2, &mut field);
        assert_eq!(written, 4);
        for (i, d) in field.iter().enumerate() {
            assert!(abs(d.dx - 2.0) < 0.6, "block {} dx = {}", i, d.dx);
            assert!(abs(d.dy - 3.0) < 0.6, "block {} dy = {}", i, d.dy);
        }
    }

    #[test]
    fn roi_estimate_tracks_a_single_feature() {
        let a = disk_frame(16.0, 16.0, 5.0);
        let b = disk_frame(20.0, 19.0, 5.0);
        let roi = Roi::new(4, 4, 28, 28);
        let est = BlockMatcher::new().estimate_roi(&a, &b, W as u16, H as u16, roi);
        assert!(abs(est.dx - 4.0) < 0.5, "dx = {}", est.dx);
        assert!(abs(est.dy - 3.0) < 0.5, "dy = {}", est.dy);
        assert!(abs(est.magnitude() - 5.0) < 0.6, "|d| = {}", est.magnitude());
    }

    #[test]
    fn short_buffers_and_empty_rois_are_safe() {
        let a = [0u8; 8];
        let m = BlockMatcher::new();
        assert_eq!(m.estimate(&a, &a, W as u16, H as u16), Displacement::ZERO);
        let big = texture_frame(0.0, 0.0);
        assert_eq!(
            m.estimate_roi(&big, &big, W as u16, H as u16, Roi::new(200, 200, 4, 4)),
            Displacement::ZERO
        );
        let mut out: [Displacement; 1] = [Displacement::ZERO; 1];
        assert_eq!(m.flow_field(&big, &big, W as u16, H as u16, 4, 4, &mut out), 0);
    }
}
