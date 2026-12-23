//! Delay-and-sum (DAS) receive beamforming for a linear ultrasound array.
//!
//! # Geometry
//!
//! The array lies along `x` at `z = 0`, centred on the origin. Element `e` of an
//! `N`-element array with pitch `p` sits at
//!
//! ```text
//! x_e = (e - (N - 1) / 2) * p
//! ```
//!
//! A focal point at polar coordinates `(r, θ)` — `θ` measured from the array
//! normal (`+z`, i.e. straight down into the tissue), positive towards `+x` —
//! is located at `(r·sin θ, r·cos θ)`.
//!
//! Transmit is modelled as originating from the array centre, so the round-trip
//! time of flight seen by element `e` is
//!
//! ```text
//! t_e(r, θ) = (r + ‖focus − x_e‖) / c
//! ```
//!
//! Delay-and-sum therefore samples each element's RF line at `t_e · f_s`,
//! weights it by the apodization window, and sums. Echoes originating from the
//! focus add coherently; everything else adds incoherently.

use dsp::hamming;
use math::scalar::{cos, sin, sqrt};

/// Apodization (aperture weighting) window applied across the elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Apodization {
    /// Uniform weighting: maximum lateral resolution, highest side lobes.
    Rectangular,
    /// Hamming weighting (`0.54 − 0.46 cos`): −43 dB side lobes, wider main lobe.
    Hamming,
}

/// Acquisition / medium parameters shared by every beamforming operation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeamformerConfig {
    /// RF sampling rate of each element channel (Hz).
    pub sample_rate_hz: f32,
    /// Speed of sound in the medium (m/s).
    pub sound_speed_m_s: f32,
    /// Centre-to-centre element spacing (m).
    pub pitch_m: f32,
    /// Aperture weighting window.
    pub apodization: Apodization,
}

impl BeamformerConfig {
    /// Convenience constructor using the soft-tissue speed of sound
    /// ([`crate::SPEED_OF_SOUND_M_S`]).
    pub const fn new(sample_rate_hz: f32, pitch_m: f32, apodization: Apodization) -> Self {
        Self {
            sample_rate_hz,
            sound_speed_m_s: crate::SPEED_OF_SOUND_M_S,
            pitch_m,
            apodization,
        }
    }
}

/// Depth sampling of a single beamformed scan line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScanLineGeometry {
    /// Range of the first focus point along the line (m).
    pub r_start_m: f32,
    /// Range increment between consecutive focus points (m).
    pub r_step_m: f32,
    /// Steering angle from the array normal (radians, positive towards `+x`).
    pub angle_rad: f32,
}

impl ScanLineGeometry {
    /// Build a scan-line geometry.
    pub const fn new(r_start_m: f32, r_step_m: f32, angle_rad: f32) -> Self {
        Self {
            r_start_m,
            r_step_m,
            angle_rad,
        }
    }

    /// Range (m) of focus point `i` on this line.
    pub fn range_at(&self, i: usize) -> f32 {
        self.r_start_m + (i as f32) * self.r_step_m
    }
}

/// Delay-and-sum beamformer for an `N`-element linear array.
///
/// `N` is a const parameter so the apodization weights live inline in the
/// struct and no allocation is ever required.
#[derive(Clone, Copy, Debug)]
pub struct Beamformer<const N: usize> {
    config: BeamformerConfig,
    weights: [f32; N],
}

impl<const N: usize> Beamformer<N> {
    /// Build a beamformer, precomputing the apodization weights.
    pub fn new(config: BeamformerConfig) -> Self {
        let mut bf = Self {
            config,
            weights: [1.0; N],
        };
        bf.set_apodization(config.apodization);
        bf
    }

    /// Number of array elements.
    pub const fn element_count(&self) -> usize {
        N
    }

    /// Current acquisition configuration.
    pub const fn config(&self) -> &BeamformerConfig {
        &self.config
    }

    /// Replace the apodization window and recompute the weights.
    pub fn set_apodization(&mut self, apodization: Apodization) {
        self.config.apodization = apodization;
        match apodization {
            Apodization::Rectangular => {
                for w in self.weights.iter_mut() {
                    *w = 1.0;
                }
            }
            Apodization::Hamming => hamming::<N>(&mut self.weights),
        }
    }

    /// Aperture weights, one per element.
    pub const fn weights(&self) -> &[f32; N] {
        &self.weights
    }

    /// Lateral position (m) of element `e`, measured from the array centre.
    pub fn element_x(&self, e: usize) -> f32 {
        ((e as f32) - ((N as f32) - 1.0) * 0.5) * self.config.pitch_m
    }

    /// Round-trip time of flight (seconds) between the transmit origin (array
    /// centre), a focus at `(range_m, angle_rad)`, and element `e`.
    pub fn focus_delay_s(&self, e: usize, range_m: f32, angle_rad: f32) -> f32 {
        self.steered_delay_s(e, range_m, sin(angle_rad), cos(angle_rad))
    }

    /// [`Self::focus_delay_s`] with the sine and cosine of the steering angle
    /// already evaluated, so that loops over one angle compute them once.
    fn steered_delay_s(&self, e: usize, range_m: f32, sin_a: f32, cos_a: f32) -> f32 {
        let fx = range_m * sin_a;
        let fz = range_m * cos_a;
        let dx = fx - self.element_x(e);
        let receive = sqrt(dx * dx + fz * fz);
        (range_m + receive) / self.config.sound_speed_m_s
    }

    /// [`Self::focus_delay_s`] expressed in (fractional) RF sample indices.
    pub fn focus_delay_samples(&self, e: usize, range_m: f32, angle_rad: f32) -> f32 {
        self.focus_delay_s(e, range_m, angle_rad) * self.config.sample_rate_hz
    }

    /// Fill `out` with the focus delays (in samples) of every element for one
    /// focal point. `out` must hold at least `N` entries.
    pub fn focus_delay_profile(&self, range_m: f32, angle_rad: f32, out: &mut [f32]) {
        let n = out.len().min(N);
        for (e, slot) in out.iter_mut().enumerate().take(n) {
            *slot = self.focus_delay_samples(e, range_m, angle_rad);
        }
    }

    /// Delay-and-sum a single focal point.
    ///
    /// `elements[e]` is the RF line recorded by element `e`; only the first `N`
    /// channels are used and short channels simply contribute zero outside their
    /// bounds. Each channel is sampled with linear interpolation at its focus
    /// delay, weighted by the apodization window, and accumulated. The result is
    /// normalised by the sum of the weights so different apodizations stay
    /// comparable in amplitude.
    pub fn delay_and_sum(&self, elements: &[&[f32]], range_m: f32, angle_rad: f32) -> f32 {
        self.steered_delay_and_sum(elements, range_m, sin(angle_rad), cos(angle_rad))
    }

    /// [`Self::delay_and_sum`] for a precomputed steering sine and cosine.
    fn steered_delay_and_sum(
        &self,
        elements: &[&[f32]],
        range_m: f32,
        sin_a: f32,
        cos_a: f32,
    ) -> f32 {
        let n = elements.len().min(N);
        let mut acc = 0.0;
        let mut wsum = 0.0;
        for (e, channel) in elements.iter().enumerate().take(n) {
            let idx = self.steered_delay_s(e, range_m, sin_a, cos_a) * self.config.sample_rate_hz;
            acc += self.weights[e] * sample_linear(channel, idx);
            wsum += self.weights[e];
        }
        if wsum > 0.0 {
            acc / wsum
        } else {
            0.0
        }
    }

    /// Beamform a full scan line, writing one focused sample per depth into
    /// `out`. Returns the number of samples written (`out.len()`).
    pub fn beamform_line(
        &self,
        elements: &[&[f32]],
        geometry: &ScanLineGeometry,
        out: &mut [f32],
    ) -> usize {
        // The steering angle is fixed along a line, so evaluate its sine and
        // cosine here and not once per element per depth.
        let sin_a = sin(geometry.angle_rad);
        let cos_a = cos(geometry.angle_rad);
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = self.steered_delay_and_sum(elements, geometry.range_at(i), sin_a, cos_a);
        }
        out.len()
    }

    /// Beamform `n_lines` scan lines spanning `[angle_start_rad, …]` in
    /// `angle_step_rad` increments into the row-major buffer `out`
    /// (`out[line * samples_per_line + depth]`).
    ///
    /// Returns the number of lines actually written, which is limited by the
    /// capacity of `out`.
    pub fn beamform_sector(
        &self,
        elements: &[&[f32]],
        r_start_m: f32,
        r_step_m: f32,
        samples_per_line: usize,
        angle_start_rad: f32,
        angle_step_rad: f32,
        n_lines: usize,
        out: &mut [f32],
    ) -> usize {
        if samples_per_line == 0 {
            return 0;
        }
        let capacity = out.len() / samples_per_line;
        let lines = n_lines.min(capacity);
        for line in 0..lines {
            let geometry = ScanLineGeometry::new(
                r_start_m,
                r_step_m,
                angle_start_rad + (line as f32) * angle_step_rad,
            );
            let base = line * samples_per_line;
            self.beamform_line(elements, &geometry, &mut out[base..base + samples_per_line]);
        }
        lines
    }
}

/// Linearly interpolate `data` at the fractional index `idx`, returning `0.0`
/// outside the buffer.
fn sample_linear(data: &[f32], idx: f32) -> f32 {
    if idx < 0.0 || data.is_empty() {
        return 0.0;
    }
    let i0 = idx as usize;
    if i0 + 1 >= data.len() {
        return if i0 < data.len() { data[i0] } else { 0.0 };
    }
    let frac = idx - (i0 as f32);
    data[i0] * (1.0 - frac) + data[i0 + 1] * frac
}

#[cfg(test)]
mod tests {
    use super::*;
    use math::scalar::{exp, TWO_PI};

    const N_ELEM: usize = 32;
    const N_RF: usize = 64;
    const FS: f32 = 4.0e6;
    const C: f32 = 1540.0;
    const PITCH: f32 = 0.5e-3;
    const F0: f32 = 1.0e6;

    fn config(apod: Apodization) -> BeamformerConfig {
        BeamformerConfig {
            sample_rate_hz: FS,
            sound_speed_m_s: C,
            pitch_m: PITCH,
            apodization: apod,
        }
    }

    /// Synthesize the RF channel data produced by a single point reflector at
    /// `(range_m, angle_rad)`: a Gaussian-windowed `F0` tone burst arriving at
    /// each element's true round-trip delay.
    fn point_reflector(
        bf: &Beamformer<N_ELEM>,
        range_m: f32,
        angle_rad: f32,
    ) -> [[f32; N_RF]; N_ELEM] {
        let mut data = [[0.0f32; N_RF]; N_ELEM];
        let sigma = 1.5f32; // pulse width in samples
        for e in 0..N_ELEM {
            let t0 = bf.focus_delay_samples(e, range_m, angle_rad);
            for n in 0..N_RF {
                let dt = (n as f32) - t0;
                let env = exp(-(dt * dt) / (2.0 * sigma * sigma));
                let phase = TWO_PI * F0 * dt / FS;
                data[e][n] = env * cos(phase);
            }
        }
        data
    }

    fn as_slices(data: &[[f32; N_RF]; N_ELEM]) -> [&[f32]; N_ELEM] {
        let mut out: [&[f32]; N_ELEM] = [&[]; N_ELEM];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = &data[i][..];
        }
        out
    }

    fn argmax_abs(v: &[f32]) -> usize {
        let mut best = 0;
        let mut best_v = -1.0f32;
        for (i, &x) in v.iter().enumerate() {
            let a = if x < 0.0 { -x } else { x };
            if a > best_v {
                best_v = a;
                best = i;
            }
        }
        best
    }

    #[test]
    fn element_positions_are_centered() {
        let bf = Beamformer::<N_ELEM>::new(config(Apodization::Rectangular));
        let first = bf.element_x(0);
        let last = bf.element_x(N_ELEM - 1);
        assert!(
            (first + last).abs() < 1e-9,
            "array not centered: {first} {last}"
        );
        assert!((last - first - (N_ELEM as f32 - 1.0) * PITCH).abs() < 1e-9);
    }

    #[test]
    fn focus_delays_are_symmetric_on_axis() {
        let bf = Beamformer::<N_ELEM>::new(config(Apodization::Rectangular));
        let r = 10.0e-3;
        for e in 0..N_ELEM / 2 {
            let a = bf.focus_delay_samples(e, r, 0.0);
            let b = bf.focus_delay_samples(N_ELEM - 1 - e, r, 0.0);
            assert!((a - b).abs() < 1e-3, "e={e}: {a} vs {b}");
        }
        // The edge element is farther from an on-axis focus than the centre one.
        let edge = bf.focus_delay_samples(0, r, 0.0);
        let centre = bf.focus_delay_samples(N_ELEM / 2, r, 0.0);
        assert!(
            edge > centre + 1.0,
            "expected aperture curvature: {edge} {centre}"
        );
    }

    #[test]
    fn apodization_weights() {
        let rect = Beamformer::<N_ELEM>::new(config(Apodization::Rectangular));
        assert!(rect.weights().iter().all(|&w| (w - 1.0).abs() < 1e-6));

        let ham = Beamformer::<N_ELEM>::new(config(Apodization::Hamming));
        assert!((ham.weights()[0] - 0.08).abs() < 1e-3);
        assert!((ham.weights()[N_ELEM - 1] - 0.08).abs() < 1e-3);
        assert!(ham.weights()[N_ELEM / 2] > 0.95);
        let sum_h: f32 = ham.weights().iter().sum();
        let sum_r: f32 = rect.weights().iter().sum();
        assert!(sum_h < sum_r);
    }

    #[test]
    fn steered_line_samples_each_channel_at_its_delay() {
        // On ramp channels `data[n] = n`, linear interpolation returns the
        // sample index itself, so the output is the mean focus delay.
        let bf = Beamformer::<N_ELEM>::new(config(Apodization::Rectangular));
        let mut data = [[0.0f32; N_RF]; N_ELEM];
        for channel in data.iter_mut() {
            for (n, v) in channel.iter_mut().enumerate() {
                *v = n as f32;
            }
        }
        let slices = as_slices(&data);
        let angle = 0.3;
        let geom = ScanLineGeometry::new(4.0e-3, 0.25e-3, angle);
        let mut line = [0.0f32; 16];
        bf.beamform_line(&slices, &geom, &mut line);

        for (i, &got) in line.iter().enumerate() {
            let r = geom.range_at(i);
            let mut want = 0.0;
            for e in 0..N_ELEM {
                let x = (e as f32 - (N_ELEM as f32 - 1.0) * 0.5) * PITCH;
                let dx = r * math::scalar::sin(angle) - x;
                let dz = r * cos(angle);
                want += (r + math::scalar::sqrt(dx * dx + dz * dz)) / C * FS;
            }
            want /= N_ELEM as f32;
            assert!((got - want).abs() < 1e-3, "depth {i}: {got} vs {want}");
            // A line and a single focal point must stay the same computation.
            assert_eq!(got, bf.delay_and_sum(&slices, r, angle), "depth {i}");
        }
    }

    #[test]
    fn das_focuses_point_reflector_at_correct_range() {
        let bf = Beamformer::<N_ELEM>::new(config(Apodization::Hamming));
        let range = 10.0e-3;
        let data = point_reflector(&bf, range, 0.0);
        let slices = as_slices(&data);

        // Scan 6 mm … 13.75 mm in 0.25 mm steps; the reflector sits at index 16.
        let geom = ScanLineGeometry::new(6.0e-3, 0.25e-3, 0.0);
        let mut line = [0.0f32; 32];
        bf.beamform_line(&slices, &geom, &mut line);

        let peak = argmax_abs(&line);
        assert!(
            (peak as i32 - 16).abs() <= 1,
            "focused peak at index {peak}, expected 16: {line:?}"
        );
        // The focus must dominate the out-of-focus depths.
        assert!(line[peak].abs() > 4.0 * line[0].abs().max(1e-6));
    }

    #[test]
    fn das_focuses_steered_reflector_at_correct_angle() {
        let bf = Beamformer::<N_ELEM>::new(config(Apodization::Hamming));
        let range = 10.0e-3;
        let true_angle = 0.20;
        let data = point_reflector(&bf, range, true_angle);
        let slices = as_slices(&data);

        // Sweep -0.3 … +0.3 rad and pick the line with the strongest response.
        let mut best_angle = 0.0f32;
        let mut best_energy = -1.0f32;
        let mut line = [0.0f32; 32];
        for k in 0..13 {
            let angle = -0.30 + 0.05 * (k as f32);
            let geom = ScanLineGeometry::new(6.0e-3, 0.25e-3, angle);
            bf.beamform_line(&slices, &geom, &mut line);
            let energy: f32 = line.iter().map(|&x| x * x).sum();
            if energy > best_energy {
                best_energy = energy;
                best_angle = angle;
            }
        }
        assert!(
            (best_angle - true_angle).abs() <= 0.06,
            "best steering angle {best_angle}, expected {true_angle}"
        );
    }

    #[test]
    fn focusing_beats_unfocused_summation() {
        let bf = Beamformer::<N_ELEM>::new(config(Apodization::Rectangular));
        let range = 10.0e-3;
        let data = point_reflector(&bf, range, 0.0);
        let slices = as_slices(&data);

        let focused = bf.delay_and_sum(&slices, range, 0.0);

        // Naive (delay-free) sum at the on-axis round-trip index.
        let idx = (2.0 * range / C * FS) as usize;
        let mut naive = 0.0;
        for ch in slices.iter() {
            naive += ch[idx];
        }
        naive /= N_ELEM as f32;

        assert!(
            focused.abs() > 3.0 * naive.abs(),
            "focused {focused} should dominate unfocused {naive}"
        );
    }

    #[test]
    fn delay_profile_matches_pointwise_delays() {
        let bf = Beamformer::<N_ELEM>::new(config(Apodization::Rectangular));
        let mut profile = [0.0f32; N_ELEM];
        bf.focus_delay_profile(8.0e-3, 0.1, &mut profile);
        for (e, &d) in profile.iter().enumerate() {
            assert!((d - bf.focus_delay_samples(e, 8.0e-3, 0.1)).abs() < 1e-6);
        }
    }

    #[test]
    fn sector_scan_fills_every_line() {
        let bf = Beamformer::<N_ELEM>::new(config(Apodization::Hamming));
        let data = point_reflector(&bf, 10.0e-3, 0.0);
        let slices = as_slices(&data);
        let mut sector = [0.0f32; 8 * 16];
        let lines = bf.beamform_sector(&slices, 6.0e-3, 0.5e-3, 16, -0.2, 0.05, 8, &mut sector);
        assert_eq!(lines, 8);
        assert!(sector.iter().any(|&v| v.abs() > 1e-3));
    }

    #[test]
    fn linear_interpolation_bounds() {
        let data = [0.0f32, 2.0, 4.0];
        assert!((sample_linear(&data, 0.5) - 1.0).abs() < 1e-6);
        assert!((sample_linear(&data, 1.25) - 2.5).abs() < 1e-6);
        assert_eq!(sample_linear(&data, -0.1), 0.0);
        assert_eq!(sample_linear(&data, 9.0), 0.0);
    }
}
