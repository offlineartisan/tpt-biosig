//! Iterative solvers: Newton-Raphson (scalar & vector) and conjugate gradient.

use crate::matrix::{Matrix, Vector};
use crate::scalar::abs;

/// Scalar Newton-Raphson root finder for `f(x) = 0`.
///
/// `f` is the function, `df` its derivative, `x0` the initial guess.
pub fn newton_scalar<F, G>(f: F, df: G, x0: f32, tol: f32, max_iter: usize) -> f32
where
    F: Fn(f32) -> f32,
    G: Fn(f32) -> f32,
{
    let mut x = x0;
    for _ in 0..max_iter {
        let fx = f(x);
        let dfx = df(x);
        if dfx.abs() < 1e-12 {
            break;
        }
        let dx = fx / dfx;
        x -= dx;
        if dx.abs() < tol {
            break;
        }
    }
    x
}

/// Vector Newton-Raphson solver for `F(x) = 0`.
///
/// `f` returns the residual vector, `jac` the Jacobian matrix.
pub fn newton_vector<const N: usize, F, J>(
    f: F,
    jac: J,
    x0: Vector<f32, N>,
    tol: f32,
    max_iter: usize,
) -> Vector<f32, N>
where
    F: Fn(&Vector<f32, N>) -> Vector<f32, N>,
    J: Fn(&Vector<f32, N>) -> Matrix<f32, N, N>,
{
    let mut x = x0;
    for _ in 0..max_iter {
        let fx = f(&x);
        let j = jac(&x);
        let (lu, piv) = crate::decomp::lu(&j);
        let neg_f = fx * (-1.0);
        let dx = crate::decomp::lu_solve(&lu, &piv, &neg_f);
        let mut max_dx: f32 = 0.0;
        for i in 0..N {
            x.data[i] += dx.data[i];
            max_dx = max_dx.max(abs(dx.data[i]));
        }
        if max_dx < tol {
            break;
        }
    }
    x
}

/// Conjugate gradient solver for `A x = b` with symmetric positive-definite `A`.
pub fn conjugate_gradient<const N: usize>(
    a: &Matrix<f32, N, N>,
    b: &Vector<f32, N>,
    x0: &Vector<f32, N>,
    tol: f32,
    max_iter: usize,
) -> Vector<f32, N> {
    let matvec = |m: &Matrix<f32, N, N>, v: &Vector<f32, N>| {
        let mut out = Vector::<f32, N>::zeros();
        for i in 0..N {
            let mut acc = 0.0;
            for j in 0..N {
                acc += m.data[i][j] * v.data[j];
            }
            out.data[i] = acc;
        }
        out
    };
    let mut x = *x0;
    let r0 = *b - matvec(a, &x);
    let mut p = r0;
    let mut rsold = r0.dot(&r0);
    for _ in 0..max_iter {
        let ap = matvec(a, &p);
        let alpha = rsold / p.dot(&ap);
        x = x + p * alpha;
        let r = r0 - matvec(a, &x); // recompute residual fresh each step
        let rsnew = r.dot(&r);
        if sqrtf(rsnew) < tol {
            break;
        }
        let beta = rsnew / rsold;
        p = r + p * beta;
        rsold = rsnew;
    }
    x
}

fn sqrtf(x: f32) -> f32 {
    crate::scalar::sqrt(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newton_scalar_root() {
        // x^2 - 2 = 0, derivative 2x, root sqrt(2).
        let root = newton_scalar(|x| x * x - 2.0, |x| 2.0 * x, 1.0, 1e-8, 50);
        assert!((root - crate::scalar::sqrt(2.0)).abs() < 1e-5);
    }

    #[test]
    fn newton_vector_system() {
        // x^2 + y^2 = 1, x - y = 0  ->  x = y = 1/sqrt(2)
        let f = |x: &Vector<f32, 2>| {
            Vector::<f32, 2>::new([
                x.data[0] * x.data[0] + x.data[1] * x.data[1] - 1.0,
                x.data[0] - x.data[1],
            ])
        };
        let j = |x: &Vector<f32, 2>| {
            Matrix::<f32, 2, 2>::new([[2.0 * x.data[0], 2.0 * x.data[1]], [1.0, -1.0]])
        };
        let sol = newton_vector(f, j, Vector::new([0.8, 0.2]), 1e-9, 50);
        let expected = 1.0 / crate::scalar::sqrt(2.0);
        assert!((sol.data[0] - expected).abs() < 1e-4);
        assert!((sol.data[1] - expected).abs() < 1e-4);
    }

    #[test]
    fn cg_spd() {
        let a = Matrix::<f32, 3, 3>::new([[4.0, 1.0, 0.0], [1.0, 3.0, 1.0], [0.0, 1.0, 2.0]]);
        let b = Vector::<f32, 3>::new([1.0, 2.0, 3.0]);
        let x = conjugate_gradient(&a, &b, &Vector::zeros(), 1e-7, 100);
        let ax = Vector::<f32, 3>::new([
            a.data[0][0] * x.data[0] + a.data[0][1] * x.data[1] + a.data[0][2] * x.data[2],
            a.data[1][0] * x.data[0] + a.data[1][1] * x.data[1] + a.data[1][2] * x.data[2],
            a.data[2][0] * x.data[0] + a.data[2][1] * x.data[1] + a.data[2][2] * x.data[2],
        ]);
        assert!((ax.data[0] - 1.0).abs() < 1e-4);
        assert!((ax.data[1] - 2.0).abs() < 1e-4);
        assert!((ax.data[2] - 3.0).abs() < 1e-4);
    }
}
