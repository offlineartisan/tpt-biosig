//! Fixed-size, stack-allocated linear algebra via const generics.
//!
//! `Matrix<T, N, M>` is an `N`-row by `M`-column matrix stored as
//! `[[T; M]; N]`. Arithmetic helpers are provided for `f32`; the generic
//! container itself carries no `std` requirements.

use core::ops::{Add, Mul, Neg, Sub};

/// Fixed-size `N x M` matrix.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix<T, const N: usize, const M: usize> {
    pub data: [[T; M]; N],
}

/// Fixed-size `N`-element column vector (a `N x 1` matrix view).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vector<T, const N: usize> {
    pub data: [T; N],
}

impl<T: Copy + Default, const N: usize, const M: usize> Matrix<T, N, M> {
    pub const fn new(data: [[T; M]; N]) -> Self {
        Self { data }
    }

    pub fn zeros() -> Self {
        Self {
            data: [[T::default(); M]; N],
        }
    }

    pub fn ones() -> Self {
        let mut data = [[T::default(); M]; N];
        for r in 0..N {
            for c in 0..M {
                data[r][c] = T::default();
            }
        }
        Self { data }
    }

    #[inline]
    pub fn get(&self, r: usize, c: usize) -> T {
        self.data[r][c]
    }

    #[inline]
    pub fn set(&mut self, r: usize, c: usize, v: T) {
        self.data[r][c] = v;
    }

    /// Iterate mutable row-major references.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut [T; M]> {
        self.data.iter_mut()
    }
}

impl<T: Copy + Default, const N: usize, const M: usize> Default for Matrix<T, N, M> {
    fn default() -> Self {
        Self::zeros()
    }
}

impl<T: Copy + Default, const N: usize> Default for Vector<T, N> {
    fn default() -> Self {
        Self::zeros()
    }
}

impl<T: Copy + Default, const N: usize, const M: usize> Matrix<T, N, M> {
    /// Transpose into an `M x N` matrix.
    pub fn transpose(&self) -> Matrix<T, M, N> {
        let mut out = Matrix::<T, M, N>::zeros();
        for r in 0..N {
            for c in 0..M {
                out.data[c][r] = self.data[r][c];
            }
        }
        out
    }

    /// Column `c` as a [`Vector`].
    pub fn column(&self, c: usize) -> Vector<T, N> {
        let mut v = Vector::<T, N>::zeros();
        for r in 0..N {
            v.data[r] = self.data[r][c];
        }
        v
    }

    /// Row `r` as a `[T; M]` array.
    pub fn row(&self, r: usize) -> [T; M] {
        self.data[r]
    }
}

impl<const N: usize> Matrix<f32, N, N> {
    /// Identity matrix (square only).
    pub fn identity() -> Self {
        let mut out = Self::zeros();
        for i in 0..N {
            out.data[i][i] = 1.0;
        }
        out
    }

    /// Trace.
    pub fn trace(&self) -> f32 {
        let mut s = 0.0;
        for i in 0..N {
            s += self.data[i][i];
        }
        s
    }
}

impl<const N: usize, const M: usize> Matrix<f32, N, M> {
    /// Scalar scaling.
    pub fn scale(&self, s: f32) -> Self {
        let mut out = Self::zeros();
        for r in 0..N {
            for c in 0..M {
                out.data[r][c] = self.data[r][c] * s;
            }
        }
        out
    }

    /// Frobenius norm.
    pub fn norm(&self) -> f32 {
        let mut s = 0.0;
        for r in 0..N {
            for c in 0..M {
                let v = self.data[r][c];
                s += v * v;
            }
        }
        crate::scalar::sqrt(s)
    }
}

impl<const N: usize, const M: usize, const P: usize> Mul<Matrix<f32, M, P>> for Matrix<f32, N, M> {
    type Output = Matrix<f32, N, P>;
    fn mul(self, rhs: Matrix<f32, M, P>) -> Self::Output {
        let mut out = Matrix::<f32, N, P>::zeros();
        for i in 0..N {
            for j in 0..P {
                let mut acc = 0.0;
                for k in 0..M {
                    acc += self.data[i][k] * rhs.data[k][j];
                }
                out.data[i][j] = acc;
            }
        }
        out
    }
}

impl<const N: usize, const M: usize> Add<Matrix<f32, N, M>> for Matrix<f32, N, M> {
    type Output = Self;
    fn add(self, rhs: Self) -> Self::Output {
        let mut out = self;
        for r in 0..N {
            for c in 0..M {
                out.data[r][c] += rhs.data[r][c];
            }
        }
        out
    }
}

impl<const N: usize, const M: usize> Sub<Matrix<f32, N, M>> for Matrix<f32, N, M> {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self::Output {
        let mut out = self;
        for r in 0..N {
            for c in 0..M {
                out.data[r][c] -= rhs.data[r][c];
            }
        }
        out
    }
}

impl<const N: usize, const M: usize> Neg for Matrix<f32, N, M> {
    type Output = Self;
    fn neg(self) -> Self::Output {
        let mut out = self;
        for r in 0..N {
            for c in 0..M {
                out.data[r][c] = -out.data[r][c];
            }
        }
        out
    }
}

// ---- Vector ----

impl<T: Copy + Default, const N: usize> Vector<T, N> {
    pub const fn new(data: [T; N]) -> Self {
        Self { data }
    }
    pub fn zeros() -> Self {
        Self {
            data: [T::default(); N],
        }
    }
    #[inline]
    pub fn get(&self, i: usize) -> T {
        self.data[i]
    }
    #[inline]
    pub fn set(&mut self, i: usize, v: T) {
        self.data[i] = v;
    }
}

impl<const N: usize> Vector<f32, N> {
    /// Dot product.
    pub fn dot(&self, o: &Self) -> f32 {
        let mut s = 0.0;
        for i in 0..N {
            s += self.data[i] * o.data[i];
        }
        s
    }

    /// Euclidean norm.
    pub fn norm(&self) -> f32 {
        crate::scalar::sqrt(self.dot(self))
    }

    /// Build an `N x 1` column matrix.
    pub fn as_matrix(&self) -> Matrix<f32, N, 1> {
        let mut m = Matrix::<f32, N, 1>::zeros();
        for i in 0..N {
            m.data[i][0] = self.data[i];
        }
        m
    }
}

impl<const N: usize> Add<Vector<f32, N>> for Vector<f32, N> {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        let mut out = self;
        for i in 0..N {
            out.data[i] += o.data[i];
        }
        out
    }
}

impl<const N: usize> Sub<Vector<f32, N>> for Vector<f32, N> {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        let mut out = self;
        for i in 0..N {
            out.data[i] -= o.data[i];
        }
        out
    }
}

impl<const N: usize> Mul<f32> for Vector<f32, N> {
    type Output = Self;
    fn mul(self, s: f32) -> Self {
        let mut out = self;
        for i in 0..N {
            out.data[i] *= s;
        }
        out
    }
}

impl<const N: usize> Neg for Vector<f32, N> {
    type Output = Self;
    fn neg(self) -> Self {
        let mut out = self;
        for i in 0..N {
            out.data[i] = -out.data[i];
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mat_mul_identity() {
        let a = Matrix::<f32, 2, 3>::new([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]);
        let b = Matrix::<f32, 3, 2>::new([[1.0, 0.0], [0.0, 1.0], [1.0, 1.0]]);
        let c = a * b;
        assert!((c.data[0][0] - 4.0).abs() < 1e-6);
        assert!((c.data[1][1] - 11.0).abs() < 1e-6);
    }

    #[test]
    fn transpose() {
        let a = Matrix::<f32, 2, 3>::new([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]);
        let t = a.transpose();
        assert_eq!(t.data[2][1], 6.0);
    }

    #[test]
    fn vec_ops() {
        let u = Vector::<f32, 3>::new([1.0, 2.0, 3.0]);
        let v = Vector::<f32, 3>::new([4.0, -5.0, 6.0]);
        assert!((u.dot(&v) - 12.0).abs() < 1e-6);
        let w = u + v;
        assert_eq!(w.data[0], 5.0);
        assert!(
            (w.norm() - crate::scalar::sqrt(5.0 * 5.0 + (-3.0) * (-3.0) + 9.0 * 9.0)).abs() < 1e-5
        );
    }
}
