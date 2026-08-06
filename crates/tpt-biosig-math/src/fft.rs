//! FFT engine — iterative radix-2 and radix-4 transforms plus inverse and a
//! real-input (half-size) transform. All in-place, no allocation.

use crate::complex::Complex32;
use crate::scalar::{cos, sin, TWO_PI};

/// Number of trailing bits -> log2, used for bit-reversal.
fn log2(n: usize) -> u32 {
    let mut k = 0;
    let mut v = n;
    while v > 1 {
        v >>= 1;
        k += 1;
    }
    k
}

/// Reverse the low `bits` bits of `x`.
fn reverse_bits(mut x: usize, bits: u32) -> usize {
    let mut r = 0;
    for _ in 0..bits {
        r = (r << 1) | (x & 1);
        x >>= 1;
    }
    r
}

/// In-place bit-reversal permutation of a complex buffer.
fn bit_reverse(buf: &mut [Complex32]) {
    let n = buf.len();
    let bits = log2(n);
    for i in 0..n {
        let j = reverse_bits(i, bits);
        if i < j {
            buf.swap(i, j);
        }
    }
}

/// Reverse the low `digits` base-4 digits of `x` (used for radix-4 ordering).
fn reverse_base4(mut x: usize, digits: u32) -> usize {
    let mut r = 0;
    for _ in 0..digits {
        r = r * 4 + (x & 3);
        x >>= 2;
    }
    r
}

/// In-place base-4 digit-reversal permutation of a complex buffer.
fn digit_reverse_base4(buf: &mut [Complex32]) {
    let n = buf.len();
    let digits = log2(n) / 2;
    for i in 0..n {
        let j = reverse_base4(i, digits);
        if i < j {
            buf.swap(i, j);
        }
    }
}

/// In-place iterative radix-2 FFT (size must be a power of two).
pub fn fft_radix2(buf: &mut [Complex32]) {
    let n = buf.len();
    assert!(
        n.is_power_of_two() && n >= 2,
        "radix-2 size must be power of two"
    );
    bit_reverse(buf);
    let mut len = 2;
    while len <= n {
        let step = TWO_PI / (len as f32);
        let half = len / 2;
        let mut k = 0;
        while k < half {
            let ang = step * (k as f32);
            let w = Complex32::new(cos(ang), -sin(ang));
            let mut i = 0;
            while i < n {
                let u = buf[i + k];
                let v = buf[i + k + half] * w;
                buf[i + k] = u + v;
                buf[i + k + half] = u - v;
                i += len;
            }
            k += 1;
        }
        len <<= 1;
    }
}

/// In-place iterative radix-4 FFT (size must be a power of four).
pub fn fft_radix4(buf: &mut [Complex32]) {
    let n = buf.len();
    assert!(
        is_power_of_4(n) && n >= 4,
        "radix-4 size must be power of four"
    );
    digit_reverse_base4(buf);
    let mut len = 4;
    while len <= n {
        let m = len / 4;
        let base = TWO_PI / (len as f32);
        let mut k = 0;
        while k < m {
            let w1 = Complex32::from_polar(1.0, -base * (k as f32));
            let w2 = Complex32::from_polar(1.0, -base * ((2 * k) as f32));
            let w3 = Complex32::from_polar(1.0, -base * ((3 * k) as f32));
            let mut i = 0;
            while i < n {
                let a = buf[i + k];
                let b = buf[i + k + m] * w1;
                let c = buf[i + k + 2 * m] * w2;
                let d = buf[i + k + 3 * m] * w3;
                let t0 = a + c;
                let t1 = a - c;
                let t2 = b + d;
                let t3 = d - b;
                let ii = Complex32::new(0.0, 1.0);
                buf[i + k] = t0 + t2;
                buf[i + k + m] = t1 + ii * t3;
                buf[i + k + 2 * m] = t0 - t2;
                buf[i + k + 3 * m] = t1 - ii * t3;
                i += len;
            }
            k += 1;
        }
        len <<= 2;
    }
}

/// Is `n` a power of four?
pub fn is_power_of_4(n: usize) -> bool {
    n.is_power_of_two() && (n.trailing_zeros() % 2 == 0)
}

/// Forward FFT dispatching to radix-4 when possible, else radix-2.
pub fn fft(buf: &mut [Complex32]) {
    if is_power_of_4(buf.len()) {
        fft_radix4(buf);
    } else {
        fft_radix2(buf);
    }
}

/// In-place inverse FFT. Restores via conjugate trick + 1/n scaling.
pub fn ifft(buf: &mut [Complex32]) {
    let n = buf.len();
    for x in buf.iter_mut() {
        *x = x.conjugate();
    }
    fft(buf);
    let scale = 1.0 / (n as f32);
    for x in buf.iter_mut() {
        *x = x.conjugate() * scale;
    }
}

/// Real-input FFT using the half-size complex trick.
///
/// `input.len()` must be a power of two (>= 4); `out` and `scratch` must each
/// have length `input.len() / 2`.
pub fn real_fft(input: &[f32], out: &mut [Complex32], scratch: &mut [Complex32]) {
    let n = input.len();
    assert!(
        n.is_power_of_two() && n >= 4,
        "real fft size must be power of two >= 4"
    );
    let h = n / 2;
    assert_eq!(out.len(), h);
    assert_eq!(scratch.len(), h);
    for k in 0..h {
        scratch[k] = Complex32::new(input[2 * k], input[2 * k + 1]);
    }
    fft(scratch);
    let ii = Complex32::new(0.0, 1.0);
    for m in 0..h {
        let zm = scratch[m];
        // Z*[-m mod h] = conj(Z[(h - m) % h]); the FFT uses the +i twiddle
        // convention, so the twiddle here is e^{+2πi m/n}.
        let zc = scratch[(h - m) % h].conjugate();
        let w = Complex32::from_polar(1.0, -TWO_PI * (m as f32) / (n as f32));
        let sum = zm + zc;
        let diff = zm - zc;
        out[m] = Complex32::new(0.5, 0.0) * (sum - ii * (w * diff));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(a: &[Complex32], b: &[Complex32], tol: f32) -> bool {
        a.len() == b.len()
            && a.iter()
                .zip(b)
                .all(|(x, y)| (x.re - y.re).abs() < tol && (x.im - y.im).abs() < tol)
    }

    #[test]
    fn radix2_roundtrip() {
        let n = 8;
        let orig: Vec<Complex32> = (0..n)
            .map(|i| Complex32::new((i as f32).sin(), 0.0))
            .collect();
        let mut buf = orig.clone();
        fft(&mut buf);
        ifft(&mut buf);
        assert!(approx_eq(&orig, &buf, 1e-4), "roundtrip failed: {:?}", buf);
    }

    #[test]
    fn radix4_roundtrip() {
        let n = 16;
        let orig: Vec<Complex32> = (0..n)
            .map(|i| Complex32::new((i as f32 * 0.3).cos(), (i as f32).sin()))
            .collect();
        let mut buf = orig.clone();
        fft_radix4(&mut buf);
        ifft(&mut buf);
        assert!(approx_eq(&orig, &buf, 1e-4));
    }

    #[test]
    fn real_fft_matches_complex() {
        let n = 16;
        let real: Vec<f32> = (0..n).map(|i| (i as f32 * 0.4).sin()).collect();
        let mut full: Vec<Complex32> = real.iter().map(|&x| Complex32::new(x, 0.0)).collect();
        fft(&mut full);
        let mut out = vec![Complex32::ZERO; n / 2];
        let mut scratch = vec![Complex32::ZERO; n / 2];
        real_fft(&real, &mut out, &mut scratch);
        assert!((out[0].re - full[0].re).abs() < 1e-3);
        assert!((out[1].re - full[1].re).abs() < 1e-3);
        assert!((out[1].im - full[1].im).abs() < 1e-3);
    }

    #[test]
    fn dispatch_uses_radix4() {
        let mut buf = vec![Complex32::ZERO; 64];
        for (i, x) in buf.iter_mut().enumerate() {
            *x = Complex32::new((i as f32).sin(), (i as f32 * 0.2).cos());
        }
        let orig = buf.clone();
        fft(&mut buf);
        ifft(&mut buf);
        assert!(approx_eq(&orig, &buf, 1e-3));
    }
}
