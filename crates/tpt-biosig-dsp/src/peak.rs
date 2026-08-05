//! Peak detection with a threshold and refractory period.

/// Detects local maxima above `threshold` separated by at least `refractory`
/// samples. The detector tracks recent samples to confirm a peak only after the
/// signal has fallen back below the threshold.
#[derive(Clone, Copy, Debug)]
pub struct PeakDetector {
    threshold: f32,
    refractory: u32,
    last_peak_time: i64,
    prev: f32,
    rising: bool,
}

impl PeakDetector {
    pub const fn new(threshold: f32, refractory_samples: u32) -> Self {
        Self {
            threshold,
            refractory: refractory_samples,
            last_peak_time: -1_000_000,
            prev: 0.0,
            rising: false,
        }
    }

    /// Feed a sample at time `t` (monotonic, in samples). Returns `Some(t)` when
    /// a peak is confirmed, else `None`.
    pub fn update(&mut self, value: f32, t: u32) -> Option<u32> {
        let peak = if value > self.prev && value > self.threshold {
            // candidate rising peak
            self.rising = true;
            None
        } else if self.rising && value < self.prev {
            // just passed a local maximum at t-1
            if (t as i64 - 1) - self.last_peak_time >= self.refractory as i64 {
                self.last_peak_time = (t as i64) - 1;
                self.rising = false;
                Some((t as i64 - 1) as u32)
            } else {
                self.rising = false;
                None
            }
        } else {
            None
        };
        self.prev = value;
        peak
    }

    pub fn reset(&mut self) {
        self.last_peak_time = -1_000_000;
        self.prev = 0.0;
        self.rising = false;
    }

    /// Update the detection threshold at runtime (used for adaptive gating).
    pub fn set_threshold(&mut self, threshold: f32) {
        self.threshold = threshold;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_peaks() {
        let mut pd = PeakDetector::new(0.5, 3);
        // Two distinct peaks separated by >= refractory (3) samples: at idx 1 and 4.
        let sig = [0.0, 0.8, 0.3, 0.1, 0.9, 0.2, 0.1];
        let mut peaks = heapless::Vec::<u32, 8>::new();
        for (t, &x) in sig.iter().enumerate() {
            if let Some(p) = pd.update(x, t as u32) {
                let _ = peaks.push(p);
            }
        }
        // Peaks at index 1 and 4.
        assert_eq!(peaks.len(), 2);
        assert_eq!(peaks[0], 1);
        assert_eq!(peaks[1], 4);
    }

    #[test]
    fn refractory_blocks_close_peaks() {
        let mut pd = PeakDetector::new(0.5, 10);
        let sig = [0.0, 0.9, 0.2, 0.9, 0.1];
        let mut count = 0;
        for (t, &x) in sig.iter().enumerate() {
            if pd.update(x, t as u32).is_some() {
                count += 1;
            }
        }
        assert_eq!(count, 1);
    }
}
