//! Biquad IIR filters (RBJ cookbook coefficients, bilinear transform).

use math::scalar::{cos, sin, TWO_PI};

/// A normalized biquad section: `y = b0*x + b1*x1 + b2*x2 - a1*y1 - a2*y2`
/// (coefficients already divided by `a0`).
#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    /// Build directly from normalized coefficients.
    pub fn new(b0: f32, b1: f32, b2: f32, a1: f32, a2: f32) -> Self {
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    /// Process one sample.
    pub fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }

    /// Reset internal state.
    pub fn reset(&mut self) {
        self.x1 = 0.0;
        self.x2 = 0.0;
        self.y1 = 0.0;
        self.y2 = 0.0;
    }
}

/// RBJ coefficient helper shared by the filter constructors.
fn rbj(f0: f32, q: f32, fs: f32, kind: u8) -> Biquad {
    let w0 = TWO_PI * f0 / fs;
    let cw = cos(w0);
    let sw = sin(w0);
    let alpha = sw / (2.0 * q.max(1e-4));
    let (b0, b1, b2) = match kind {
        0 => {
            // lowpass
            let t = (1.0 - cw) / 2.0;
            (t, 1.0 - cw, t)
        }
        1 => {
            // highpass
            let t = (1.0 + cw) / 2.0;
            (t, -(1.0 + cw), t)
        }
        _ => {
            // bandpass (0 dB peak gain)
            (alpha, 0.0, -alpha)
        }
    };
    let a0 = 1.0 + alpha;
    let a1 = -2.0 * cw;
    let a2 = 1.0 - alpha;
    Biquad::new(b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0)
}

/// Lowpass biquad IIR filter.
#[derive(Clone, Copy, Debug)]
pub struct LowpassFilter {
    bq: Biquad,
}

impl LowpassFilter {
    pub fn new(fs: f32, cutoff_hz: f32, q: f32) -> Self {
        Self {
            bq: rbj(cutoff_hz, q, fs, 0),
        }
    }
    pub fn process(&mut self, x: f32) -> f32 {
        self.bq.process(x)
    }
    pub fn reset(&mut self) {
        self.bq.reset();
    }
}

/// Highpass biquad IIR filter.
#[derive(Clone, Copy, Debug)]
pub struct HighpassFilter {
    bq: Biquad,
}

impl HighpassFilter {
    pub fn new(fs: f32, cutoff_hz: f32, q: f32) -> Self {
        Self {
            bq: rbj(cutoff_hz, q, fs, 1),
        }
    }
    pub fn process(&mut self, x: f32) -> f32 {
        self.bq.process(x)
    }
    pub fn reset(&mut self) {
        self.bq.reset();
    }
}

/// Bandpass biquad IIR filter.
#[derive(Clone, Copy, Debug)]
pub struct BandpassFilter {
    bq: Biquad,
}

impl BandpassFilter {
    pub fn new(fs: f32, center_hz: f32, q: f32) -> Self {
        Self {
            bq: rbj(center_hz, q, fs, 2),
        }
    }
    pub fn process(&mut self, x: f32) -> f32 {
        self.bq.process(x)
    }
    pub fn reset(&mut self) {
        self.bq.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Feed a 1 Hz sine sampled at 100 Hz through a 10 Hz lowpass; output should
    // track the input (passband). A 40 Hz sine should be heavily attenuated.
    fn sine_at(freq: f32, fs: f32, n: usize) -> heapless::Vec<f32, 1024> {
        let mut v = heapless::Vec::new();
        for i in 0..n {
            let t = i as f32 / fs;
            let _ = v.push(math::scalar::sin(TWO_PI * freq * t));
        }
        v
    }

    #[test]
    fn lowpass_passes_low_freq() {
        let mut lp = LowpassFilter::new(100.0, 10.0, 0.707);
        let sig = sine_at(1.0, 100.0, 400);
        let mut amp = 0.0f32;
        // Measure the settled peak amplitude (skip the initial transient).
        for (i, &x) in sig.iter().enumerate() {
            let y = lp.process(x);
            if i >= 200 {
                amp = amp.max(y.abs());
            }
        }
        // A 1 Hz sine in the 10 Hz passband should emerge with amplitude near 1.
        assert!(amp > 0.5, "low freq should pass, got amp {}", amp);
    }

    #[test]
    fn lowpass_attenuates_high_freq() {
        let mut lp = LowpassFilter::new(100.0, 10.0, 0.707);
        let sig = sine_at(40.0, 100.0, 400);
        let mut last = 0.0;
        for &x in &sig {
            last = lp.process(x);
        }
        assert!(
            last.abs() < 0.2,
            "high freq should be attenuated, got {}",
            last
        );
    }

    #[test]
    fn bandpass_is_selective() {
        let mut bp = BandpassFilter::new(100.0, 5.0, 1.0);
        let sig = sine_at(1.0, 100.0, 600);
        let mut amp = 0.0f32;
        for &x in &sig {
            let y = bp.process(x);
            amp = amp.max(y.abs());
        }
        assert!(
            amp < 0.3,
            "1 Hz should be rejected by 5 Hz bandpass, got {}",
            amp
        );
    }
}
