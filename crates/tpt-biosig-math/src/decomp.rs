//! Matrix decompositions and linear solvers for fixed-size `f32` matrices.
//!
//! - [`lu`] / [`lu_solve`] — LU with partial pivoting
//! - [`qr`] — Gram-Schmidt QR
//! - [`svd`] — two-sided (symmetric-Jacobi) SVD for square matrices
//! - [`solve`] — convenience LU-based solver

use crate::matrix::{Matrix, Vector};
use crate::scalar::{abs, sqrt};

/// LU decomposition with partial pivoting of a square matrix.
///
/// Returns the combined LU matrix (L unit-diagonal below, U above) and the
/// row permutation `piv` (`piv[i]` = original row now at row `i`).
pub fn lu<const N: usize>(a: &Matrix<f32, N, N>) -> (Matrix<f32, N, N>, [usize; N]) {
    let mut lu = *a;
    let mut piv = [0usize; N];
    for i in 0..N {
        piv[i] = i;
    }
    for k in 0..N {
        let mut p = k;
        let mut max = abs(lu.data[k][k]);
        for i in (k + 1)..N {
            let v = abs(lu.data[i][k]);
            if v > max {
                max = v;
                p = i;
            }
        }
        if p != k {
            for c in 0..N {
                let tmp = lu.data[k][c];
                lu.data[k][c] = lu.data[p][c];
                lu.data[p][c] = tmp;
            }
            piv.swap(k, p);
        }
        let pivot = lu.data[k][k];
        for i in (k + 1)..N {
            lu.data[i][k] /= pivot;
            let f = lu.data[i][k];
            for j in (k + 1)..N {
                lu.data[i][j] -= f * lu.data[k][j];
            }
        }
    }
    (lu, piv)
}

/// Solve `A x = b` given an LU decomposition.
pub fn lu_solve<const N: usize>(
    lu: &Matrix<f32, N, N>,
    piv: &[usize; N],
    b: &Vector<f32, N>,
) -> Vector<f32, N> {
    let mut x = Vector::<f32, N>::zeros();
    let mut y = Vector::<f32, N>::zeros();
    // Forward substitution (Ly = Pb).
    for i in 0..N {
        let mut s = b.data[piv[i]];
        for j in 0..i {
            s -= lu.data[i][j] * y.data[j];
        }
        y.data[i] = s;
    }
    // Backward substitution (Ux = y).
    for i in (0..N).rev() {
        let mut s = y.data[i];
        for j in (i + 1)..N {
            s -= lu.data[i][j] * x.data[j];
        }
        x.data[i] = s / lu.data[i][i];
    }
    x
}

/// QR decomposition (Gram-Schmidt) of a square matrix: `A = Q R`.
pub fn qr<const N: usize>(a: &Matrix<f32, N, N>) -> (Matrix<f32, N, N>, Matrix<f32, N, N>) {
    let mut q = Matrix::<f32, N, N>::zeros();
    let mut r = Matrix::<f32, N, N>::zeros();
    for j in 0..N {
        let mut v = a.column(j);
        for i in 0..j {
            let qi = q.column(i);
            let rij = qi.dot(&a.column(j));
            r.data[i][j] = rij;
            let proj = qi * rij;
            v = v - proj;
        }
        let norm = v.norm();
        r.data[j][j] = norm;
        let col = if norm > 1e-12 {
            v * (1.0 / norm)
        } else {
            Vector::zeros()
        };
        for i in 0..N {
            q.data[i][j] = col.data[i];
        }
    }
    (q, r)
}

/// QR-based solver: `x = R^-1 Q^T b`.
pub fn qr_solve<const N: usize>(a: &Matrix<f32, N, N>, b: &Vector<f32, N>) -> Vector<f32, N> {
    let (q, r) = qr(a);
    let mut qt_b = Vector::<f32, N>::zeros();
    for i in 0..N {
        qt_b.data[i] = q.column(i).dot(b);
    }
    let mut x = Vector::<f32, N>::zeros();
    for i in (0..N).rev() {
        let mut s = qt_b.data[i];
        for j in (i + 1)..N {
            s -= r.data[i][j] * x.data[j];
        }
        x.data[i] = s / r.data[i][i];
    }
    x
}

/// Solve `A x = b` via LU decomposition.
pub fn solve<const N: usize>(a: &Matrix<f32, N, N>, b: &Vector<f32, N>) -> Vector<f32, N> {
    let (lu, piv) = lu(a);
    lu_solve(&lu, &piv, b)
}

/// Symmetric Jacobi eigen-decomposition used by [`svd`].
fn jacobi_eig<const N: usize>(mut a: Matrix<f32, N, N>) -> (Vector<f32, N>, Matrix<f32, N, N>) {
    let mut v = Matrix::<f32, N, N>::identity();
    for _sweep in 0..100 {
        let mut off = 0.0;
        for p in 0..N {
            for q in (p + 1)..N {
                off += a.data[p][q] * a.data[p][q];
            }
        }
        if off < 1e-12 {
            break;
        }
        for p in 0..N {
            for q in (p + 1)..N {
                let apq = a.data[p][q];
                if abs(apq) < 1e-15 {
                    continue;
                }
                let theta = (a.data[q][q] - a.data[p][p]) / (2.0 * apq);
                let t = sign(theta) / (abs(theta) + sqrt(theta * theta + 1.0));
                let c = 1.0 / sqrt(t * t + 1.0);
                let s = c * t;
                // J^T A J
                for i in 0..N {
                    let aip = a.data[i][p];
                    let aiq = a.data[i][q];
                    a.data[i][p] = c * aip - s * aiq;
                    a.data[i][q] = s * aip + c * aiq;
                }
                for i in 0..N {
                    let api = a.data[p][i];
                    let aqi = a.data[q][i];
                    a.data[p][i] = c * api - s * aqi;
                    a.data[q][i] = s * api + c * aqi;
                }
                // V J
                for i in 0..N {
                    let vip = v.data[i][p];
                    let viq = v.data[i][q];
                    v.data[i][p] = c * vip - s * viq;
                    v.data[i][q] = s * vip + c * viq;
                }
            }
        }
    }
    let mut eig = Vector::<f32, N>::zeros();
    for i in 0..N {
        eig.data[i] = a.data[i][i];
    }
    (eig, v)
}

/// Singular Value Decomposition of a square matrix `A = U S V^T`.
///
/// Returns `(U, s, V)` where `s` holds the singular values on its diagonal
/// (exposed as a [`Vector`]) and `V` is the right singular matrix.
pub fn svd<const N: usize>(
    a: &Matrix<f32, N, N>,
) -> (Matrix<f32, N, N>, Vector<f32, N>, Matrix<f32, N, N>) {
    let at = a.transpose();
    let m = at * *a; // A^T A, symmetric
    let (eig, v) = jacobi_eig(m);
    let mut s = Vector::<f32, N>::zeros();
    let mut u = Matrix::<f32, N, N>::zeros();
    for i in 0..N {
        let sigma = sqrt(abs(eig.data[i]));
        s.data[i] = sigma;
        if sigma > 1e-9 {
            let col = v.column(i);
            // u_i = A v_i / sigma
            let mut uc = Vector::<f32, N>::zeros();
            for r in 0..N {
                let mut acc = 0.0;
                for cc in 0..N {
                    acc += a.data[r][cc] * col.data[cc];
                }
                uc.data[r] = acc / sigma;
            }
            for r in 0..N {
                u.data[r][i] = uc.data[r];
            }
        }
    }
    (u, s, v)
}

#[inline]
fn sign(x: f32) -> f32 {
    if x >= 0.0 {
        1.0
    } else {
        -1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lu_solve_works() {
        let a = Matrix::<f32, 3, 3>::new([[2.0, 1.0, 1.0], [4.0, -6.0, 0.0], [-2.0, 7.0, 2.0]]);
        let b = Vector::<f32, 3>::new([5.0, -2.0, 9.0]);
        let x = solve(&a, &b);
        let ax = a * x.as_matrix();
        assert!((ax.data[0][0] - 5.0).abs() < 1e-4);
        assert!((ax.data[1][0] + 2.0).abs() < 1e-4);
        assert!((ax.data[2][0] - 9.0).abs() < 1e-4);
    }

    #[test]
    fn qr_reconstructs() {
        let a = Matrix::<f32, 3, 3>::new([[1.0, 1.0, 0.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]]);
        let (q, r) = qr(&a);
        let prod = q * r;
        for i in 0..3 {
            for j in 0..3 {
                assert!(
                    (prod.data[i][j] - a.data[i][j]).abs() < 1e-4,
                    "mismatch {} {}",
                    i,
                    j
                );
            }
        }
        // Q is orthonormal.
        let qtq = q.transpose() * q;
        for i in 0..3 {
            assert!((qtq.data[i][i] - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn svd_reconstructs() {
        let a = Matrix::<f32, 3, 3>::new([[3.0, 2.0, 2.0], [2.0, 3.0, -2.0], [0.0, 1.0, 1.0]]);
        let (u, s, v) = svd(&a);
        // Reconstruct U S V^T.
        let mut us = Matrix::<f32, 3, 3>::zeros();
        for i in 0..3 {
            for j in 0..3 {
                us.data[i][j] = u.data[i][j] * s.data[j];
            }
        }
        let recon = us * v.transpose();
        for i in 0..3 {
            for j in 0..3 {
                assert!(
                    (recon.data[i][j] - a.data[i][j]).abs() < 2e-3,
                    "svd mismatch {} {}",
                    i,
                    j
                );
            }
        }
    }
}
