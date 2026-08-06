//! Window functions for spectral analysis (fixed-size array output).

use math::scalar::cos;
use math::scalar::PI;

/// Fill `out` with a Hann window.
pub fn hann<const N: usize>(out: &mut [f32; N]) {
    if N == 1 {
        out[0] = 1.0;
        return;
    }
    for i in 0..N {
        out[i] = 0.5 * (1.0 - cos(2.0 * PI * i as f32 / (N as f32 - 1.0)));
    }
}

/// Fill `out` with a Hamming window.
pub fn hamming<const N: usize>(out: &mut [f32; N]) {
    if N == 1 {
        out[0] = 1.0;
        return;
    }
    for i in 0..N {
        out[i] = 0.54 - 0.46 * cos(2.0 * PI * i as f32 / (N as f32 - 1.0));
    }
}

/// Fill `out` with a Blackman window.
pub fn blackman<const N: usize>(out: &mut [f32; N]) {
    if N == 1 {
        out[0] = 1.0;
        return;
    }
    let nn = N as f32 - 1.0;
    for i in 0..N {
        let t = i as f32 / nn;
        out[i] = 0.42 - 0.5 * cos(2.0 * PI * t) + 0.08 * cos(4.0 * PI * t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hann_endpoints_zero() {
        let mut w = [0.0f32; 8];
        hann(&mut w);
        assert!((w[0]).abs() < 1e-6);
        assert!((w[7]).abs() < 1e-6);
        assert!(w[4] > 0.9);
    }

    #[test]
    fn windows_sum_positive() {
        let mut w = [0.0f32; 16];
        hamming(&mut w);
        let s: f32 = w.iter().sum();
        assert!(s > 0.0);
        blackman(&mut w);
        let s2: f32 = w.iter().sum();
        assert!(s2 > 0.0);
    }
}
