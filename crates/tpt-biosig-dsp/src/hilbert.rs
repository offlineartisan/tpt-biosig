//! FFT-based Hilbert transform producing the analytic signal.

use math::complex::Complex32;
use math::fft::{fft, ifft};

/// Compute the analytic signal of `input` (length must be a power of two).
///
/// `spectrum` is scratch of length `N`; `real` and `imag` receive the original
/// (real) and quadrature (Hilbert-transformed) components respectively.
pub fn hilbert(input: &[f32], spectrum: &mut [Complex32], real: &mut [f32], imag: &mut [f32]) {
    let n = input.len();
    assert!(n.is_power_of_two() && n >= 2);
    assert_eq!(spectrum.len(), n);
    assert_eq!(real.len(), n);
    assert_eq!(imag.len(), n);

    for i in 0..n {
        spectrum[i] = Complex32::new(input[i], 0.0);
    }
    fft(spectrum);

    // Build analytic spectrum: double positive frequencies, zero negative.
    for k in 0..n {
        if k == 0 || k == n / 2 {
            // DC and Nyquist: keep as-is.
        } else if k < n / 2 {
            spectrum[k] = spectrum[k] * 2.0;
        } else {
            spectrum[k] = Complex32::ZERO;
        }
    }
    ifft(spectrum);

    for i in 0..n {
        real[i] = spectrum[i].re;
        imag[i] = spectrum[i].im;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hilbert_quadrature_phase() {
        // For sin input, Hilbert should give -cos (90 deg shift).
        let n = 16;
        let mut input = vec![0.0f32; n];
        let mut spec = vec![Complex32::ZERO; n];
        let mut real = vec![0.0f32; n];
        let mut imag = vec![0.0f32; n];
        for i in 0..n {
            input[i] = math::scalar::sin(math::scalar::TWO_PI * i as f32 / n as f32);
        }
        hilbert(&input, &mut spec, &mut real, &mut imag);
        // For an exact-bin sinusoid, the Hilbert transform is -cos (90 deg shift).
        for i in 0..n {
            let expected = -math::scalar::cos(math::scalar::TWO_PI * i as f32 / n as f32);
            assert!(
                (imag[i] - expected).abs() < 1e-2,
                "i={} got {} expected {}",
                i,
                imag[i],
                expected
            );
        }
    }
}
