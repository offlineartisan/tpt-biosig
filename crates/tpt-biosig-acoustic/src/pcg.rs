//! Phonocardiography (PCG): heart-sound segmentation and lung-sound screening.
//!
//! # Heart sounds
//!
//! The auscultation chain is
//!
//! ```text
//! raw ──► 20–500 Hz bandpass ──► rectify + smooth (envelope) ──► adaptive
//!         (dsp::BandpassFilter)   (dsp::EnvelopeDetector)        peak picking
//!                                                                    │
//!                                          S1 / S2 classification ◄───┘
//! ```
//!
//! Segmentation exploits the asymmetry of the cardiac cycle: systole (S1 → S2)
//! is markedly shorter than diastole (S2 → S1). Given three consecutive
//! envelope peaks `p0, p1, p2`, the middle peak is S2 when the interval before
//! it is shorter than the interval after it, and S1 otherwise. When the two
//! intervals are nearly equal (fast rhythms) the classifier falls back to
//! relative energy, since S1 is normally the louder sound.
//!
//! Because classification of `p1` needs `p2`, [`PcgProcessor::update`] emits an
//! event one peak *after* the sound it describes; the reported
//! [`HeartSoundEvent::sample_index`] is always the true peak time.
//!
//! # Lung sounds
//!
//! [`LungSoundDetector`] is an explicitly **placeholder** rule-based screen. It
//! measures three cheap statistics of the >150 Hz band over a fixed analysis
//! window — RMS energy, crest factor, and zero-crossing rate — and applies the
//! textbook description of adventitious sounds: crackles are short explosive
//! transients (high crest factor), wheezes are sustained musical tones (high
//! zero-crossing rate with a sinusoid-like crest factor).

use dsp::{BandpassFilter, EnvelopeDetector, HighpassFilter};
use math::scalar::{abs, exp, sqrt, TWO_PI};

/// Default low corner of the heart-sound band (Hz).
pub const HEART_BAND_LOW_HZ: f32 = 20.0;
/// Default high corner of the heart-sound band (Hz).
pub const HEART_BAND_HIGH_HZ: f32 = 500.0;

/// Which heart sound an envelope peak was classified as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeartSound {
    /// First heart sound — mitral/tricuspid closure, start of systole.
    S1,
    /// Second heart sound — aortic/pulmonic closure, start of diastole.
    S2,
}

/// A classified heart sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeartSoundEvent {
    /// S1 or S2.
    pub kind: HeartSound,
    /// Index (in input samples) of the envelope peak.
    pub sample_index: u32,
    /// Envelope amplitude at the peak.
    pub energy: f32,
    /// Interval to the previous peak, in seconds.
    pub prev_interval_s: f32,
    /// Interval to the following peak, in seconds.
    pub next_interval_s: f32,
}

impl HeartSoundEvent {
    /// Peak time in seconds, given the sample rate the processor was built with.
    pub fn time_s(&self, fs: f32) -> f32 {
        if fs > 0.0 {
            (self.sample_index as f32) / fs
        } else {
            0.0
        }
    }
}

/// Placeholder rule-based lung-sound classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LungSoundClass {
    /// Vesicular / no adventitious sound detected (also reported when the
    /// analysis band is essentially silent).
    Normal,
    /// Discontinuous explosive transients.
    Crackle,
    /// Continuous musical (tonal) sound.
    Wheeze,
}

/// Sliding-window, rule-based lung-sound screen.
///
/// Statistics are accumulated on the >`highpass_hz` band and evaluated once per
/// analysis window; no sample buffer is retained.
#[derive(Clone, Copy, Debug)]
pub struct LungSoundDetector {
    hp: HighpassFilter,
    window: usize,
    count: usize,
    sum_sq: f32,
    peak: f32,
    crossings: u32,
    prev: f32,
    /// RMS below which the window is declared silent (and therefore `Normal`).
    pub energy_threshold: f32,
    /// Crest factor (peak / RMS) above which a window is called a crackle.
    pub crest_threshold: f32,
    /// Zero-crossing rate (crossings per sample) above which a non-impulsive
    /// window is called a wheeze.
    pub zcr_threshold: f32,
    last_class: LungSoundClass,
    last_rms: f32,
    last_crest: f32,
    last_zcr: f32,
}

impl LungSoundDetector {
    /// Build a detector analysing `window_samples` at a time, screening the
    /// band above 150 Hz.
    pub fn new(fs: f32, window_samples: usize) -> Self {
        Self::with_band(fs, window_samples, 150.0)
    }

    /// Build a detector with an explicit high-pass corner.
    pub fn with_band(fs: f32, window_samples: usize, highpass_hz: f32) -> Self {
        Self {
            hp: HighpassFilter::new(fs, highpass_hz, 0.707),
            window: window_samples.max(1),
            count: 0,
            sum_sq: 0.0,
            peak: 0.0,
            crossings: 0,
            prev: 0.0,
            energy_threshold: 0.02,
            crest_threshold: 4.0,
            zcr_threshold: 0.10,
            last_class: LungSoundClass::Normal,
            last_rms: 0.0,
            last_crest: 0.0,
            last_zcr: 0.0,
        }
    }

    /// Feed one raw sample. Returns the classification once per completed
    /// analysis window.
    pub fn update(&mut self, x: f32) -> Option<LungSoundClass> {
        let hp = self.hp.process(x);
        let a = abs(hp);
        self.sum_sq += hp * hp;
        if a > self.peak {
            self.peak = a;
        }
        if (hp >= 0.0) != (self.prev >= 0.0) {
            self.crossings += 1;
        }
        self.prev = hp;
        self.count += 1;
        if self.count < self.window {
            return None;
        }

        let n = self.count as f32;
        let rms = sqrt(self.sum_sq / n);
        let crest = if rms > 1e-9 { self.peak / rms } else { 0.0 };
        let zcr = (self.crossings as f32) / n;
        self.last_rms = rms;
        self.last_crest = crest;
        self.last_zcr = zcr;

        let class = if rms < self.energy_threshold {
            LungSoundClass::Normal
        } else if crest > self.crest_threshold {
            LungSoundClass::Crackle
        } else if zcr > self.zcr_threshold {
            LungSoundClass::Wheeze
        } else {
            LungSoundClass::Normal
        };
        self.last_class = class;

        self.count = 0;
        self.sum_sq = 0.0;
        self.peak = 0.0;
        self.crossings = 0;
        Some(class)
    }

    /// Classify a complete block in one call (window statistics are reset first).
    pub fn classify_block(&mut self, block: &[f32]) -> LungSoundClass {
        self.window = block.len().max(1);
        self.count = 0;
        self.sum_sq = 0.0;
        self.peak = 0.0;
        self.crossings = 0;
        let mut out = self.last_class;
        for &x in block {
            if let Some(c) = self.update(x) {
                out = c;
            }
        }
        out
    }

    /// Most recent classification.
    pub fn last_class(&self) -> LungSoundClass {
        self.last_class
    }

    /// Statistics of the most recent window: `(rms, crest_factor, zero_crossing_rate)`.
    pub fn last_features(&self) -> (f32, f32, f32) {
        (self.last_rms, self.last_crest, self.last_zcr)
    }

    /// Clear the filter and window state.
    pub fn reset(&mut self) {
        self.hp.reset();
        self.count = 0;
        self.sum_sq = 0.0;
        self.peak = 0.0;
        self.crossings = 0;
        self.prev = 0.0;
        self.last_class = LungSoundClass::Normal;
    }
}

/// Streaming phonocardiogram processor: heart-sound band-limiting, envelope
/// extraction, peak picking and S1/S2 segmentation, plus an embedded
/// [`LungSoundDetector`].
#[derive(Clone, Copy, Debug)]
pub struct PcgProcessor {
    fs: f32,
    bandpass: BandpassFilter,
    envelope: EnvelopeDetector,
    lung: LungSoundDetector,

    // Latest intermediate values (exposed for diagnostics / plotting).
    last_filtered: f32,
    last_envelope: f32,

    // Adaptive peak-hold threshold.
    peak_hold: f32,
    threshold_ratio: f32,
    decay: f32,

    // Episode tracker: one peak per contiguous above-threshold excursion.
    above: bool,
    episode_max: f32,
    episode_idx: u32,
    refractory: u32,
    last_peak_index: u32,
    sample_index: u32,

    // Three-peak sliding history used for S1/S2 classification.
    hist_idx: [u32; 3],
    hist_energy: [f32; 3],
    hist_len: usize,

    // Rhythm state.
    last_s1_index: u32,
    last_s1_interval_s: f32,
    s1_count: u32,
    s2_count: u32,
}

impl PcgProcessor {
    /// Build a processor for sample rate `fs` using the default 20–500 Hz
    /// heart-sound band.
    pub fn new(fs: f32) -> Self {
        Self::with_band(fs, HEART_BAND_LOW_HZ, HEART_BAND_HIGH_HZ)
    }

    /// Build a processor with an explicit heart-sound passband.
    ///
    /// The band is realised by a single biquad bandpass centred on the
    /// geometric mean of the corners with `Q = f_center / bandwidth`; corners
    /// above Nyquist are clamped.
    pub fn with_band(fs: f32, low_hz: f32, high_hz: f32) -> Self {
        let nyquist = fs * 0.5;
        let low = low_hz.max(0.1);
        let high = high_hz.min(nyquist * 0.95).max(low * 1.5);
        let center = sqrt(low * high);
        let q = (center / (high - low)).max(0.05);

        // Envelope smoothing: one-pole low pass at ~10 Hz, which resolves the
        // 50–120 ms heart-sound bursts while suppressing the carrier.
        let smoothing = (1.0 - exp(-TWO_PI * 10.0 / fs)).clamp(1e-4, 1.0);

        Self {
            fs,
            bandpass: BandpassFilter::new(fs, center, q),
            envelope: EnvelopeDetector::new(smoothing),
            lung: LungSoundDetector::new(fs, (fs * 0.128) as usize),
            last_filtered: 0.0,
            last_envelope: 0.0,
            peak_hold: 0.0,
            threshold_ratio: 0.35,
            decay: 1.0 - 1.0 / (fs * 2.0).max(1.0),
            above: false,
            episode_max: 0.0,
            episode_idx: 0,
            refractory: (fs * 0.15) as u32,
            last_peak_index: 0,
            sample_index: 0,
            hist_idx: [0; 3],
            hist_energy: [0.0; 3],
            hist_len: 0,
            last_s1_index: 0,
            last_s1_interval_s: 0.0,
            s1_count: 0,
            s2_count: 0,
        }
    }

    /// Sample rate the processor was configured with.
    pub fn sample_rate(&self) -> f32 {
        self.fs
    }

    /// Bandpassed sample from the last [`Self::update`].
    pub fn filtered(&self) -> f32 {
        self.last_filtered
    }

    /// Envelope value from the last [`Self::update`].
    pub fn envelope(&self) -> f32 {
        self.last_envelope
    }

    /// Current adaptive detection threshold on the envelope.
    pub fn threshold(&self) -> f32 {
        self.peak_hold * self.threshold_ratio
    }

    /// Most recent lung-sound classification.
    pub fn lung_class(&self) -> LungSoundClass {
        self.lung.last_class()
    }

    /// Mutable access to the embedded lung-sound detector (to tune thresholds).
    pub fn lung_detector_mut(&mut self) -> &mut LungSoundDetector {
        &mut self.lung
    }

    /// Heart rate in beats per minute from the most recent S1→S1 interval, or
    /// `0.0` before two S1 sounds have been seen.
    pub fn heart_rate_bpm(&self) -> f32 {
        if self.last_s1_interval_s <= 0.0 {
            0.0
        } else {
            60.0 / self.last_s1_interval_s
        }
    }

    /// Number of S1 and S2 sounds classified so far.
    pub fn counts(&self) -> (u32, u32) {
        (self.s1_count, self.s2_count)
    }

    /// Feed one raw PCG sample.
    ///
    /// Returns a classified [`HeartSoundEvent`] whenever the *previous* envelope
    /// peak becomes classifiable — that is, one peak after the sound occurred.
    pub fn update(&mut self, x: f32) -> Option<HeartSoundEvent> {
        self.lung.update(x);

        let filtered = self.bandpass.process(x);
        self.last_filtered = filtered;
        let env = self.envelope.process(filtered);
        self.last_envelope = env;

        // Adaptive peak-hold threshold with slow decay.
        if env > self.peak_hold {
            self.peak_hold = env;
        } else {
            self.peak_hold *= self.decay;
        }
        let threshold = self.threshold();

        let t = self.sample_index;
        self.sample_index = self.sample_index.wrapping_add(1);

        if threshold > 1e-9 && env > threshold {
            if !self.above || env > self.episode_max {
                self.episode_max = env;
                self.episode_idx = t;
            }
            self.above = true;
            return None;
        }
        if !self.above {
            return None;
        }

        // Episode just ended — commit its maximum as a peak.
        self.above = false;
        let peak_idx = self.episode_idx;
        let peak_energy = self.episode_max;
        self.episode_max = 0.0;
        if self.hist_len > 0 && peak_idx.wrapping_sub(self.last_peak_index) < self.refractory {
            return None;
        }
        self.last_peak_index = peak_idx;
        self.push_peak(peak_idx, peak_energy);
        self.classify_middle()
    }

    /// Push a confirmed peak into the three-slot history.
    fn push_peak(&mut self, index: u32, energy: f32) {
        if self.hist_len < 3 {
            self.hist_idx[self.hist_len] = index;
            self.hist_energy[self.hist_len] = energy;
            self.hist_len += 1;
        } else {
            self.hist_idx[0] = self.hist_idx[1];
            self.hist_idx[1] = self.hist_idx[2];
            self.hist_idx[2] = index;
            self.hist_energy[0] = self.hist_energy[1];
            self.hist_energy[1] = self.hist_energy[2];
            self.hist_energy[2] = energy;
        }
    }

    /// Classify the middle peak of the history once three peaks are known.
    fn classify_middle(&mut self) -> Option<HeartSoundEvent> {
        if self.hist_len < 3 {
            return None;
        }
        let before = (self.hist_idx[1].wrapping_sub(self.hist_idx[0])) as f32 / self.fs;
        let after = (self.hist_idx[2].wrapping_sub(self.hist_idx[1])) as f32 / self.fs;
        if before <= 0.0 || after <= 0.0 {
            return None;
        }

        // Systole (S1 -> S2) is shorter than diastole (S2 -> S1). When the two
        // intervals are within 15 % of each other the rhythm is too fast to
        // separate that way, so fall back on relative loudness (S1 is louder).
        let ratio = before / after;
        let kind = if ratio < 0.85 {
            HeartSound::S2
        } else if ratio > 1.18 {
            HeartSound::S1
        } else if self.hist_energy[1] >= self.hist_energy[0] {
            HeartSound::S1
        } else {
            HeartSound::S2
        };

        let index = self.hist_idx[1];
        match kind {
            HeartSound::S1 => {
                if self.s1_count > 0 {
                    self.last_s1_interval_s =
                        (index.wrapping_sub(self.last_s1_index)) as f32 / self.fs;
                }
                self.last_s1_index = index;
                self.s1_count += 1;
            }
            HeartSound::S2 => self.s2_count += 1,
        }

        Some(HeartSoundEvent {
            kind,
            sample_index: index,
            energy: self.hist_energy[1],
            prev_interval_s: before,
            next_interval_s: after,
        })
    }

    /// Reset every filter and detector to its initial state.
    pub fn reset(&mut self) {
        self.bandpass.reset();
        self.envelope.reset();
        self.lung.reset();
        self.last_filtered = 0.0;
        self.last_envelope = 0.0;
        self.peak_hold = 0.0;
        self.above = false;
        self.episode_max = 0.0;
        self.episode_idx = 0;
        self.last_peak_index = 0;
        self.sample_index = 0;
        self.hist_len = 0;
        self.last_s1_index = 0;
        self.last_s1_interval_s = 0.0;
        self.s1_count = 0;
        self.s2_count = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use math::scalar::sin;
    use std::vec::Vec;

    const FS: f32 = 1000.0;
    const CYCLE_S: f32 = 0.8;
    const S1_OFFSET_S: f32 = 0.0;
    const S2_OFFSET_S: f32 = 0.30;

    /// Gaussian-windowed tone burst.
    fn burst(t: f32, center: f32, sigma: f32, freq: f32, amp: f32) -> f32 {
        let dt = t - center;
        amp * exp(-(dt * dt) / (2.0 * sigma * sigma)) * sin(TWO_PI * freq * dt)
    }

    /// Synthetic PCG: `cycles` beats of S1 (50 Hz, loud) + S2 (100 Hz, softer).
    fn synth_pcg(cycles: usize) -> Vec<f32> {
        let n = (CYCLE_S * cycles as f32 * FS) as usize;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f32 / FS;
            let mut v = 0.0;
            for c in 0..cycles {
                let base = c as f32 * CYCLE_S;
                v += burst(t, base + S1_OFFSET_S, 0.020, 50.0, 1.0);
                v += burst(t, base + S2_OFFSET_S, 0.015, 100.0, 0.55);
            }
            // A little baseline wander that the bandpass must reject.
            v += 0.05 * sin(TWO_PI * 2.0 * t);
            out.push(v);
        }
        out
    }

    #[test]
    fn segments_s1_and_s2_at_expected_times() {
        let sig = synth_pcg(6);
        let mut pcg = PcgProcessor::new(FS);
        let mut events: Vec<HeartSoundEvent> = Vec::new();
        for &x in &sig {
            if let Some(e) = pcg.update(x) {
                events.push(e);
            }
        }

        assert!(
            events.len() >= 6,
            "expected at least 6 classified sounds, got {}",
            events.len()
        );

        // Both classes must be present.
        let (s1s, s2s) = pcg.counts();
        assert!(s1s >= 3, "expected >= 3 S1 sounds, got {s1s}");
        assert!(s2s >= 3, "expected >= 3 S2 sounds, got {s2s}");

        // Classes must alternate S1, S2, S1, S2, ...
        for w in events.windows(2) {
            assert_ne!(
                w[0].kind, w[1].kind,
                "heart sounds must alternate: {:?}",
                events
            );
        }

        // Every S1 lands near a cycle boundary, every S2 near +300 ms, allowing
        // for the group delay of the bandpass + envelope smoothing.
        const TOL_S: f32 = 0.07;
        for e in &events {
            let t = e.time_s(FS);
            let phase = t - CYCLE_S * ((t / CYCLE_S) as i32 as f32);
            let expected = match e.kind {
                HeartSound::S1 => S1_OFFSET_S,
                HeartSound::S2 => S2_OFFSET_S,
            };
            let err = abs(phase - expected).min(abs(phase - expected - CYCLE_S));
            assert!(
                err < TOL_S,
                "{:?} at t={t:.3}s (phase {phase:.3}s) is not near {expected:.3}s",
                e.kind
            );
        }
    }

    #[test]
    fn systole_is_shorter_than_diastole() {
        let sig = synth_pcg(6);
        let mut pcg = PcgProcessor::new(FS);
        let mut events: Vec<HeartSoundEvent> = Vec::new();
        for &x in &sig {
            if let Some(e) = pcg.update(x) {
                events.push(e);
            }
        }
        for e in &events {
            match e.kind {
                // For an S2 the preceding interval is systole (short).
                HeartSound::S2 => assert!(
                    e.prev_interval_s < e.next_interval_s,
                    "S2 at {} has systole {} >= diastole {}",
                    e.sample_index,
                    e.prev_interval_s,
                    e.next_interval_s
                ),
                // For an S1 the following interval is systole.
                HeartSound::S1 => assert!(
                    e.next_interval_s < e.prev_interval_s,
                    "S1 at {} has systole {} >= diastole {}",
                    e.sample_index,
                    e.next_interval_s,
                    e.prev_interval_s
                ),
            }
        }
    }

    #[test]
    fn heart_rate_matches_synthetic_rhythm() {
        let sig = synth_pcg(8);
        let mut pcg = PcgProcessor::new(FS);
        for &x in &sig {
            pcg.update(x);
        }
        let bpm = pcg.heart_rate_bpm();
        let expected = 60.0 / CYCLE_S; // 75 bpm
        assert!(
            (bpm - expected).abs() < 5.0,
            "heart rate {bpm} bpm, expected ~{expected}"
        );
    }

    #[test]
    fn bandpass_rejects_baseline_wander() {
        // Steady-state gain at 2 Hz (drift) versus 100 Hz (heart-sound band).
        let settled_amplitude = |freq: f32| {
            let mut pcg = PcgProcessor::new(FS);
            let mut amp = 0.0f32;
            for i in 0..4000 {
                let t = i as f32 / FS;
                pcg.update(sin(TWO_PI * freq * t));
                if i > 2000 {
                    amp = amp.max(abs(pcg.filtered()));
                }
            }
            amp
        };
        let drift = settled_amplitude(2.0);
        let inband = settled_amplitude(100.0);
        assert!(inband > 0.7, "100 Hz should pass the band, got {inband}");
        assert!(drift < 0.2, "2 Hz drift should be rejected, got {drift}");
        assert!(
            drift < 0.2 * inband,
            "expected >14 dB of drift rejection: {drift} vs {inband}"
        );
    }

    #[test]
    fn quiet_input_produces_no_events() {
        for level in [0.0f32, 1.0] {
            let mut pcg = PcgProcessor::new(FS);
            let mut events = 0;
            for _ in 0..4000 {
                if pcg.update(level).is_some() {
                    events += 1;
                }
            }
            assert_eq!(events, 0, "constant input {level} must not be segmented");
        }
    }

    #[test]
    fn reset_clears_state() {
        let sig = synth_pcg(4);
        let mut pcg = PcgProcessor::new(FS);
        for &x in &sig {
            pcg.update(x);
        }
        assert!(pcg.counts().0 > 0);
        pcg.reset();
        assert_eq!(pcg.counts(), (0, 0));
        assert_eq!(pcg.envelope(), 0.0);
        assert_eq!(pcg.heart_rate_bpm(), 0.0);
    }

    #[test]
    fn lung_detector_flags_wheeze() {
        let fs = 2000.0;
        let mut det = LungSoundDetector::new(fs, 256);
        let block: Vec<f32> = (0..256)
            .map(|i| sin(TWO_PI * 400.0 * i as f32 / fs))
            .collect();
        assert_eq!(det.classify_block(&block), LungSoundClass::Wheeze);
        let (rms, crest, zcr) = det.last_features();
        assert!(rms > 0.5, "rms {rms}");
        assert!(
            crest < 2.0,
            "a tone should have a low crest factor: {crest}"
        );
        assert!(zcr > 0.3, "zcr {zcr}");
    }

    #[test]
    fn lung_detector_flags_crackle() {
        let fs = 2000.0;
        let mut det = LungSoundDetector::new(fs, 256);
        let mut block = [0.0f32; 256];
        for &i in &[40usize, 120, 200] {
            block[i] = 1.0;
            block[i + 1] = -0.8;
        }
        assert_eq!(det.classify_block(&block), LungSoundClass::Crackle);
        let (_, crest, _) = det.last_features();
        assert!(crest > 4.0, "impulsive crest factor {crest}");
    }

    #[test]
    fn lung_detector_reports_normal_for_low_band_breath() {
        // 40 Hz "breath" energy sits below the 150 Hz screening band. The first
        // window still contains the high-pass start-up transient, so evaluate
        // the settled second window.
        let fs = 2000.0;
        let mut det = LungSoundDetector::new(fs, 256);
        let mut last = LungSoundClass::Normal;
        for i in 0..512 {
            if let Some(c) = det.update(0.8 * sin(TWO_PI * 40.0 * i as f32 / fs)) {
                last = c;
            }
        }
        assert_eq!(last, LungSoundClass::Normal);
    }

    #[test]
    fn lung_detector_streams_one_class_per_window() {
        let fs = 2000.0;
        let mut det = LungSoundDetector::new(fs, 64);
        let mut windows = 0;
        for i in 0..256 {
            if det.update(sin(TWO_PI * 500.0 * i as f32 / fs)).is_some() {
                windows += 1;
            }
        }
        assert_eq!(windows, 4);
        assert_eq!(det.last_class(), LungSoundClass::Wheeze);
    }

    #[test]
    fn processor_exposes_lung_class() {
        let mut pcg = PcgProcessor::new(FS);
        for i in 0..512 {
            pcg.update(sin(TWO_PI * 300.0 * i as f32 / FS));
        }
        assert_eq!(pcg.lung_class(), LungSoundClass::Wheeze);
        pcg.lung_detector_mut().crest_threshold = 1.0;
        assert!(pcg.lung_detector_mut().crest_threshold > 0.0);
    }
}
