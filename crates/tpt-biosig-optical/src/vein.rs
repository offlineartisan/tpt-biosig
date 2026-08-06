//! Near-infrared vein segmentation pipeline (Phase 5).
//!
//! A `no_std` / `no_alloc` pipeline that takes a single-channel NIR frame and
//! produces a thinned vessel skeleton plus a small topology summary. Stages:
//! preprocessing (histogram equalization / CLAHE), adaptive (Sauvola)
//! thresholding, morphological cleanup, Zhang-Suen skeletonization, and a
//! connected-component vessel graph. Multi-wavelength StO2 and a run-length
//! encoder for the vein map are also provided.
//!
//! Frames are stored in a flat `[u8; N]` buffer (`N` is a compile-time capacity)
//! with runtime `w`/`h` dimensions, avoiding const-generic arithmetic in array
//! lengths so the code builds on stable Rust.

use tpt_biosig_core::raw::NirImage;
use tpt_biosig_math::scalar::sqrt;

/// Round a non-negative `f32` to a `u8` (no libm dependency in `no_std`).
#[inline]
fn rint(x: f32) -> u8 {
    let r = x + 0.5;
    if r < 0.0 {
        0
    } else if r > 255.0 {
        255
    } else {
        r as u8
    }
}

/// A fixed-capacity single-channel NIR frame. `w * h` must be `<= N` and also
/// fit in `u16` for round-tripping through [`NirImage`].
#[derive(Clone, Copy, Debug)]
pub struct NirFrame<const N: usize> {
    pub pixels: [u8; N],
    pub w: usize,
    pub h: usize,
}

impl<const N: usize> NirFrame<N> {
    /// Create an empty frame of the given dimensions (`w * h <= N`).
    pub fn new(w: usize, h: usize) -> Self {
        assert!(w * h <= N, "frame dimensions exceed capacity N");
        Self {
            pixels: [0u8; N],
            w,
            h,
        }
    }

    /// Index helper for `(x, y)` with `x < w`, `y < h`.
    #[inline]
    pub fn idx(&self, x: usize, y: usize) -> usize {
        y * self.w + x
    }

    /// Build from a core [`NirImage`]; returns `None` if it does not fit `N`.
    pub fn from_nir_image(img: &NirImage) -> Option<Self> {
        let w = img.width as usize;
        let h = img.height as usize;
        if w * h > N || w * h > img.pixels.len() {
            return None;
        }
        let mut f = Self::new(w, h);
        f.pixels[..w * h].copy_from_slice(&img.pixels[..w * h]);
        Some(f)
    }

    /// Convert to a core [`NirImage`].
    pub fn to_nir_image(&self) -> NirImage {
        let mut px = heapless::Vec::new();
        for &p in self.pixels[..self.w * self.h].iter() {
            let _ = px.push(p);
        }
        NirImage {
            pixels: px,
            width: self.w as u16,
            height: self.h as u16,
        }
    }

    /// Global histogram equalization on the 8-bit range.
    pub fn histogram_equalize(&mut self) {
        let mut hist = [0u32; 256];
        for &p in self.pixels[..self.w * self.h].iter() {
            hist[p as usize] += 1;
        }
        let total = (self.w * self.h) as f32;
        let mut cdf = [0u32; 256];
        let mut acc = 0u32;
        for (i, hcount) in hist.iter().enumerate() {
            acc += hcount;
            cdf[i] = acc;
        }
        let cdf_min = cdf.iter().copied().find(|&v| v > 0).unwrap_or(0) as f32;
        for p in self.pixels[..self.w * self.h].iter_mut() {
            let v = cdf[*p as usize] as f32;
            *p = rint((v - cdf_min) / (total - cdf_min) * 255.0);
        }
    }

    /// Tile-based CLAHE-style contrast enhancement with a clip limit on the
    /// per-tile histogram. `tile` is the tile size in pixels; `clip` bounds the
    /// normalized histogram height (e.g. 2.0–4.0).
    pub fn clahe(&mut self, tile: usize, clip: f32) {
        if tile == 0 {
            return;
        }
        let (w, h) = (self.w, self.h);
        let tx = (w + tile - 1) / tile;
        let ty = (h + tile - 1) / tile;
        let mut out = [0u8; N];
        let clip_n = (clip * (tile * tile) as f32 / 256.0).max(1.0);
        for by in 0..ty {
            for bx in 0..tx {
                let x0 = bx * tile;
                let y0 = by * tile;
                let x1 = ((bx + 1) * tile).min(w);
                let y1 = ((by + 1) * tile).min(h);
                let mut hist = [0u32; 256];
                for y in y0..y1 {
                    for x in x0..x1 {
                        hist[self.pixels[self.idx(x, y)] as usize] += 1;
                    }
                }
                // Clip and redistribute excess uniformly.
                let mut excess = 0u32;
                for hh in hist.iter_mut() {
                    if *hh as f32 > clip_n {
                        excess += *hh - clip_n as u32;
                        *hh = clip_n as u32;
                    }
                }
                let inc = excess / 256;
                let rem = excess % 256;
                for hh in hist.iter_mut() {
                    *hh += inc;
                }
                for i in 0..rem as usize {
                    hist[i] += 1;
                }
                let total = (hist.iter().sum::<u32>()).max(1) as f32;
                let mut lut = [0u8; 256];
                let mut acc = 0u32;
                for (i, hh) in hist.iter().enumerate() {
                    acc += hh;
                    lut[i] = rint(acc as f32 / total * 255.0);
                }
                for y in y0..y1 {
                    for x in x0..x1 {
                        let i = self.idx(x, y);
                        out[i] = lut[self.pixels[i] as usize];
                    }
                }
            }
        }
        self.pixels = out;
    }

    /// Default preprocessing: CLAHE (tile 8, clip 3.0) for strong vessel contrast.
    pub fn preprocess(&mut self) {
        self.clahe(8, 3.0);
    }

    /// Sauvola adaptive threshold. Returns a binary mask (`1` = vessel, dark
    /// regions) where `input < T` and `T = m*(1 + k*(s/R - 1))`. `m`,`s` are the
    /// local mean/std over a `(2*radius+1)^2` window; `k` ~ 0.2–0.5, `R` = 128.
    pub fn segment(&self, k: f32, r: f32, radius: usize) -> [u8; N] {
        let mut out = [0u8; N];
        let (w, h) = (self.w, self.h);
        for y in 0..h {
            for x in 0..w {
                let mut sum = 0u32;
                let mut sum2 = 0u64;
                let mut cnt = 0u32;
                let y0 = y.saturating_sub(radius);
                let y1 = (y + radius).min(h - 1);
                let x0 = x.saturating_sub(radius);
                let x1 = (x + radius).min(w - 1);
                for yy in y0..=y1 {
                    for xx in x0..=x1 {
                        let v = self.pixels[self.idx(xx, yy)] as u32;
                        sum += v;
                        sum2 += (v as u64) * (v as u64);
                        cnt += 1;
                    }
                }
                let mean = sum as f32 / cnt as f32;
                let var = (sum2 as f32 / cnt as f32) - mean * mean;
                let std = sqrt(var.max(0.0));
                let thr = mean * (1.0 + k * (std / r - 1.0));
                let v = self.pixels[self.idx(x, y)];
                out[self.idx(x, y)] = if (v as f32) < thr { 1 } else { 0 };
            }
        }
        out
    }

    /// Morphological erosion of a binary mask with a 3x3 structuring element.
    pub fn erode(src: &[u8; N], w: usize, h: usize, dst: &mut [u8; N]) {
        for y in 0..h {
            for x in 0..w {
                let mut on = true;
                for dy in -1i32..=1 {
                    for dx in -1i32..=1 {
                        let nx = x as i32 + dx;
                        let ny = y as i32 + dy;
                        if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                            continue;
                        }
                        if src[ny as usize * w + nx as usize] == 0 {
                            on = false;
                        }
                    }
                }
                dst[y * w + x] = if on { 1 } else { 0 };
            }
        }
    }

    /// Morphological dilation of a binary mask with a 3x3 structuring element.
    pub fn dilate(src: &[u8; N], w: usize, h: usize, dst: &mut [u8; N]) {
        for y in 0..h {
            for x in 0..w {
                let mut on = false;
                for dy in -1i32..=1 {
                    for dx in -1i32..=1 {
                        let nx = x as i32 + dx;
                        let ny = y as i32 + dy;
                        if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                            continue;
                        }
                        if src[ny as usize * w + nx as usize] == 1 {
                            on = true;
                        }
                    }
                }
                dst[y * w + x] = if on { 1 } else { 0 };
            }
        }
    }

    /// Opening = erosion then dilation.
    pub fn opening(src: &[u8; N], w: usize, h: usize, dst: &mut [u8; N]) {
        let mut tmp = [0u8; N];
        Self::erode(src, w, h, &mut tmp);
        Self::dilate(&tmp, w, h, dst);
    }

    /// Closing = dilation then erosion.
    pub fn closing(src: &[u8; N], w: usize, h: usize, dst: &mut [u8; N]) {
        let mut tmp = [0u8; N];
        Self::dilate(src, w, h, &mut tmp);
        Self::erode(&tmp, w, h, dst);
    }

    /// Zhang-Suen thinning. `mask` (1 = vessel) is thinned in place to a 1px
    /// skeleton; terminates when no more pixels are removed.
    pub fn skeletonize(mask: &mut [u8; N], w: usize, h: usize) {
        let mut changed = true;
        while changed {
            changed = false;
            let mut to_clear = [false; N];
            for y in 1..h - 1 {
                for x in 1..w - 1 {
                    let i = y * w + x;
                    if mask[i] == 0 {
                        continue;
                    }
                    let p2 = mask[i - w];
                    let p3 = mask[i - w + 1];
                    let p4 = mask[i + 1];
                    let p5 = mask[i + w + 1];
                    let p6 = mask[i + w];
                    let p7 = mask[i + w - 1];
                    let p8 = mask[i - 1];
                    let p9 = mask[i - w - 1];
                    let b = (p2 + p3 + p4 + p5 + p6 + p7 + p8 + p9) as u32;
                    if b < 2 || b > 6 {
                        continue;
                    }
                    let a = transitions(p2, p3, p4, p5, p6, p7, p8, p9);
                    if a != 1 {
                        continue;
                    }
                    let cond2 = p2 * p4 * p6 != 0;
                    let cond3 = p4 * p6 * p8 != 0;
                    if cond2 || cond3 {
                        continue;
                    }
                    to_clear[i] = true;
                }
            }
            for i in 0..w * h {
                if to_clear[i] {
                    mask[i] = 0;
                    changed = true;
                }
            }
            let mut to_clear2 = [false; N];
            for y in 1..h - 1 {
                for x in 1..w - 1 {
                    let i = y * w + x;
                    if mask[i] == 0 {
                        continue;
                    }
                    let p2 = mask[i - w];
                    let p3 = mask[i - w + 1];
                    let p4 = mask[i + 1];
                    let p5 = mask[i + w + 1];
                    let p6 = mask[i + w];
                    let p7 = mask[i + w - 1];
                    let p8 = mask[i - 1];
                    let p9 = mask[i - w - 1];
                    let b = (p2 + p3 + p4 + p5 + p6 + p7 + p8 + p9) as u32;
                    if b < 2 || b > 6 {
                        continue;
                    }
                    let a = transitions(p2, p3, p4, p5, p6, p7, p8, p9);
                    if a != 1 {
                        continue;
                    }
                    let cond2 = p2 * p4 * p8 != 0;
                    let cond3 = p2 * p6 * p8 != 0;
                    if cond2 || cond3 {
                        continue;
                    }
                    to_clear2[i] = true;
                }
            }
            for i in 0..w * h {
                if to_clear2[i] {
                    mask[i] = 0;
                    changed = true;
                }
            }
        }
    }
}

#[inline]
fn transitions(p2: u8, p3: u8, p4: u8, p5: u8, p6: u8, p7: u8, p8: u8, p9: u8) -> u8 {
    let mut a = 0u8;
    let mut prev = p2;
    for &p in [p3, p4, p5, p6, p7, p8, p9, p2].iter() {
        if prev == 0 && p == 1 {
            a += 1;
        }
        prev = p;
    }
    a
}

/// Summary of the vessel skeleton: connected components, total length, and the
/// number of endpoints / junctions (8-connectivity neighbor counts).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VesselTopology {
    pub components: usize,
    pub total_vessel_pixels: usize,
    pub endpoints: usize,
    pub junctions: usize,
}

impl VesselTopology {
    /// Label connected components of a thinned skeleton and count topology nodes.
    pub fn from_skeleton<const N: usize>(mask: &[u8; N], w: usize, h: usize) -> Self {
        let mut visited = [0u8; N];
        let mut components = 0usize;
        let mut total = 0usize;
        let mut endpoints = 0usize;
        let mut junctions = 0usize;
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if mask[i] == 0 || visited[i] != 0 {
                    continue;
                }
                components += 1;
                let mut stack = [0usize; N];
                let mut sp = 0usize;
                stack[sp] = i;
                sp += 1;
                visited[i] = 1;
                while sp > 0 {
                    sp -= 1;
                    let cur = stack[sp];
                    total += 1;
                    let cx = cur % w;
                    let cy = cur / w;
                    let mut neigh = 0u8;
                    for dy in -1i32..=1 {
                        for dx in -1i32..=1 {
                            if dx == 0 && dy == 0 {
                                continue;
                            }
                            let nx = cx as i32 + dx;
                            let ny = cy as i32 + dy;
                            if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                                continue;
                            }
                            let ni = ny as usize * w + nx as usize;
                            if mask[ni] == 1 {
                                neigh += 1;
                                if visited[ni] == 0 {
                                    visited[ni] = 1;
                                    stack[sp] = ni;
                                    sp += 1;
                                }
                            }
                        }
                    }
                    if neigh <= 1 {
                        endpoints += 1;
                    } else if neigh >= 3 {
                        junctions += 1;
                    }
                }
            }
        }
        Self {
            components,
            total_vessel_pixels: total,
            endpoints,
            junctions,
        }
    }
}

/// Multi-wavelength StO2 from two wavelength absorbances via Beer-Lambert.
///
/// `a1`,`a2` are the (background-subtracted) absorbances at `lambda1`/`lambda2`
/// (nm). Returns tissue oxygen saturation in `[0,1]`. `eps_o2hb`/`eps_hhb` are
/// the molar extinction coefficients of oxy-/deoxy-haemoglobin at each
/// wavelength; defaults approximate the 850nm / 940nm LED pair.
pub fn sto2(
    a1: f32,
    a2: f32,
    eps_o2hb: [f32; 2],
    eps_hhb: [f32; 2],
) -> f32 {
    let (e11, e12) = (eps_o2hb[0], eps_hhb[0]);
    let (e21, e22) = (eps_o2hb[1], eps_hhb[1]);
    let det = e11 * e22 - e12 * e21;
    if det.abs() < 1e-6 {
        return 0.0;
    }
    let c_o2 = (a1 * e22 - a2 * e12) / det;
    let c_hh = (e11 * a2 - e21 * a1) / det;
    let denom = c_o2 + c_hh;
    if denom.abs() < 1e-6 {
        return 0.0;
    }
    (c_o2 / denom).clamp(0.0, 1.0)
}

/// Run-length encode a binary vein mask into `[value, count]` pairs (value 0/1).
/// Returns the number of bytes written (always even); stops early if `out` is
/// too small.
pub fn rle_vein_map(mask: &[u8], out: &mut [u8]) -> usize {
    if mask.is_empty() {
        return 0;
    }
    let mut w = 0usize;
    let mut i = 0usize;
    while i < mask.len() {
        let v = mask[i];
        let mut run = 0usize;
        while i + run < mask.len() && mask[i + run] == v {
            run += 1;
        }
        let mut remaining = run;
        while remaining > 0 {
            let chunk = remaining.min(255);
            if w + 2 > out.len() {
                return w;
            }
            out[w] = v;
            out[w + 1] = chunk as u8;
            w += 2;
            remaining -= chunk;
        }
        i += run;
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_vein_skeletonizes() {
        let mut f = NirFrame::<1024>::new(32, 32);
        for i in 0..32 * 32 {
            f.pixels[i] = 200;
        }
        for y in 4..28 {
            for x in 15..18 {
                f.pixels[f.idx(x, y)] = 40; // main vein (3px wide)
            }
        }
        for x in 15..26 {
            for y in 15..18 {
                f.pixels[f.idx(x, y)] = 40; // branch (3px wide)
            }
        }
        f.preprocess();
        let (w, h) = (f.w, f.h);
        let mut mask = f.segment(0.3, 128.0, 4);
        let mut cleaned = [0u8; 1024];
        NirFrame::<1024>::opening(&mask, w, h, &mut cleaned);
        NirFrame::<1024>::closing(&cleaned, w, h, &mut mask);
        NirFrame::<1024>::skeletonize(&mut mask, w, h);

        let topo = VesselTopology::from_skeleton::<1024>(&mask, w, h);
        assert!(topo.total_vessel_pixels > 10, "skeleton too small");
        assert!(topo.components >= 1);
        assert!(topo.endpoints >= 2, "expected branch endpoints");
        assert!(topo.junctions >= 1, "expected a junction at the branch");
    }

    #[test]
    fn hist_eq_spreads_contrast() {
        let mut f = NirFrame::<64>::new(8, 8);
        for (i, p) in f.pixels.iter_mut().enumerate() {
            *p = (i % 4) as u8 * 10;
        }
        f.histogram_equalize();
        let mut min = 255u8;
        let mut max = 0u8;
        for &p in f.pixels[..f.w * f.h].iter() {
            min = min.min(p);
            max = max.max(p);
        }
        assert!(max - min >= 200, "contrast not expanded");
    }

    #[test]
    fn sto2_bounds() {
        let o2 = sto2(0.5, 0.3, [0.8, 0.4], [0.2, 0.9]);
        assert!((0.0..=1.0).contains(&o2));
        let zero = sto2(0.0, 0.0, [0.8, 0.4], [0.2, 0.9]);
        assert_eq!(zero, 0.0);
    }

    #[test]
    fn vein_rle_roundtrip() {
        let mut f = NirFrame::<256>::new(16, 16);
        for i in 0..16 * 16 {
            f.pixels[i] = if i % 7 == 0 { 255 } else { 0 };
        }
        f.preprocess();
        let (w, h) = (f.w, f.h);
        let mask = f.segment(0.3, 128.0, 3);
        let mut enc = [0u8; 1024];
        let n = rle_vein_map(&mask, &mut enc);
        let mut dec = [0u8; 256];
        let mut dw = 0usize;
        let mut i = 0usize;
        while i + 1 < n {
            for _ in 0..enc[i + 1] as usize {
                dec[dw] = enc[i];
                dw += 1;
            }
            i += 2;
        }
        assert_eq!(&dec[..dw], &mask[..]);
    }
}
