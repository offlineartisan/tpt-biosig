//! EMG processing: envelope detection, threshold activation, and force estimation.

use dsp::envelope::EnvelopeDetector;

/// EMG processor producing an activation flag and a calibrated force estimate.
#[derive(Clone, Copy, Debug)]
pub struct EmgProcessor {
    env: EnvelopeDetector,
    activation_threshold: f32,
    gain: f32,
    offset: f32,
    active: bool,
    last_env: f32,
}

impl EmgProcessor {
    /// `smoothing` (0..1) for the envelope, `activation_threshold`, and a linear
    /// force calibration `force = gain * envelope + offset`.
    pub const fn new(smoothing: f32, activation_threshold: f32, gain: f32, offset: f32) -> Self {
        Self {
            env: EnvelopeDetector::new(smoothing),
            activation_threshold,
            gain,
            offset,
            active: false,
            last_env: 0.0,
        }
    }

    /// Feed one (raw) EMG sample. Returns the activation state.
    pub fn update(&mut self, x: f32) -> bool {
        let e = self.env.process(x);
        self.last_env = e;
        self.active = e >= self.activation_threshold;
        self.active
    }

    /// Current envelope magnitude.
    pub fn envelope(&self) -> f32 {
        self.last_env
    }

    /// Estimated force from the latest envelope (only meaningful while active).
    pub fn force(&self) -> f32 {
        self.gain * self.last_env + self.offset
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn reset(&mut self) {
        self.env.reset();
        self.active = false;
        self.last_env = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_and_force() {
        let mut emg = EmgProcessor::new(0.2, 0.5, 10.0, 0.0);
        // Below threshold -> inactive, low force.
        emg.update(0.1);
        assert!(!emg.is_active());
        // Strong sustained contraction -> active, force tracks envelope.
        for _ in 0..50 {
            emg.update(1.0);
        }
        assert!(emg.is_active());
        assert!(emg.force() > 0.0);
    }
}
