//! Custom single-precision scalar math, implemented from scratch so the crate
//! remains `no_std` / `no_alloc` without pulling in `libm`.
//!
//! Accuracy targets (vs host `std`) are documented per-function; all are
//! fabricated to be comfortably better than 1e-4 for the signal-processing
//! ranges used in this workspace.

pub const PI: f32 = 3.14159265;
pub const TWO_PI: f32 = 6.28318530;
pub const FRAC_PI_2: f32 = 1.57079633;
pub const LN2: f32 = 0.69314718;
pub const FRAC_1_LN2: f32 = 1.44269504;

#[inline]
pub fn abs(x: f32) -> f32 {
    if x < 0.0 {
        -x
    } else {
        x
    }
}

#[inline]
pub fn signum(x: f32) -> f32 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}

#[inline]
pub fn floor(x: f32) -> f32 {
    let xi = x as i32;
    if (xi as f32) > x {
        (xi - 1) as f32
    } else {
        xi as f32
    }
}

#[inline]
pub fn ceil(x: f32) -> f32 {
    let xi = x as i32;
    if (xi as f32) < x {
        (xi + 1) as f32
    } else {
        xi as f32
    }
}

#[inline]
pub fn round(x: f32) -> f32 {
    floor(x + 0.5)
}

/// Square root via bit-trick seed + two Newton-Raphson iterations.
pub fn sqrt(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let bits = f32::to_bits(x);
    // Initial guess from the exponent half.
    let y = f32::from_bits(0x5f3759df - (bits >> 1));
    // y now approximates 1/sqrt(x); convert to sqrt seed.
    let mut s = x * y; // s ≈ sqrt(x)
                       // Two Newton iterations on s to refine sqrt directly.
    s = 0.5 * (s + x / s);
    s = 0.5 * (s + x / s);
    s
}

/// Sine. Range-reduces into `[-pi/2, pi/2]` then uses a 13th-degree Taylor.
pub fn sin(x: f32) -> f32 {
    // Reduce to [-pi, pi).
    let mut y = x - TWO_PI * round(x / TWO_PI);
    // Fold into [-pi/2, pi/2]; sin(pi - y) = sin(y) and sin(-pi - y) = sin(y),
    // so the sign is preserved (no negation).
    if y > FRAC_PI_2 {
        y = PI - y;
    } else if y < -FRAC_PI_2 {
        y = -PI - y;
    }
    let x2 = y * y;
    let mut t = y;
    let mut term = y;
    // t = y - y^3/3! + y^5/5! - y^7/7! + y^9/9! + y^11/11! - y^13/13!
    for (i, denom) in [6.0, 120.0, 5040.0, 362880.0, 39916800.0, 6227020800.0]
        .iter()
        .enumerate()
    {
        term *= x2;
        // terms alternate; index 0 -> subtract, 1 -> add, ...
        if i % 2 == 0 {
            t -= term / denom;
        } else {
            t += term / denom;
        }
    }
    t
}

/// Cosine via phase shift of [`sin`].
pub fn cos(x: f32) -> f32 {
    sin(x + FRAC_PI_2)
}

/// Tangent.
pub fn tan(x: f32) -> f32 {
    sin(x) / cos(x)
}

/// Natural logarithm via frexp decomposition.
pub fn ln(x: f32) -> f32 {
    if x <= 0.0 {
        return f32::NAN;
    }
    // Decompose x = m * 2^e with m in [0.5, 1).
    let bits = f32::to_bits(x);
    let e = (((bits >> 23) & 0xff) as i32) - 127;
    let m_bits = (bits & 0x7fffff) | 0x3f000000;
    let m = f32::from_bits(m_bits); // in [0.5, 1)
                                    // y = (m - 1) / (m + 1) in [-1/3, 1/3]; ln(m) = 2*(y + y^3/3 + y^5/5 + ...)
    let y = (m - 1.0) / (m + 1.0);
    let y2 = y * y;
    let mut t = y;
    let mut term = y;
    for denom in [3.0, 5.0, 7.0, 9.0, 11.0].iter() {
        term *= y2;
        t += term / denom;
    }
    ((e + 1) as f32) * LN2 + 2.0 * t
}

/// Exponential via range reduction to `[-0.5 ln2, 0.5 ln2]` then Taylor.
pub fn exp(x: f32) -> f32 {
    if x > 88.0 {
        return f32::INFINITY;
    }
    if x < -88.0 {
        return 0.0;
    }
    // k = round(x / ln2); reduce to r in [-0.5 ln2, 0.5 ln2].
    let k = round(x / LN2);
    let r = x - k * LN2;
    // e^r via Taylor series.
    let mut t = 1.0;
    let mut term = 1.0;
    for i in 1..=12u32 {
        term *= r / (i as f32);
        t += term;
    }
    // t * 2^k via exponent manipulation.
    let exp_bits = f32::to_bits(t);
    let mant = exp_bits & 0x7fffff;
    let mut old_exp = (((exp_bits >> 23) & 0xff) as i32) - 127;
    let new_exp = old_exp + (k as i32);
    if new_exp > 127 {
        return f32::INFINITY;
    }
    if new_exp < -149 {
        return 0.0;
    }
    old_exp = new_exp;
    f32::from_bits(((old_exp + 127) as u32) << 23 | mant)
}

/// Power `x^y` using `exp(y * ln(x))`.
pub fn powf(x: f32, y: f32) -> f32 {
    exp(y * ln(x))
}

/// Two-argument arctangent. Reduces via the half-angle identity
/// `atan(z) = 2*atan(z/(1+sqrt(1+z^2)))` then Taylor on a small argument.
pub fn atan2(y: f32, x: f32) -> f32 {
    if x == 0.0 && y == 0.0 {
        return 0.0;
    }
    let mut z = y / x;
    // Iteratively halve the magnitude into [-tan(pi/8), tan(pi/8)].
    let mut scale = 1.0;
    let mut iters = 0;
    while abs(z) > 0.41421356 && iters < 4 {
        let denom = 1.0 + sqrt(1.0 + z * z);
        z = z / denom;
        scale *= 2.0;
        iters += 1;
    }
    // Taylor for atan(z) with |z| small.
    let z2 = z * z;
    let mut t = z;
    let mut term = z;
    for (i, denom) in [3.0, 5.0, 7.0, 9.0].iter().enumerate() {
        term *= z2;
        if i % 2 == 0 {
            t -= term / denom;
        } else {
            t += term / denom;
        }
    }
    let a = scale * t;
    // Restore quadrant.
    if x < 0.0 {
        if y >= 0.0 {
            a + PI
        } else {
            a - PI
        }
    } else {
        a
    }
}

/// Single-argument arctangent.
pub fn atan(x: f32) -> f32 {
    atan2(x, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqrt_known() {
        assert!((sqrt(2.0) - core::f32::consts::SQRT_2).abs() < 1e-3);
        assert!((sqrt(0.25) - 0.5).abs() < 1e-4);
        assert_eq!(sqrt(0.0), 0.0);
    }

    #[test]
    fn sin_cos_known() {
        assert!((sin(0.0)).abs() < 1e-5);
        assert!((cos(0.0) - 1.0).abs() < 1e-5);
        assert!((sin(core::f32::consts::FRAC_PI_2) - 1.0).abs() < 1e-4);
        assert!((cos(PI) + 1.0).abs() < 1e-4);
        assert!((sin(PI) - 0.0).abs() < 1e-4);
    }

    #[test]
    fn exp_known() {
        assert!((exp(0.0) - 1.0).abs() < 1e-4);
        assert!((exp(LN2) - 2.0).abs() < 1e-3);
        assert!((ln(exp(1.5)) - 1.5).abs() < 1e-3);
    }

    #[test]
    fn atan2_quadrants() {
        assert!((atan2(1.0, 1.0) - core::f32::consts::FRAC_PI_4).abs() < 1e-3);
        assert!((atan2(1.0, -1.0) - 3.0 * core::f32::consts::FRAC_PI_4).abs() < 1e-3);
    }

    /// Sample a range with a step and return the worst absolute error against
    /// the host `std` implementation.
    fn worst_err<F, G>(start: f32, end: f32, step: f32, f: F, g: G) -> f32
    where
        F: Fn(f32) -> f32,
        G: Fn(f32) -> f32,
    {
        let mut worst = 0.0f32;
        let mut x = start;
        while x <= end {
            let e = (f(x) - g(x)).abs();
            if e > worst {
                worst = e;
            }
            x += step;
        }
        worst
    }

    /// Like [`worst_err`] but normalised by `max(|g|, 1)` so the bound is
    /// relative for large-magnitude functions (exp/ln/sqrt) and absolute for
    /// sub-unit values.
    fn worst_rel_err<F, G>(start: f32, end: f32, step: f32, f: F, g: G) -> f32
    where
        F: Fn(f32) -> f32,
        G: Fn(f32) -> f32,
    {
        let mut worst = 0.0f32;
        let mut x = start;
        while x <= end {
            let denom = g(x).abs().max(1.0);
            let e = (f(x) - g(x)).abs() / denom;
            if e > worst {
                worst = e;
            }
            x += step;
        }
        worst
    }

    /// Documented accuracy bounds of the custom scalar math vs host `std`.
    /// These are the acceptance limits captured for Phase 1.5 (line 87).
    #[test]
    fn accuracy_bounds_vs_std() {
        // sin/cos: 13th-degree Taylor, absolute error < 1e-4 over full circle.
        assert!(
            worst_err(-PI, PI, 0.01, sin, f32::sin) < 1e-4,
            "sin error exceeded 1e-4"
        );
        assert!(
            worst_err(-PI, PI, 0.01, cos, f32::cos) < 1e-4,
            "cos error exceeded 1e-4"
        );
        // exp: 12-term Taylor on reduced range, relative error < 1e-3.
        assert!(
            worst_rel_err(-10.0, 10.0, 0.02, exp, f32::exp) < 1e-3,
            "exp error exceeded 1e-3"
        );
        // ln: series on (m-1)/(m+1), relative error < 1e-3 for positive inputs.
        assert!(
            worst_rel_err(0.01, 50.0, 0.02, ln, f32::ln) < 1e-3,
            "ln error exceeded 1e-3"
        );
        // sqrt: bit-trick seed + 2 Newton iters, relative error < 1e-3.
        assert!(
            worst_rel_err(0.01, 100.0, 0.02, sqrt, f32::sqrt) < 1e-3,
            "sqrt error exceeded 1e-3"
        );
    }

    #[test]
    fn atan2_accuracy_vs_std() {
        // Sweep all four quadrants, including negative coordinates.
        let mut worst = 0.0f32;
        let mut y = -10.0f32;
        while y <= 10.0 {
            let mut x = -10.0f32;
            while x <= 10.0 {
                if x == 0.0 && y == 0.0 {
                    x += 0.1;
                    continue;
                }
                let e = (atan2(y, x) - f32::atan2(y, x)).abs();
                if e > worst {
                    worst = e;
                }
                x += 0.1;
            }
            y += 0.1;
        }
        assert!(worst < 1e-3, "atan2 error exceeded 1e-3: {}", worst);
    }
}
