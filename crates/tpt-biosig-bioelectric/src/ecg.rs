//! ECG processing: baseline removal, bandpass, R-peak detection, HRV metrics.

use dsp::HighpassFilter;
use dsp::PeakDetector;
use math::scalar::sqrt;

/// HRV summary computed from RR intervals (seconds).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hrv {
    pub mean_rr_s: f32,
    pub sdnn_s: f32,
    pub rmssd_s: f32,
    pub pnn50_pct: f32,
}

/// ECG processor (Pan-Tompkins-style simplified pipeline).
#[derive(Clone, Copy)]
pub struct EcgProcessor {
    fs: f32,
    hp: HighpassFilter, // baseline wander removal + QRS emphasis
    peak: PeakDetector,
    r_times: [u32; 16],
    r_idx: usize,
    r_count: usize,
    sample_index: u32,
    last_rr_s: f32,
    ectopic_flag: bool,
    max_est: f32,
    threshold: f32,
    refractory_ms_cache: f32,
}

impl EcgProcessor {
    /// `fs` sample rate, `_threshold` (reserved, adaptive threshold is used),
    /// `refractory_ms`.
    pub fn new(fs: f32, _threshold: f32, refractory_ms: f32) -> Self {
        let refractory_samples = (refractory_ms / 1000.0 * fs) as u32;
        Self {
            fs,
            hp: HighpassFilter::new(fs, 0.5, 0.7),
            peak: PeakDetector::new(0.0, refractory_samples.max(1)),
            r_times: [0; 16],
            r_idx: 0,
            r_count: 0,
            sample_index: 0,
            last_rr_s: 0.0,
            ectopic_flag: false,
            max_est: 0.0,
            threshold: 0.0,
            refractory_ms_cache: refractory_ms,
        }
    }

    /// Feed one ECG sample (mV). Returns `Some(peak_index)` on each R peak.
    pub fn update(&mut self, x: f32) -> Option<u32> {
        let hp = self.hp.process(x);
        // Adaptive peak-hold threshold on the baseline-removed (QRS-emphasized)
        // signal. Pan-Tompkins would bandpass/derivative/integrate first; the
        // highpass lobe already yields a single clear peak per beat for clean
        // signals.
        if hp > self.max_est {
            self.max_est = hp;
        } else {
            self.max_est *= 0.999;
        }
        self.threshold = if self.max_est > 1e-4 {
            0.5 * self.max_est
        } else {
            0.0
        };
        self.peak.set_threshold(self.threshold);

        let t = self.sample_index;
        self.sample_index += 1;
        if let Some(p) = self.peak.update(hp, t) {
            if self.r_count >= 2 {
                let prev = self.r_times[(self.r_idx + self.r_times.len() - 1) % self.r_times.len()];
                let rr = (p.wrapping_sub(prev)) as f32 / self.fs;
                if self.last_rr_s > 0.0 {
                    let dev = (rr - self.last_rr_s).abs() / self.last_rr_s;
                    self.ectopic_flag = dev > 0.3;
                }
                self.last_rr_s = rr;
            }
            self.r_times[self.r_idx] = p;
            self.r_idx = (self.r_idx + 1) % self.r_times.len();
            if self.r_count < self.r_times.len() {
                self.r_count += 1;
            }
            Some(p)
        } else {
            None
        }
    }

    /// Instantaneous heart rate from the last RR interval (BPM).
    pub fn heart_rate_bpm(&self) -> f32 {
        if self.last_rr_s <= 0.0 {
            0.0
        } else {
            60.0 / self.last_rr_s
        }
    }

    /// True if the most recent beat was flagged as ectopic / irregular.
    pub fn ectopic_detected(&self) -> bool {
        self.ectopic_flag
    }

    /// Compute HRV metrics from detected RR intervals.
    pub fn hrv(&self) -> Hrv {
        if self.r_count < 3 {
            return Hrv::default();
        }
        let n = self.r_count;
        let mut intervals = [0.0f32; 16];
        for i in 0..n {
            let a = self.r_times[(self.r_idx + self.r_times.len() - i - 1) % self.r_times.len()];
            let b = self.r_times[(self.r_idx + self.r_times.len() - i - 2) % self.r_times.len()];
            intervals[i] = (a.wrapping_sub(b)) as f32 / self.fs;
        }
        let mut mean = 0.0;
        for i in 0..n {
            mean += intervals[i];
        }
        mean /= n as f32;
        let mut sdnn = 0.0;
        for i in 0..n {
            sdnn += (intervals[i] - mean) * (intervals[i] - mean);
        }
        sdnn = sqrt(sdnn / n as f32);
        let mut rmssd = 0.0;
        let mut nn50 = 0;
        for i in 1..n {
            let d = intervals[i] - intervals[i - 1];
            rmssd += d * d;
            if d.abs() > 0.05 {
                nn50 += 1;
            }
        }
        rmssd = sqrt(rmssd / (n as f32 - 1.0));
        Hrv {
            mean_rr_s: mean,
            sdnn_s: sdnn,
            rmssd_s: rmssd,
            pnn50_pct: 100.0 * nn50 as f32 / (n as f32 - 1.0),
        }
    }

    pub fn reset(&mut self) {
        let fs = self.fs;
        *self = Self::new(fs, 0.2, self.refractory_ms_cache);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth_ecg(fs: f32, bpm: f32, n: usize) -> Vec<f32> {
        let rr = 60.0 / bpm;
        let mut v = Vec::new();
        for i in 0..n {
            let t = i as f32 / fs;
            let phase = (t % rr) / rr;
            // QRS: a sharp R spike plus a small Q/S dip and a T wave.
            let r = (-((phase - 0.3) * (phase - 0.3)) / 0.0015).exp();
            let t_wave = 0.2 * (-((phase - 0.55) * (phase - 0.55)) / 0.004).exp();
            let _ = v.push(r + t_wave + 0.02 * math::scalar::sin(2.0 * 3.14159 * t));
        }
        v
    }

    #[test]
    fn detects_r_peaks() {
        let fs = 250.0;
        let sig = synth_ecg(fs, 75.0, 5000);
        let mut ecg = EcgProcessor::new(fs, 0.2, 200.0);
        let mut peaks = 0u32;
        for &x in &sig {
            if ecg.update(x).is_some() {
                peaks += 1;
            }
        }
        assert!(peaks >= 20 && peaks <= 30, "detected {} peaks", peaks);
        let hr = ecg.heart_rate_bpm();
        assert!((hr - 75.0).abs() < 6.0, "HR off: {}", hr);
    }

    #[test]
    fn hrv_reports() {
        let fs = 250.0;
        let sig = synth_ecg(fs, 60.0, 6000);
        let mut ecg = EcgProcessor::new(fs, 0.2, 200.0);
        for &x in &sig {
            ecg.update(x);
        }
        let h = ecg.hrv();
        assert!(h.mean_rr_s > 0.9 && h.mean_rr_s < 1.1, "mean RR: {}", h.mean_rr_s);
    }
}
