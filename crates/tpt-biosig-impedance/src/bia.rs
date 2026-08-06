//! Bioelectrical impedance analysis (BIA) — tetrapolar, multi-frequency body
//! composition estimation with Cole-Cole dispersion fitting.
//!
//! The pipeline is `MultiFrequencySweep` (one [`BiaSample`] per excitation
//! frequency) → [`BiaAnalyzer::fit`] (Gauss-Newton [`ColeColeParams`] fit) →
//! [`BiaAnalyzer::analyze`] (extrapolated `R0`/`Rinf` + empirical body
//! composition). Everything is `no_std` / `no_alloc`; buffers are fixed-size
//! arrays sized by [`MAX_FREQS`].

use math::scalar::{cos, powf, sin, sqrt, PI, TWO_PI};
use math::{decomp::lu, decomp::lu_solve, Matrix, Vector};

/// Maximum number of excitation frequencies in a single sweep.
pub const MAX_FREQS: usize = 8;

/// Nominal clinical excitation frequencies (5 / 50 / 500 kHz).
pub const DEFAULT_FREQS: [f32; 3] = [5_000.0, 50_000.0, 500_000.0];

/// Biological sex — affects the hydration/hydration-split constants.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sex {
    Male,
    Female,
}

/// A person for whom body composition is being estimated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodySubject {
    pub sex: Sex,
    pub age_years: f32,
    pub height_cm: f32,
    pub weight_kg: f32,
}

/// Tetrapolar electrode geometry and drive configuration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TetrapolarConfig {
    /// Centre-to-centre spacing of the current-injecting electrodes (cm).
    pub electrode_spacing_cm: f32,
    /// Drive current amplitude (mA).
    pub current_ma: f32,
}

/// One complex impedance measurement at a single frequency.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BiaSample {
    pub freq_hz: f32,
    pub magnitude: f32,
    /// Phase angle in degrees.
    pub phase_deg: f32,
}

/// A fixed-capacity collection of [`BiaSample`]s across a frequency sweep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MultiFrequencySweep {
    pub samples: [BiaSample; MAX_FREQS],
    pub count: usize,
}

impl MultiFrequencySweep {
    pub const fn new() -> Self {
        Self {
            samples: [BiaSample {
                freq_hz: 0.0,
                magnitude: 0.0,
                phase_deg: 0.0,
            }; MAX_FREQS],
            count: 0,
        }
    }

    /// Append a sample; returns `false` when the sweep is full.
    pub fn push(&mut self, s: BiaSample) -> bool {
        if self.count >= MAX_FREQS {
            return false;
        }
        self.samples[self.count] = s;
        self.count += 1;
        true
    }

    /// Iterate the populated samples.
    pub fn iter(&self) -> impl Iterator<Item = &BiaSample> {
        self.samples[..self.count].iter()
    }

    /// Build a sweep directly from parallel frequency / magnitude / phase arrays.
    pub fn from_arrays(freqs: &[f32], mag: &[f32], phase_deg: &[f32]) -> Self {
        let mut s = Self::new();
        let n = freqs
            .len()
            .min(mag.len())
            .min(phase_deg.len())
            .min(MAX_FREQS);
        for i in 0..n {
            s.push(BiaSample {
                freq_hz: freqs[i],
                magnitude: mag[i],
                phase_deg: phase_deg[i],
            });
        }
        s
    }
}

/// Fitted Cole-Cole dispersion parameters:
///
/// ```text
/// Z(ω) = R∞ + (R0 − R∞) / (1 + (j ω τ)^α),   τ = 1 / (2π fc)
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColeColeParams {
    /// Low-frequency (extrapolated DC) resistance (Ω).
    pub r0: f32,
    /// High-frequency (extrapolated infinite) resistance (Ω).
    pub r_inf: f32,
    /// Characteristic relaxation frequency (Hz).
    pub fc: f32,
    /// Dispersion exponent (0 < α < 1).
    pub alpha: f32,
}

/// Result of a Gauss-Newton Cole-Cole fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColeColeFit {
    pub params: ColeColeParams,
    /// Root-mean-square residual of the fit (Ω in complex plane).
    pub rms_error: f32,
}

/// Estimated body composition derived from the Cole-Cole fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyComposition {
    /// Total body water (L).
    pub tbw_l: f32,
    /// Extra-cellular water (L).
    pub ecw_l: f32,
    /// Intra-cellular water (L).
    pub icw_l: f32,
    /// Fat-free mass (kg).
    pub ffm_kg: f32,
    /// Fat mass (kg).
    pub fm_kg: f32,
    /// Body-fat percentage (%).
    pub fat_pct: f32,
}

/// Full BIA analysis: dispersion fit + body composition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BiaAnalysis {
    pub cole: ColeColeFit,
    pub body: BodyComposition,
}

/// Evaluate the complex Cole-Cole impedance `(re, im)` at frequency `f`.
#[inline]
fn cole_complex(p: &ColeColeParams, f: f32) -> (f32, f32) {
    let w = TWO_PI * f;
    let tau = 1.0 / (TWO_PI * p.fc);
    let phitau = w * tau;
    let mag_a = powf(phitau, p.alpha);
    let ang = p.alpha * (PI / 2.0);
    let re_a = mag_a * cos(ang);
    let im_a = mag_a * sin(ang);
    // Denominator D = 1 + (jωτ)^α = (1 + re_a) + j·im_a
    let dd = (1.0 + re_a) * (1.0 + re_a) + im_a * im_a;
    let num = p.r0 - p.r_inf;
    let zc_re = num * (1.0 + re_a) / dd;
    let zc_im = -num * im_a / dd;
    (p.r_inf + zc_re, zc_im)
}

/// Phase angle (degrees) of the impedance at a given frequency.
pub fn phase_at(p: &ColeColeParams, f: f32) -> f32 {
    let (re, im) = cole_complex(p, f);
    math::scalar::atan2(im, re) * 180.0 / PI
}

/// The BIA analysis engine. Stateless; all buffers are stack-local.
#[derive(Clone, Copy, Debug, Default)]
pub struct BiaAnalyzer;

impl BiaAnalyzer {
    pub const fn new() -> Self {
        Self
    }

    /// Clamp parameters into their physical range.
    fn clamp_params(p: ColeColeParams) -> ColeColeParams {
        let r0 = p.r0.max(1.0);
        let r_inf = p.r_inf.max(0.1).min(r0 * 0.999);
        ColeColeParams {
            r0,
            r_inf,
            fc: p.fc.max(100.0),
            alpha: p.alpha.clamp(0.05, 0.99),
        }
    }

    /// Sum-of-squares complex residual for the current parameters.
    fn sweep_sse(p: &ColeColeParams, sweep: &MultiFrequencySweep) -> f32 {
        let n = sweep.count;
        let mut sse = 0.0f32;
        for i in 0..n {
            let s = sweep.samples[i];
            let phase = s.phase_deg * PI / 180.0;
            let er = s.magnitude * cos(phase);
            let ei = s.magnitude * sin(phase);
            let (mr, mi) = cole_complex(p, s.freq_hz);
            let dr = mr - er;
            let di = mi - ei;
            sse += dr * dr + di * di;
        }
        sse
    }

    /// Fit Cole-Cole parameters to a frequency sweep via Levenberg-Marquardt
    /// (Gauss-Newton with a backtracking line search so the fit never diverges).
    ///
    /// Residuals are the complex (real, imag) differences between the measured
    /// impedance and the model; the 4×4 normal-equation system is solved with
    /// the workspace LU solver. Derivatives are finite-differenced.
    pub fn fit(&self, sweep: &MultiFrequencySweep) -> ColeColeFit {
        let n = sweep.count;
        let (mut lo, mut hi) = (sweep.samples[0], sweep.samples[0]);
        for i in 1..n {
            if sweep.samples[i].freq_hz < lo.freq_hz {
                lo = sweep.samples[i];
            }
            if sweep.samples[i].freq_hz > hi.freq_hz {
                hi = sweep.samples[i];
            }
        }
        let mut p = ColeColeParams {
            r0: lo.magnitude.max(1.0),
            r_inf: hi.magnitude.max(0.5),
            fc: 50_000.0,
            alpha: 0.6,
        };
        p = Self::clamp_params(p);

        let mut rms = sqrt(Self::sweep_sse(&p, sweep) / (2.0 * n as f32).max(1.0));

        for _iter in 0..120 {
            // Accumulate the 4×4 normal equations JᵀJ · δ = Jᵀr.
            let mut jtj = [[0.0f32; 4]; 4];
            let mut jtr = [0.0f32; 4];
            for i in 0..n {
                let s = sweep.samples[i];
                let phase = s.phase_deg * PI / 180.0;
                let er = s.magnitude * cos(phase);
                let ei = s.magnitude * sin(phase);
                let (mr, mi) = cole_complex(&p, s.freq_hz);
                let res = [mr - er, mi - ei];

                // Finite-difference Jacobian columns (dmr/dp, dmi/dp).
                let mut jac = [[0.0f32; 4]; 2];
                for a in 0..4 {
                    let base = match a {
                        0 => p.r0,
                        1 => p.r_inf,
                        2 => p.fc,
                        _ => p.alpha,
                    };
                    let eps = if a == 2 {
                        1.0f32.max(base * 1e-3)
                    } else {
                        1e-3 * base.abs().max(1.0)
                    };
                    let perturbed = base + eps;
                    let mut pp = p;
                    match a {
                        0 => pp.r0 = perturbed,
                        1 => pp.r_inf = perturbed,
                        2 => pp.fc = perturbed,
                        _ => pp.alpha = perturbed,
                    }
                    let (mr2, mi2) = cole_complex(&pp, s.freq_hz);
                    jac[0][a] = (mr2 - mr) / eps;
                    jac[1][a] = (mi2 - mi) / eps;
                }
                for a in 0..4 {
                    jtr[a] += jac[0][a] * res[0] + jac[1][a] * res[1];
                    for b in 0..4 {
                        jtj[a][b] += jac[0][a] * jac[0][b] + jac[1][a] * jac[1][b];
                    }
                }
            }

            // Regularise the diagonal slightly for numerical stability.
            for a in 0..4 {
                jtj[a][a] += 1e-6;
            }
            let mat = Matrix::<f32, 4, 4>::new(jtj);
            let (lu_m, piv) = lu(&mat);
            let delta = lu_solve(&lu_m, &piv, &Vector::<f32, 4>::new(jtr));
            let step = [delta.data[0], delta.data[1], delta.data[2], delta.data[3]];

            // Backtracking line search: keep the best step, never a worse one.
            let mut scale = 1.0f32;
            let mut best_cand = p;
            let mut best_rms = rms;
            let mut improved = false;
            for _ in 0..20 {
                let cand = Self::clamp_params(ColeColeParams {
                    r0: (p.r0 + scale * step[0]),
                    r_inf: (p.r_inf + scale * step[1]),
                    fc: (p.fc + scale * step[2]),
                    alpha: (p.alpha + scale * step[3]),
                });
                let crm = sqrt(Self::sweep_sse(&cand, sweep) / (2.0 * n as f32).max(1.0));
                if crm <= best_rms {
                    best_cand = cand;
                    best_rms = crm;
                    improved = true;
                    break;
                }
                scale *= 0.5;
            }
            if !improved {
                // No step improves the fit → converged.
                break;
            }

            // Convergence on the accepted step magnitude.
            let dparam = [
                best_cand.r0 - p.r0,
                best_cand.r_inf - p.r_inf,
                best_cand.fc - p.fc,
                best_cand.alpha - p.alpha,
            ];
            let mut max_rel = 0.0f32;
            for a in 0..4 {
                let denom = [best_cand.r0, best_cand.r_inf, best_cand.fc, 1.0][a];
                max_rel = max_rel.max((dparam[a] / denom).abs());
            }
            p = best_cand;
            rms = best_rms;
            if max_rel < 1e-6 {
                break;
            }
        }

        ColeColeFit {
            params: p,
            rms_error: rms,
        }
    }

    /// Run the full analysis: dispersion fit + body composition.
    pub fn analyze(&self, subject: &BodySubject, sweep: &MultiFrequencySweep) -> BiaAnalysis {
        let cole = self.fit(sweep);
        let body = body_composition(subject, &cole.params);
        BiaAnalysis { cole, body }
    }
}

/// Empirical body-composition model from the fitted `R0`.
///
/// Total body water is estimated from the classic `height² / R0` conductivity
/// relation; fat-free mass assumes ~73% water fraction; the intra/extra-cellular
/// split uses the 50 kHz phase angle as a hydration proxy.
pub fn body_composition(subject: &BodySubject, p: &ColeColeParams) -> BodyComposition {
    let h2 = subject.height_cm * subject.height_cm;
    let k = match subject.sex {
        Sex::Male => 0.392,
        Sex::Female => 0.342,
    };
    let tbw_l = (k * h2 / p.r0.max(1.0)).max(0.0);
    let ffm_kg = tbw_l / 0.73;
    let fm_kg = (subject.weight_kg - ffm_kg).max(0.0);
    let fat_pct = if subject.weight_kg > 0.0 {
        fm_kg / subject.weight_kg * 100.0
    } else {
        0.0
    };

    let phase50 = phase_at(p, 50_000.0);
    let icw_frac = (phase50 / (phase50 + 5.0)).clamp(0.0, 1.0);
    let icw_l = tbw_l * icw_frac;
    let ecw_l = tbw_l - icw_l;

    BodyComposition {
        tbw_l,
        ecw_l,
        icw_l,
        ffm_kg,
        fm_kg,
        fat_pct,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_sweep(p: ColeColeParams, freqs: &[f32]) -> MultiFrequencySweep {
        let mut s = MultiFrequencySweep::new();
        for &f in freqs {
            let (re, im) = cole_complex(&p, f);
            let mag = sqrt(re * re + im * im);
            let phase = math::scalar::atan2(im, re) * 180.0 / PI;
            s.push(BiaSample {
                freq_hz: f,
                magnitude: mag,
                phase_deg: phase,
            });
        }
        s
    }

    #[test]
    fn cole_model_monotonic_resistance() {
        // |Z| should decrease from R0 (DC) to R∞ (high freq).
        let p = ColeColeParams {
            r0: 500.0,
            r_inf: 100.0,
            fc: 50_000.0,
            alpha: 0.65,
        };
        let (re_lo, _) = cole_complex(&p, 1.0);
        let (re_hi, _) = cole_complex(&p, 1_000_000_000.0);
        assert!(re_lo > re_hi);
        assert!((re_lo - 500.0).abs() < 1.0);
        assert!((re_hi - 100.0).abs() < 1.0);
    }

    #[test]
    fn fit_recovers_parameters() {
        let truth = ColeColeParams {
            r0: 470.0,
            r_inf: 95.0,
            fc: 48_000.0,
            alpha: 0.62,
        };
        let sweep = synthetic_sweep(
            truth,
            &[
                5.0,
                5_000.0,
                50_000.0,
                200_000.0,
                500_000.0,
                1_000_000.0,
                5_000_000.0,
            ],
        );
        let analyzer = BiaAnalyzer::new();
        let fit = analyzer.fit(&sweep);
        assert!(
            (fit.params.r0 - truth.r0).abs() / truth.r0 < 0.1,
            "r0 err {}",
            fit.params.r0
        );
        assert!(
            (fit.params.r_inf - truth.r_inf).abs() / truth.r_inf < 0.2,
            "r_inf err {}",
            fit.params.r_inf
        );
        assert!(
            fit.rms_error / truth.r0 < 0.02,
            "relative rms {} (abs {})",
            fit.rms_error / truth.r0,
            fit.rms_error
        );
    }

    #[test]
    fn body_composition_internal_consistency() {
        // Invert the TBW relation to pick an R0 consistent with 40 L TBW.
        let subject = BodySubject {
            sex: Sex::Male,
            age_years: 30.0,
            height_cm: 178.0,
            weight_kg: 78.0,
        };
        let expected_tbw = 40.0;
        let r0 = 0.392 * (subject.height_cm * subject.height_cm) / expected_tbw;
        let p = ColeColeParams {
            r0,
            r_inf: r0 * 0.3,
            fc: 50_000.0,
            alpha: 0.65,
        };
        let bc = body_composition(&subject, &p);
        assert!((bc.tbw_l - expected_tbw).abs() / expected_tbw < 0.05);
        assert!(bc.ffm_kg > 0.0 && bc.fm_kg >= 0.0);
        assert!(bc.fat_pct > 0.0 && bc.fat_pct < 100.0);
        assert!((bc.ecw_l + bc.icw_l - bc.tbw_l).abs() < 1e-3);
    }

    #[test]
    fn analyze_full_pipeline() {
        let subject = BodySubject {
            sex: Sex::Female,
            age_years: 45.0,
            height_cm: 165.0,
            weight_kg: 62.0,
        };
        let p = ColeColeParams {
            r0: 520.0,
            r_inf: 150.0,
            fc: 55_000.0,
            alpha: 0.6,
        };
        let sweep = synthetic_sweep(p, &DEFAULT_FREQS);
        let analyzer = BiaAnalyzer::new();
        let a = analyzer.analyze(&subject, &sweep);
        assert!(a.body.tbw_l > 0.0);
        assert!((a.body.ffm_kg + a.body.fm_kg - subject.weight_kg).abs() < 1e-2);
    }
}
