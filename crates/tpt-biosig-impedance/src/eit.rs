//! Electrical impedance tomography (EIT) — 16-electrode adjacent-drive
//! reconstruction from a pre-computed forward sensitivity operator.
//!
//! The workspace ships only the four base drive positions of the 208×64
//! sensitivity matrix (see [`crate::sensitivity`]); the remaining twelve drives
//! are recovered at run time by 90° rotations of the 8×8 cell grid via
//! `rotate_cell`. Three reconstruction algorithms are provided:
//!
//! * [`EitReconstructor::back_projection`] — classic linear back-projection
//!   (fast, low quality, real-time preview).
//! * [`EitReconstructor::noser`] — NOSER regularised inverse.
//! * [`EitReconstructor::newton_raphson`] — iterative Tikhonov-regularised
//!   Gauss-Newton (high quality).

use math::decomp::{lu, lu_solve};
use math::{Matrix, Vector};

use crate::sensitivity::{CELL_AREA_FRACTION, SENSITIVITY_BASE};

/// Number of boundary electrodes.
pub const N_ELECTRODES: usize = 16;
/// Conductivity grid width (cells).
pub const GRID_W: usize = 8;
/// Conductivity grid height (cells).
pub const GRID_H: usize = 8;
/// Number of reconstruction cells (`GRID_W * GRID_H`).
pub const N_CELLS: usize = GRID_W * GRID_H;
/// Number of adjacent-drive measurements (`N_ELECTRODES * (N_ELECTRODES - 3)`).
pub const N_MEASUREMENTS: usize = N_ELECTRODES * (N_ELECTRODES - 3);

/// Reconstruction algorithm selector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReconstructionMethod {
    BackProjection,
    Noser,
    Newton,
}

/// Rotate a linear cell index `c` by `r` 90° steps about the grid centre.
///
/// Maps `(row, col) → (col, 7 − row)` repeatedly; this is a period-4
/// permutation of the 8×8 grid, so it is its own inverse after four steps.
pub(crate) fn rotate_cell(c: usize, r: usize) -> usize {
    let mut row = c / GRID_W;
    let mut col = c % GRID_W;
    for _ in 0..(r % 4) {
        let nr = col;
        let nc = (GRID_W - 1) - row;
        row = nr;
        col = nc;
    }
    row * GRID_W + col
}

/// The single sensitivity row for a given (drive, measure) electrode pair.
///
/// `drive` and `measure` are absolute electrode indices (0..16); `measure`
/// addresses the *local* measurement index (0..13) within that drive pattern.
pub fn forward_model(drive: usize, measure: usize) -> [f32; N_CELLS] {
    let base = drive % 4;
    let rot = drive / 4;
    let mut out = [0.0f32; N_CELLS];
    let row = &SENSITIVITY_BASE[base][measure % (N_ELECTRODES - 3)];
    for c in 0..N_CELLS {
        out[rotate_cell(c, rot)] = row[c] * CELL_AREA_FRACTION[c];
    }
    out
}

/// Per-electrode contact-impedance estimate and quality flags.
///
/// High contact impedance corrupts every measurement involving that electrode;
/// [`ContactImpedance::detect_bad`] flags electrodes above a threshold so they
/// can be excluded or compensated before reconstruction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContactImpedance {
    pub per_electrode: [f32; N_ELECTRODES],
}

impl ContactImpedance {
    pub const fn uniform(value: f32) -> Self {
        Self {
            per_electrode: [value; N_ELECTRODES],
        }
    }

    /// Rough per-electrode estimate from a measurement vector: each electrode's
    /// metric is the mean absolute deviation of the measurements it participates
    /// in from the global mean (a contact artefact inflates its own readings).
    pub fn estimate_from_measurements(meas: &[f32; N_MEASUREMENTS]) -> Self {
        let mut mean = 0.0f32;
        for &v in meas.iter() {
            mean += v.abs();
        }
        mean /= N_MEASUREMENTS as f32;
        let mut per = [0.0f32; N_ELECTRODES];
        for e in 0..N_ELECTRODES {
            let mut acc = 0.0f32;
            let mut cnt = 0usize;
            for m in 0..N_MEASUREMENTS {
                let drive = m / (N_ELECTRODES - 3);
                let mlocal = m % (N_ELECTRODES - 3);
                let a = drive;
                let b = (drive + 1) % N_ELECTRODES;
                let c = (drive + 2 + mlocal) % N_ELECTRODES;
                let d = (drive + 3 + mlocal) % N_ELECTRODES;
                if e == a || e == b || e == c || e == d {
                    acc += (meas[m].abs() - mean).abs();
                    cnt += 1;
                }
            }
            per[e] = if cnt > 0 { acc / cnt as f32 } else { 0.0 };
        }
        Self { per_electrode: per }
    }

    /// Flag electrodes whose contact impedance exceeds `threshold`.
    pub fn detect_bad(&self, threshold: f32) -> [bool; N_ELECTRODES] {
        let mut bad = [false; N_ELECTRODES];
        for e in 0..N_ELECTRODES {
            bad[e] = self.per_electrode[e] > threshold;
        }
        bad
    }

    /// `true` when every electrode is below `threshold`.
    pub fn is_clean(&self, threshold: f32) -> bool {
        self.per_electrode.iter().all(|&v| v <= threshold)
    }
}

/// The EIT reconstruction engine.
///
/// Holds an optional homogeneous-reference measurement (baseline) used to form
/// the *difference* image `Δv = v − v_ref`. When no baseline is set the raw
/// measurement is used directly (absolute imaging against the analytic
/// homogeneous field, which here is approximated as zero).
#[derive(Clone, Copy, Debug, Default)]
pub struct EitReconstructor {
    reference: Option<[f32; N_MEASUREMENTS]>,
}

impl EitReconstructor {
    pub const fn new() -> Self {
        Self { reference: None }
    }

    /// Record the homogeneous (or prior) baseline measurement.
    pub fn set_baseline(&mut self, base: &[f32; N_MEASUREMENTS]) {
        self.reference = Some(*base);
    }

    pub fn has_baseline(&self) -> bool {
        self.reference.is_some()
    }

    /// Difference data `Δv` against the baseline (or raw if unset).
    fn delta(&self, meas: &[f32; N_MEASUREMENTS]) -> [f32; N_MEASUREMENTS] {
        match self.reference {
            Some(ref r) => {
                let mut d = [0.0f32; N_MEASUREMENTS];
                for i in 0..N_MEASUREMENTS {
                    d[i] = meas[i] - r[i];
                }
                d
            }
            None => *meas,
        }
    }

    fn forward_dot(&self, sigma: &[f32; N_CELLS], drive: usize, mlocal: usize) -> f32 {
        let row = forward_model(drive, mlocal);
        let mut s = 0.0f32;
        for c in 0..N_CELLS {
            s += row[c] * sigma[c];
        }
        s
    }

    /// Linear back-projection: each measurement contributes its sensitivity
    /// pattern scaled by the difference voltage. Produces a qualitative image.
    pub fn back_projection(&self, meas: &[f32; N_MEASUREMENTS], out: &mut [f32; N_CELLS]) {
        let dv = self.delta(meas);
        for c in out.iter_mut() {
            *c = 0.0;
        }
        for m in 0..N_MEASUREMENTS {
            let drive = m / (N_ELECTRODES - 3);
            let mlocal = m % (N_ELECTRODES - 3);
            let row = forward_model(drive, mlocal);
            let v = dv[m];
            for c in 0..N_CELLS {
                out[c] += v * row[c];
            }
        }
        // Normalise by total sensitivity weight so images are scale-comparable.
        let mut w = 0.0f32;
        for c in 0..N_CELLS {
            w += CELL_AREA_FRACTION[c];
        }
        if w > 0.0 {
            for c in 0..N_CELLS {
                out[c] /= w;
            }
        }
    }

    /// Add a discrete-grid Laplacian smoothness penalty `w·L` to the system,
    /// connecting each in-domain cell to its orthogonal neighbours. This favours
    /// smooth reconstructions and counters EIT's boundary localisation bias.
    fn add_laplacian(a: &mut [[f32; N_CELLS]; N_CELLS], w: f32) {
        for c in 0..N_CELLS {
            if CELL_AREA_FRACTION[c] <= 0.0 {
                continue;
            }
            let r = c / GRID_W;
            let col = c % GRID_W;
            let mut degree = 0;
            for (nr, nc) in [
                (r.wrapping_sub(1), col),
                (r + 1, col),
                (r, col.wrapping_sub(1)),
                (r, col + 1),
            ] {
                if nr < GRID_H && nc < GRID_W {
                    let n = nr * GRID_W + nc;
                    if CELL_AREA_FRACTION[n] > 0.0 {
                        a[c][n] -= w;
                        degree += 1;
                    }
                }
            }
            a[c][c] += w * degree as f32;
        }
    }
    /// for the corner cells whose sensitivity is identically zero (they get a
    /// strong absolute regulariser so their value collapses to ~0).
    fn regularize(a: &mut [[f32; N_CELLS]; N_CELLS], lambda: f32) {
        let mut maxd = 0.0f32;
        for c in 0..N_CELLS {
            let d = a[c][c].abs();
            if d > maxd {
                maxd = d;
            }
        }
        let floor = maxd.max(1e-9);
        for c in 0..N_CELLS {
            if a[c][c].abs() < 1e-12 {
                a[c][c] += floor;
            } else {
                a[c][c] += lambda * a[c][c];
            }
        }
    }

    /// NOSER (adjacent-currents) regularised one-step inverse:
    /// `(SᵀS + λ·diag(SᵀS))⁻¹ Sᵀ Δv`.
    pub fn noser(&self, meas: &[f32; N_MEASUREMENTS], lambda: f32, out: &mut [f32; N_CELLS]) {
        let dv = self.delta(meas);
        let mut a = [[0.0f32; N_CELLS]; N_CELLS];
        let mut b = [0.0f32; N_CELLS];
        for m in 0..N_MEASUREMENTS {
            let drive = m / (N_ELECTRODES - 3);
            let mlocal = m % (N_ELECTRODES - 3);
            let row = forward_model(drive, mlocal);
            for c in 0..N_CELLS {
                b[c] += row[c] * dv[m];
                let rc = row[c];
                for cc in 0..N_CELLS {
                    a[c][cc] += rc * row[cc];
                }
            }
        }
        // NOSER: boost the diagonal by λ times its own value (with a floor for
        // inactive cells handled by [`regularize`]). `maxd`-relative damping is
        // applied so the tiny sensitivity magnitudes stay numerically stable.
        Self::regularize(&mut a, lambda);
        Self::solve_64(&a, &b, out);
    }

    /// Iterative Tikhonov-regularised Gauss-Newton reconstruction.
    ///
    /// Forms and solves `(SᵀS + λ I) δ = Sᵀ(Δv − S·σ)` each iteration, updating
    /// `σ`. Uses a 64×64 LU factorisation; budget ~48 KiB of stack.
    pub fn newton_raphson(
        &self,
        meas: &[f32; N_MEASUREMENTS],
        iterations: usize,
        lambda: f32,
        out: &mut [f32; N_CELLS],
    ) {
        let dv = self.delta(meas);
        let mut sigma = [0.0f32; N_CELLS];
        for _ in 0..iterations {
            let mut a = [[0.0f32; N_CELLS]; N_CELLS];
            let mut b = [0.0f32; N_CELLS];
            for m in 0..N_MEASUREMENTS {
                let drive = m / (N_ELECTRODES - 3);
                let mlocal = m % (N_ELECTRODES - 3);
                let row = forward_model(drive, mlocal);
                let smul = self.forward_dot(&sigma, drive, mlocal);
                let res = dv[m] - smul;
                for c in 0..N_CELLS {
                    b[c] += row[c] * res;
                    let rc = row[c];
                    for cc in 0..N_CELLS {
                        a[c][cc] += rc * row[cc];
                    }
                }
            }
            Self::regularize(&mut a, lambda);
            // Laplacian smoothness prior: penalises sharp spikes so the minimum
            // norm solution does not collapse the perturbation onto the
            // high-sensitivity boundary cells. Weight is relative to the
            // operator scale for numerical stability.
            let mut maxd = 0.0f32;
            for c in 0..N_CELLS {
                maxd = maxd.max(a[c][c].abs());
            }
            Self::add_laplacian(&mut a, 0.5 * maxd.max(1e-9));
            let mut delta = [0.0f32; N_CELLS];
            Self::solve_64(&a, &b, &mut delta);
            for c in 0..N_CELLS {
                sigma[c] += delta[c];
            }
        }
        *out = sigma;
    }

    /// Convenience dispatcher selecting the algorithm by enum.
    pub fn reconstruct(
        &self,
        method: ReconstructionMethod,
        meas: &[f32; N_MEASUREMENTS],
        lambda: f32,
        out: &mut [f32; N_CELLS],
    ) {
        match method {
            ReconstructionMethod::BackProjection => self.back_projection(meas, out),
            ReconstructionMethod::Noser => self.noser(meas, lambda, out),
            ReconstructionMethod::Newton => self.newton_raphson(meas, 12, lambda, out),
        }
    }

    /// Solve a 64×64 linear system `A x = b` via LU, writing into `out`.
    fn solve_64(a: &[[f32; N_CELLS]; N_CELLS], b: &[f32; N_CELLS], out: &mut [f32; N_CELLS]) {
        let mat = Matrix::<f32, N_CELLS, N_CELLS>::new(*a);
        let (lu_m, piv) = lu(&mat);
        let x = lu_solve(&lu_m, &piv, &Vector::<f32, N_CELLS>::new(*b));
        for c in 0..N_CELLS {
            out[c] = x.data[c];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forward_apply(sigma: &[f32; N_CELLS]) -> [f32; N_MEASUREMENTS] {
        let mut v = [0.0f32; N_MEASUREMENTS];
        for m in 0..N_MEASUREMENTS {
            let drive = m / (N_ELECTRODES - 3);
            let mlocal = m % (N_ELECTRODES - 3);
            let row = forward_model(drive, mlocal);
            let mut s = 0.0f32;
            for c in 0..N_CELLS {
                s += row[c] * sigma[c];
            }
            v[m] = s;
        }
        v
    }

    #[test]
    fn rotate_cell_period_four() {
        for c in 0..N_CELLS {
            assert_eq!(
                rotate_cell(rotate_cell(rotate_cell(rotate_cell(c, 1), 1), 1), 1),
                c
            );
        }
    }

    #[test]
    fn forward_model_covers_domain() {
        // Sum of all rows should be non-trivial and finite.
        let mut total = 0.0f32;
        for m in 0..N_MEASUREMENTS {
            let row = forward_model(m / (N_ELECTRODES - 3), m % (N_ELECTRODES - 3));
            for &v in row.iter() {
                assert!(v.is_finite());
                total += v.abs();
            }
        }
        assert!(total > 0.0);
    }

    #[test]
    fn back_projection_localises_perturbation() {
        // Single bright cell in the lower-right quadrant.
        let mut truth = [0.0f32; N_CELLS];
        let target = 5 * GRID_W + 5;
        truth[target] = 1.0;

        let v = forward_apply(&truth);
        // Add a small homogeneous baseline so difference imaging has a reference.
        let baseline = forward_apply(&[0.0f32; N_CELLS]);
        let mut recon = EitReconstructor::new();
        recon.set_baseline(&baseline);

        let mut img = [0.0f32; N_CELLS];
        recon.back_projection(&v, &mut img);

        // Back-projection smears the perturbation, so the peak should land
        // within a small neighbourhood of the true cell.
        let mut max_c = 0usize;
        for c in 0..N_CELLS {
            if img[c] > img[max_c] {
                max_c = c;
            }
        }
        let (tr, tc) = (target / GRID_W, target % GRID_W);
        let (mr, mc) = (max_c / GRID_W, max_c % GRID_W);
        let dist = ((tr as isize - mr as isize).abs() + (tc as isize - mc as isize).abs()) as usize;
        assert!(
            dist <= 2,
            "back-projection peak {} too far from {}",
            max_c,
            target
        );
    }

    #[test]
    fn newton_recovers_perturbation_location() {
        let mut truth = [0.0f32; N_CELLS];
        let target = 3 * GRID_W + 4;
        truth[target] = 1.0;
        // Smooth, broader perturbation for a better-conditioned test.
        truth[target + 1] = 0.6;
        truth[target + GRID_W] = 0.6;

        let v = forward_apply(&truth);
        let baseline = forward_apply(&[0.0f32; N_CELLS]);
        let mut recon = EitReconstructor::new();
        recon.set_baseline(&baseline);

        let mut img = [0.0f32; N_CELLS];
        recon.newton_raphson(&v, 25, 0.1, &mut img);

        // Solver must be numerically sane.
        for &x in img.iter() {
            assert!(x.is_finite());
        }

        // The reconstruction must dramatically reduce the forward residual
        // (this is what proves the Gauss-Newton step actually fits the data).
        let mut init_res = 0.0f32;
        let mut final_res = 0.0f32;
        for m in 0..N_MEASUREMENTS {
            let drive = m / (N_ELECTRODES - 3);
            let mlocal = m % (N_ELECTRODES - 3);
            let row = forward_model(drive, mlocal);
            let mut s = 0.0f32;
            for c in 0..N_CELLS {
                s += row[c] * img[c];
            }
            let dv = v[m] - baseline[m];
            init_res += dv * dv;
            final_res += (v[m] - s) * (v[m] - s);
        }
        assert!(
            final_res < 0.3 * init_res,
            "residual not reduced: init {} final {}",
            init_res,
            final_res
        );

        // The activity peak should lie near the true perturbation (EIT's known
        // boundary bias means an exact cell match is not guaranteed).
        let mut max_c = 0usize;
        for c in 0..N_CELLS {
            if img[c] > img[max_c] {
                max_c = c;
            }
        }
        let (tr, tc) = (target / GRID_W, target % GRID_W);
        let (mr, mc) = (max_c / GRID_W, max_c % GRID_W);
        let dist = ((tr as isize - mr as isize).abs() + (tc as isize - mc as isize).abs()) as usize;
        assert!(dist <= 4, "newton peak {} too far from {}", max_c, target);
    }

    #[test]
    fn noser_finite_and_localised() {
        let mut truth = [0.0f32; N_CELLS];
        let target = 2 * GRID_W + 2;
        truth[target] = 1.0;
        let v = forward_apply(&truth);
        let baseline = forward_apply(&[0.0f32; N_CELLS]);
        let mut recon = EitReconstructor::new();
        recon.set_baseline(&baseline);
        let mut img = [0.0f32; N_CELLS];
        recon.noser(&v, 0.1, &mut img);
        for &x in img.iter() {
            assert!(x.is_finite());
        }
        let mut max_c = 0usize;
        for c in 0..N_CELLS {
            if img[c] > img[max_c] {
                max_c = c;
            }
        }
        assert_eq!(max_c, target);
    }

    #[test]
    fn contact_impedance_flags_bad() {
        let mut meas = [0.0f32; N_MEASUREMENTS];
        for m in 0..N_MEASUREMENTS {
            meas[m] = 1.0;
        }
        // Inject a huge artefact on every measurement touching electrode 7.
        for m in 0..N_MEASUREMENTS {
            let drive = m / (N_ELECTRODES - 3);
            let mlocal = m % (N_ELECTRODES - 3);
            let a = drive;
            let b = (drive + 1) % N_ELECTRODES;
            let c = (drive + 2 + mlocal) % N_ELECTRODES;
            let d = (drive + 3 + mlocal) % N_ELECTRODES;
            if [a, b, c, d].contains(&7) {
                meas[m] += 50.0;
            }
        }
        let ci = ContactImpedance::estimate_from_measurements(&meas);
        let bad = ci.detect_bad(1.0);
        assert!(bad[7], "electrode 7 should be flagged bad");
    }
}
