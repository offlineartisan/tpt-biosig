//! `tpt-biosig-math` — a from-scratch, `no_std` / `no_alloc` mathematical engine.
//!
//! Provides fixed-size linear algebra, complex arithmetic, custom `f32` math
//! approximations (no `libm` dependency), an FFT engine, matrix decompositions,
//! and iterative solvers. All storage is stack-allocated via const generics.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]
#![allow(clippy::approx_constant, clippy::excessive_precision)]

#[cfg(test)]
extern crate std;

pub mod complex;
pub mod decomp;
pub mod fft;
pub mod matrix;
pub mod scalar;
pub mod solver;

pub use complex::Complex32;
pub use matrix::{Matrix, Vector};
