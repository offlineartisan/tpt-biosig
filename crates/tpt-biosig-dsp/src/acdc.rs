//! AC/DC component separator via a sliding mean.

use crate::moving_average::MovingAverage;

/// Splits a signal into its DC (slow baseline) and AC (fast fluctuation)
/// components. `dc()` follows the sliding mean; `process()` returns the AC
/// component `x - mean`.
#[derive(Clone, Copy, Debug)]
pub struct AcDcSeparator<const N: usize> {
    ma: MovingAverage<N>,
    last_dc: f32,
}

impl<const N: usize> AcDcSeparator<N> {
    pub const fn new() -> Self {
        Self {
            ma: MovingAverage::new(),
            last_dc: 0.0,
        }
    }

    /// Returns the AC component and the updated DC estimate `(ac, dc)`.
    pub fn process(&mut self, x: f32) -> (f32, f32) {
        let dc = self.ma.process(x);
        self.last_dc = dc;
        let ac = x - dc;
        (ac, dc)
    }

    /// Current DC estimate (last computed baseline).
    pub fn dc(&self) -> f32 {
        self.last_dc
    }

    pub fn reset(&mut self) {
        self.ma.reset();
        self.last_dc = 0.0;
    }
}

impl<const N: usize> Default for AcDcSeparator<N> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separates_dc_ac() {
        let mut s = AcDcSeparator::<8>::new();
        // DC = 5, AC = small sine.
        let mut last_dc = 0.0;
        for i in 0..32 {
            let x = 5.0 + 0.1 * math::scalar::sin(i as f32 * 0.5);
            let (ac, dc) = s.process(x);
            last_dc = dc;
            assert!(ac.abs() <= 0.2);
        }
        assert!((last_dc - 5.0).abs() < 0.5);
    }
}
