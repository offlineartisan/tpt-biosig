//! Doppler processing: clutter (wall) filtering, autocorrelation velocity
//! estimation, and spectral Doppler.
//!
//! All estimators operate on a *slow-time ensemble*: the complex baseband (I/Q)
//! samples taken from one range gate across `M` consecutive transmit events at
//! the pulse-repetition frequency (PRF).
//!
//! # Sign convention
//!
//! A target moving **towards** the transducer shortens the round trip on every
//! pulse, which advances the demodulated phase: `x[m] = A·exp(j·Δφ·m)` with
//! `Δφ > 0`. Positive Doppler frequencies and positive velocities therefore mean
//! *towards the probe*, matching the usual colour-flow convention.

use dsp::HighpassFilter;
use math::complex::Complex32;
use math::fft::fft;
use math::scalar::{cos, TWO_PI};

/// Maximum slow-time ensemble length handled by the fixed-size buffers here.
pub const MAX_ENSEMBLE: usize = 64;

/// Pulsed-Doppler acquisition parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DopplerConfig {
    /// Pulse-repetition frequency (Hz) — the slow-time sample rate.
    pub prf_hz: f32,
    /// Transmit centre frequency (Hz).
    pub center_freq_hz: f32,
    /// Speed of sound in the medium (m/s).
    pub sound_speed_m_s: f32,
    /// Beam-to-flow angle (radians); `0` means flow along the beam.
    pub beam_angle_rad: f32,
}

impl DopplerConfig {
    /// Config for an on-axis measurement in soft tissue.
    pub const fn new(prf_hz: f32, center_freq_hz: f32) -> Self {
        Self {
            prf_hz,
            center_freq_hz,
            sound_speed_m_s: crate::SPEED_OF_SOUND_M_S,
            beam_angle_rad: 0.0,
        }
    }

    /// Convert a Doppler frequency shift (Hz) into an axial velocity (m/s).
    pub fn velocity_from_doppler(&self, doppler_hz: f32) -> f32 {
        let ca = cos(self.beam_angle_rad);
        if self.center_freq_hz <= 0.0 || ca == 0.0 {
            return 0.0;
        }
        self.sound_speed_m_s * doppler_hz / (2.0 * self.center_freq_hz * ca)
    }

    /// Unambiguous (Nyquist) velocity `c·PRF / (4·f0·cos θ)` in m/s. Estimates
    /// beyond this magnitude alias.
    pub fn nyquist_velocity(&self) -> f32 {
        self.velocity_from_doppler(self.prf_hz * 0.5)
    }
}

/// Free-function form of [`DopplerConfig::nyquist_velocity`].
pub fn nyquist_velocity(prf_hz: f32, center_freq_hz: f32, sound_speed_m_s: f32) -> f32 {
    if center_freq_hz <= 0.0 {
        return 0.0;
    }
    sound_speed_m_s * prf_hz / (4.0 * center_freq_hz)
}

/// Complex wall (clutter) filter: a biquad high-pass applied independently to
/// the I and Q channels of the slow-time signal.
///
/// Stationary tissue produces a near-DC slow-time signal that is orders of
/// magnitude stronger than blood echoes; rejecting it is a prerequisite for a
/// usable velocity estimate. Because the same real filter is used on both
/// channels, the response is symmetric in Doppler frequency, so flow towards and
/// away from the probe is treated identically.
#[derive(Clone, Copy, Debug)]
pub struct WallFilter {
    hp_i: HighpassFilter,
    hp_q: HighpassFilter,
}

impl WallFilter {
    /// Build a wall filter with `cutoff_hz` rejection band at the given PRF.
    pub fn new(prf_hz: f32, cutoff_hz: f32) -> Self {
        Self::with_q(prf_hz, cutoff_hz, 0.707)
    }

    /// Build a wall filter with an explicit biquad `q`.
    pub fn with_q(prf_hz: f32, cutoff_hz: f32, q: f32) -> Self {
        Self {
            hp_i: HighpassFilter::new(prf_hz, cutoff_hz, q),
            hp_q: HighpassFilter::new(prf_hz, cutoff_hz, q),
        }
    }

    /// Filter a single slow-time sample.
    pub fn process(&mut self, x: Complex32) -> Complex32 {
        Complex32::new(self.hp_i.process(x.re), self.hp_q.process(x.im))
    }

    /// Filter a whole ensemble into `out`, returning the number of samples
    /// written. The filter state persists across calls; use [`Self::reset`]
    /// between unrelated ensembles.
    pub fn filter_ensemble(&mut self, input: &[Complex32], out: &mut [Complex32]) -> usize {
        let n = input.len().min(out.len());
        for i in 0..n {
            out[i] = self.process(input[i]);
        }
        n
    }

    /// Clear the filter memory.
    pub fn reset(&mut self) {
        self.hp_i.reset();
        self.hp_q.reset();
    }
}

/// Zeroth-order (mean-subtraction) clutter filter.
///
/// Removes the complex DC component of a short ensemble. Unlike the IIR
/// [`WallFilter`] it has no start-up transient, which makes it the better choice
/// for the very short ensembles (8–16 pulses) used in colour flow.
///
/// Returns the removed clutter mean.
pub fn remove_clutter_mean(input: &[Complex32], out: &mut [Complex32]) -> Complex32 {
    let n = input.len().min(out.len());
    if n == 0 {
        return Complex32::ZERO;
    }
    let mut mean = Complex32::ZERO;
    for x in input.iter().take(n) {
        mean = mean + *x;
    }
    mean = mean * (1.0 / n as f32);
    for i in 0..n {
        out[i] = input[i] - mean;
    }
    mean
}

/// Lag-one slow-time autocorrelation `R(1) = Σ x[m+1] · conj(x[m])`.
///
/// The argument of `R(1)` is the mean phase advance per pulse; its magnitude
/// indicates how coherent (narrow-band) the flow signal is.
pub fn autocorrelation_r1(iq: &[Complex32]) -> Complex32 {
    let mut acc = Complex32::ZERO;
    if iq.len() < 2 {
        return acc;
    }
    for m in 0..iq.len() - 1 {
        acc = acc + iq[m + 1] * iq[m].conjugate();
    }
    acc
}

/// Lag-zero autocorrelation `R(0) = Σ |x[m]|²` — the ensemble power.
pub fn autocorrelation_r0(iq: &[Complex32]) -> f32 {
    let mut acc = 0.0;
    for x in iq {
        acc += x.magnitude_sq();
    }
    acc
}

/// Kasai mean Doppler frequency (Hz) from the lag-one autocorrelation.
///
/// `f_d = PRF / (2π) · arg R(1)`, unambiguous within `±PRF/2`.
pub fn mean_doppler_frequency(iq: &[Complex32], prf_hz: f32) -> f32 {
    let r1 = autocorrelation_r1(iq);
    if r1.magnitude_sq() <= 0.0 {
        return 0.0;
    }
    prf_hz * r1.phase() / TWO_PI
}

/// Normalised spectral width in `[0, 1]`: `1 − |R(1)| / R(0)`.
///
/// `0` is a perfectly coherent single-velocity target; values near `1` indicate
/// turbulent or noise-dominated flow.
pub fn spectral_width(iq: &[Complex32]) -> f32 {
    let r0 = autocorrelation_r0(iq);
    if r0 <= 0.0 || iq.len() < 2 {
        return 0.0;
    }
    let coherence = autocorrelation_r1(iq).magnitude() / r0;
    let w = 1.0 - coherence;
    if w < 0.0 {
        0.0
    } else if w > 1.0 {
        1.0
    } else {
        w
    }
}

/// Axial velocity (m/s) of a range gate, estimated by the Kasai autocorrelation
/// method. Positive means motion **towards** the transducer.
pub fn velocity_from_iq(iq: &[Complex32], config: &DopplerConfig) -> f32 {
    config.velocity_from_doppler(mean_doppler_frequency(iq, config.prf_hz))
}

/// Colour-flow estimate for one range gate: clutter rejection followed by the
/// autocorrelation velocity estimator.
///
/// Returns `(velocity_m_s, power, spectral_width)`.
pub fn color_flow_estimate(iq: &[Complex32], config: &DopplerConfig) -> (f32, f32, f32) {
    let n = iq.len().min(MAX_ENSEMBLE);
    let mut filtered = [Complex32::ZERO; MAX_ENSEMBLE];
    remove_clutter_mean(&iq[..n], &mut filtered[..n]);
    let slice = &filtered[..n];
    (
        velocity_from_iq(slice, config),
        autocorrelation_r0(slice),
        spectral_width(slice),
    )
}

/// Doppler frequency (Hz) represented by bin `i` of a [`spectral_doppler`]
/// power spectrum of length `n`.
pub fn spectrum_bin_frequency(i: usize, n: usize, prf_hz: f32) -> f32 {
    if n == 0 {
        return 0.0;
    }
    ((i as f32) - (n as f32) * 0.5) * prf_hz / (n as f32)
}

/// Spectral Doppler of a range-gated I/Q ensemble.
///
/// Applies a Hann window, takes the `n`-point FFT, and fills `out_power` with
/// the power spectrum in *fftshifted* order, so `out_power[i]` corresponds to
/// the Doppler frequency given by [`spectrum_bin_frequency`] (from `−PRF/2` up
/// to `+PRF/2`). Returns the Doppler frequency (Hz) of the strongest bin.
///
/// `iq.len()` must be a power of two in `2..=`[`MAX_ENSEMBLE`] and `out_power`
/// must be at least that long.
///
/// # Panics
/// Panics if the length constraints are violated.
pub fn spectral_doppler(iq: &[Complex32], prf_hz: f32, out_power: &mut [f32]) -> f32 {
    let n = iq.len();
    assert!(
        n >= 2 && n <= MAX_ENSEMBLE && n.is_power_of_two(),
        "Doppler ensemble length must be a power of two <= MAX_ENSEMBLE"
    );
    assert!(out_power.len() >= n, "spectrum output buffer too small");

    let mut buf = [Complex32::ZERO; MAX_ENSEMBLE];
    let denom = (n as f32) - 1.0;
    for m in 0..n {
        let w = 0.5 * (1.0 - cos(TWO_PI * (m as f32) / denom));
        // The workspace FFT uses the standard e^{-j} (forward DFT) kernel, so a
        // reflector moving towards the probe (positive slow-time phase ramp)
        // lands at a positive-frequency bin — no input conjugation required.
        buf[m] = iq[m] * w;
    }
    fft(&mut buf[..n]);

    let half = n / 2;
    let mut best = 0usize;
    let mut best_p = -1.0f32;
    for i in 0..n {
        let p = buf[(i + half) % n].magnitude_sq();
        out_power[i] = p;
        if p > best_p {
            best_p = p;
            best = i;
        }
    }
    spectrum_bin_frequency(best, n, prf_hz)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRF: f32 = 5000.0;
    const F0: f32 = 5.0e6;
    const C: f32 = 1540.0;

    fn cfg() -> DopplerConfig {
        DopplerConfig {
            prf_hz: PRF,
            center_freq_hz: F0,
            sound_speed_m_s: C,
            beam_angle_rad: 0.0,
        }
    }

    /// Slow-time ensemble of a reflector moving at `velocity` m/s (positive =
    /// towards the probe) plus an optional stationary clutter component.
    fn moving_reflector<const M: usize>(velocity: f32, clutter: Complex32) -> [Complex32; M] {
        let fd = 2.0 * F0 * velocity / C;
        let dphi = TWO_PI * fd / PRF;
        let mut out = [Complex32::ZERO; M];
        for (m, slot) in out.iter_mut().enumerate() {
            *slot = Complex32::from_polar(1.0, dphi * (m as f32)) + clutter;
        }
        out
    }

    #[test]
    fn autocorrelation_velocity_positive() {
        let iq = moving_reflector::<32>(0.20, Complex32::ZERO);
        let v = velocity_from_iq(&iq, &cfg());
        assert!(
            (v - 0.20).abs() < 0.01,
            "estimated {v} m/s, expected +0.20 m/s"
        );
        assert!(v > 0.0, "velocity sign must be positive (towards probe)");
    }

    #[test]
    fn autocorrelation_velocity_negative() {
        let iq = moving_reflector::<32>(-0.35, Complex32::ZERO);
        let v = velocity_from_iq(&iq, &cfg());
        assert!(
            (v + 0.35).abs() < 0.01,
            "estimated {v} m/s, expected -0.35 m/s"
        );
        assert!(v < 0.0, "velocity sign must be negative (away from probe)");
    }

    #[test]
    fn zero_velocity_for_static_target() {
        let iq = [Complex32::new(1.0, 0.0); 16];
        let v = velocity_from_iq(&iq, &cfg());
        assert!(v.abs() < 1e-3, "static target should read ~0, got {v}");
    }

    #[test]
    fn autocorrelation_r1_phase_matches_step() {
        let iq = moving_reflector::<16>(0.10, Complex32::ZERO);
        let fd = 2.0 * F0 * 0.10 / C;
        let expected = TWO_PI * fd / PRF;
        let r1 = autocorrelation_r1(&iq);
        assert!((r1.phase() - expected).abs() < 1e-3);
        assert!((autocorrelation_r0(&iq) - 16.0).abs() < 1e-3);
    }

    #[test]
    fn clutter_dominates_without_wall_filter() {
        // 40x stationary clutter buries a 0.25 m/s flow signal.
        let iq = moving_reflector::<32>(0.25, Complex32::new(40.0, 0.0));
        let raw = velocity_from_iq(&iq, &cfg());
        assert!(
            raw.abs() < 0.05,
            "clutter should bias the raw estimate: {raw}"
        );

        let mut filtered = [Complex32::ZERO; 32];
        let mean = remove_clutter_mean(&iq, &mut filtered);
        assert!(mean.magnitude() > 30.0, "clutter mean {}", mean.magnitude());
        let v = velocity_from_iq(&filtered, &cfg());
        assert!(
            (v - 0.25).abs() < 0.02,
            "wall-filtered estimate {v}, expected 0.25"
        );
    }

    #[test]
    fn iir_wall_filter_rejects_dc() {
        let mut wf = WallFilter::new(PRF, 400.0);
        let dc = [Complex32::new(1.0, -0.5); 64];
        let mut out = [Complex32::ZERO; 64];
        assert_eq!(wf.filter_ensemble(&dc, &mut out), 64);
        // After the start-up transient the DC component is gone.
        let tail: f32 = out[32..].iter().map(|x| x.magnitude()).sum::<f32>() / 32.0;
        assert!(tail < 0.05, "DC should be rejected, residual {tail}");

        // A fast-flow signal survives the same filter.
        wf.reset();
        let flow = moving_reflector::<64>(0.40, Complex32::ZERO);
        assert_eq!(wf.filter_ensemble(&flow, &mut out), 64);
        let passed: f32 = out[32..].iter().map(|x| x.magnitude()).sum::<f32>() / 32.0;
        assert!(
            passed > 0.3,
            "flow should pass the wall filter, got {passed}"
        );
    }

    #[test]
    fn color_flow_estimate_reports_velocity_power_width() {
        let iq = moving_reflector::<32>(-0.15, Complex32::new(20.0, 5.0));
        let (v, power, width) = color_flow_estimate(&iq, &cfg());
        assert!((v + 0.15).abs() < 0.02, "velocity {v}");
        assert!(power > 10.0, "power {power}");
        assert!(
            width < 0.1,
            "coherent flow should be narrow-band, got {width}"
        );
    }

    #[test]
    fn spectral_doppler_locates_tone() {
        // Exactly bin +4 of a 32-point spectrum: 4 * 5000 / 32 = 625 Hz.
        let target_fd = 4.0 * PRF / 32.0;
        let velocity = target_fd * C / (2.0 * F0);
        let iq = moving_reflector::<32>(velocity, Complex32::ZERO);
        let mut power = [0.0f32; 32];
        let peak = spectral_doppler(&iq, PRF, &mut power);
        assert!(
            (peak - target_fd).abs() < PRF / 32.0,
            "peak {peak} Hz, expected {target_fd} Hz"
        );
        // The peak sits above the DC bin of the shifted spectrum.
        let dc = power[16];
        let peak_bin = power[20];
        assert!(peak_bin > 10.0 * dc.max(1e-9), "peak {peak_bin} vs dc {dc}");
    }

    #[test]
    fn spectral_doppler_negative_frequency() {
        let target_fd = -6.0 * PRF / 32.0;
        let velocity = target_fd * C / (2.0 * F0);
        let iq = moving_reflector::<32>(velocity, Complex32::ZERO);
        let mut power = [0.0f32; 32];
        let peak = spectral_doppler(&iq, PRF, &mut power);
        assert!(peak < 0.0, "expected a negative Doppler shift, got {peak}");
        assert!((peak - target_fd).abs() < PRF / 32.0);
    }

    #[test]
    fn spectrum_bin_mapping_is_symmetric() {
        assert!((spectrum_bin_frequency(16, 32, PRF)).abs() < 1e-6);
        assert!((spectrum_bin_frequency(0, 32, PRF) + PRF / 2.0).abs() < 1e-3);
        assert!((spectrum_bin_frequency(20, 32, PRF) - 625.0).abs() < 1e-3);
    }

    #[test]
    fn nyquist_velocity_limits() {
        let c = cfg();
        let vn = c.nyquist_velocity();
        assert!((vn - nyquist_velocity(PRF, F0, C)).abs() < 1e-6);
        assert!((vn - 1540.0 * 5000.0 / (4.0 * 5.0e6)).abs() < 1e-6);
        // A target at the Nyquist limit is exactly at the aliasing boundary.
        assert!(vn > 0.38 && vn < 0.39, "nyquist velocity {vn}");
    }

    #[test]
    fn beam_angle_correction_scales_velocity() {
        let mut c = cfg();
        c.beam_angle_rad = 1.0472; // 60 degrees -> cos = 0.5 -> doubles velocity
        let iq = moving_reflector::<32>(0.20, Complex32::ZERO);
        let v = velocity_from_iq(&iq, &c);
        assert!((v - 0.40).abs() < 0.02, "angle-corrected velocity {v}");
    }
}
