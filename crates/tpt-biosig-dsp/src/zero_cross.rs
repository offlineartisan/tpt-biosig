//! Zero-crossing detector.

/// Detects crossings of a reference level (default 0) with a configurable
/// hysteresis band to reject noise jitter.
#[derive(Clone, Copy, Debug)]
pub struct ZeroCrossingDetector {
    threshold: f32,
    prev: f32,
    armed: bool,
}

impl ZeroCrossingDetector {
    pub const fn new(hysteresis: f32) -> Self {
        Self {
            threshold: hysteresis,
            prev: 0.0,
            armed: true,
        }
    }

    /// Returns `Some(true)` on a rising crossing, `Some(false)` on a falling
    /// crossing, `None` otherwise.
    pub fn update(&mut self, value: f32) -> Option<bool> {
        let rising = self.prev <= self.threshold && value > self.threshold;
        let falling = self.prev >= -self.threshold && value < -self.threshold;
        let result = if rising {
            Some(true)
        } else if falling {
            Some(false)
        } else {
            None
        };
        if rising || falling {
            self.armed = !self.armed;
        }
        self.prev = value;
        result
    }

    pub fn reset(&mut self) {
        self.prev = 0.0;
        self.armed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_crossings() {
        let mut z = ZeroCrossingDetector::new(0.0);
        let sig = [0.0, 1.0, -1.0, 1.0, -1.0];
        let mut crossings = 0;
        for &x in &sig {
            if z.update(x).is_some() {
                crossings += 1;
            }
        }
        assert_eq!(crossings, 4);
    }
}
