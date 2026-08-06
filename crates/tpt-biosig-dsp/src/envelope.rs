//! Envelope detector: full-wave rectify + low-pass (one-pole IIR).

/// Extracts the amplitude envelope of a signal by rectifying then smoothing.
#[derive(Clone, Copy, Debug)]
pub struct EnvelopeDetector {
    alpha: f32,
    state: f32,
}

impl EnvelopeDetector {
    /// `smoothing` in (0, 1); larger = slower, smoother envelope.
    pub const fn new(smoothing: f32) -> Self {
        Self {
            alpha: smoothing,
            state: 0.0,
        }
    }

    pub fn process(&mut self, x: f32) -> f32 {
        let rect = if x < 0.0 { -x } else { x };
        // One-pole low-pass on the rectified signal.
        self.state = self.alpha * rect + (1.0 - self.alpha) * self.state;
        self.state
    }

    pub fn reset(&mut self) {
        self.state = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_tracks_amplitude() {
        let mut e = EnvelopeDetector::new(0.1);
        let mut env = 0.0;
        for i in 0..400 {
            let x = 2.0 * math::scalar::sin(i as f32 * 0.2);
            env = e.process(x);
        }
        assert!(
            env > 1.2 && env < 2.2,
            "envelope should track ~2.0, got {}",
            env
        );
    }
}
