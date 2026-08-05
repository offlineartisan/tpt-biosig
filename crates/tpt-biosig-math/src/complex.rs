//! Complex32 — single-precision complex number used across IQ (ultrasound) and
//! impedance analysis. Implemented without `libm`.

use core::ops::{Add, Div, Mul, Neg, Sub};

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

/// A single-precision complex number.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Complex32 {
    pub re: f32,
    pub im: f32,
}

impl Complex32 {
    pub const fn new(re: f32, im: f32) -> Self {
        Self { re, im }
    }

    pub const ZERO: Complex32 = Complex32 { re: 0.0, im: 0.0 };
    pub const ONE: Complex32 = Complex32 { re: 1.0, im: 0.0 };
    pub const I: Complex32 = Complex32 { re: 0.0, im: 1.0 };

    #[inline]
    pub fn conjugate(self) -> Self {
        Self {
            re: self.re,
            im: -self.im,
        }
    }

    #[inline]
    pub fn magnitude_sq(self) -> f32 {
        self.re * self.re + self.im * self.im
    }

    #[inline]
    pub fn magnitude(self) -> f32 {
        crate::scalar::sqrt(self.magnitude_sq())
    }

    /// Phase (argument) in radians.
    #[inline]
    pub fn phase(self) -> f32 {
        crate::scalar::atan2(self.im, self.re)
    }

    /// Convert from polar coordinates.
    pub fn from_polar(mag: f32, phase: f32) -> Self {
        Self {
            re: mag * crate::scalar::cos(phase),
            im: mag * crate::scalar::sin(phase),
        }
    }

    /// Return `(magnitude, phase)` polar representation.
    pub fn to_polar(self) -> (f32, f32) {
        (self.magnitude(), self.phase())
    }
}

impl Add for Complex32 {
    type Output = Self;
    #[inline]
    fn add(self, o: Self) -> Self {
        Self::new(self.re + o.re, self.im + o.im)
    }
}

impl Sub for Complex32 {
    type Output = Self;
    #[inline]
    fn sub(self, o: Self) -> Self {
        Self::new(self.re - o.re, self.im - o.im)
    }
}

impl Mul for Complex32 {
    type Output = Self;
    #[inline]
    fn mul(self, o: Self) -> Self {
        Self::new(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }
}

impl Div for Complex32 {
    type Output = Self;
    #[inline]
    fn div(self, o: Self) -> Self {
        let denom = o.magnitude_sq();
        Self::new(
            (self.re * o.re + self.im * o.im) / denom,
            (self.im * o.re - self.re * o.im) / denom,
        )
    }
}

impl Neg for Complex32 {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self::new(-self.re, -self.im)
    }
}

impl Mul<f32> for Complex32 {
    type Output = Self;
    #[inline]
    fn mul(self, s: f32) -> Self {
        Self::new(self.re * s, self.im * s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polar_roundtrip() {
        let c = Complex32::from_polar(2.0, 0.5);
        let (mag, phase) = c.to_polar();
        assert!((mag - 2.0).abs() < 1e-4);
        assert!((phase - 0.5).abs() < 1e-4);
    }

    #[test]
    fn mul_matches_algebraic() {
        let a = Complex32::new(1.0, 2.0);
        let b = Complex32::new(3.0, 4.0);
        let p = a * b;
        assert!((p.re - (-5.0)).abs() < 1e-5);
        assert!((p.im - 10.0).abs() < 1e-5);
    }

    #[test]
    fn div_matches() {
        let a = Complex32::new(1.0, 2.0);
        let b = Complex32::new(3.0, 4.0);
        let q = a / b;
        let expected = a * b.conjugate() * (1.0 / b.magnitude_sq());
        assert!((q.re - expected.re).abs() < 1e-5);
        assert!((q.im - expected.im).abs() < 1e-5);
    }
}
