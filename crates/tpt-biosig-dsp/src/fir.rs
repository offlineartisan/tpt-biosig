//! Generic FIR filter with a fixed-size coefficient array (ring-buffer state).

/// FIR filter over `N` taps. Coefficients are applied in direct form.
#[derive(Clone, Copy, Debug)]
pub struct FirFilter<const N: usize> {
    coeffs: [f32; N],
    buf: [f32; N],
    idx: usize, // points at the most-recently-written sample
}

impl<const N: usize> FirFilter<N> {
    /// Create from coefficients (index 0 = most recent sample).
    pub const fn new(coeffs: [f32; N]) -> Self {
        Self {
            coeffs,
            buf: [0.0; N],
            idx: 0,
        }
    }

    /// Process a single sample.
    pub fn process(&mut self, x: f32) -> f32 {
        self.idx = (self.idx + N - 1) % N;
        self.buf[self.idx] = x;
        let mut y = 0.0;
        for i in 0..N {
            let tap = (self.idx + i) % N;
            y += self.coeffs[i] * self.buf[tap];
        }
        y
    }

    /// Reset state to zero.
    pub fn reset(&mut self) {
        self.buf = [0.0; N];
        self.idx = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fir_moving_average_like() {
        // 4-tap boxcar approximates a moving average.
        let mut f = FirFilter::<4>::new([0.25, 0.25, 0.25, 0.25]);
        let mut out = 0.0;
        for i in 1..=8 {
            out = f.process(i as f32);
        }
        // Last 4 inputs: 5,6,7,8 -> mean = 6.5
        assert!((out - 6.5).abs() < 1e-5, "got {}", out);
    }

    #[test]
    fn fir_delay_line() {
        let mut f = FirFilter::<3>::new([0.0, 0.0, 1.0]); // pure 2-sample delay
        assert_eq!(f.process(1.0), 0.0);
        assert_eq!(f.process(2.0), 0.0);
        assert_eq!(f.process(3.0), 1.0);
    }
}
