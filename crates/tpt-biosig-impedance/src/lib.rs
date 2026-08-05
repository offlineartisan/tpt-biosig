//! `tpt-biosig-impedance` — bioelectrical impedance analysis (BIA) and
//! electrical impedance tomography (EIT).
//!
//! Two independent pipelines are provided:
//!
//! * [`bia`] — tetrapolar, multi-frequency (5 / 50 / 500 kHz) whole-body
//!   impedance: Cole-Cole dispersion fitting by Gauss-Newton and body
//!   composition (fat mass, lean mass, total / extra- / intra-cellular water).
//! * [`eit`] — a 16-electrode adjacent-drive tomograph (208 measurements) with
//!   a pre-computed forward sensitivity operator, three reconstruction
//!   algorithms (back-projection, NOSER, Newton-Raphson) and electrode
//!   contact-impedance detection plus compensation.
//!
//! The crate is `no_std` / `no_alloc`: every buffer is a fixed-size array or a
//! `heapless` container sized by a compile-time constant, and no `unsafe` code
//! is used. All floating-point transcendentals come from
//! [`tpt_biosig_math::scalar`], so no `libm` dependency is required.
//!
//! # Memory
//!
//! The EIT Newton solver forms a 64x64 normal-equation matrix
//! (16 KiB) and the LU factorisation copies it once, so budget roughly 48 KiB
//! of stack for [`eit::EitReconstructor::newton_raphson`]. The BIA path needs
//! only a 4x4 system and is comfortable on any Cortex-M stack.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate tpt_biosig_core as core_types;
extern crate tpt_biosig_math as math;

#[cfg(test)]
extern crate std;

pub mod bia;
pub mod eit;
pub mod sensitivity;

pub use bia::{
    BiaAnalysis, BiaAnalyzer, BiaSample, BodyComposition, BodySubject, ColeColeFit, ColeColeParams,
    MultiFrequencySweep, Sex, TetrapolarConfig,
};
pub use eit::{
    forward_model, ContactImpedance, EitReconstructor, ReconstructionMethod, GRID_H, GRID_W,
    N_CELLS, N_ELECTRODES, N_MEASUREMENTS,
};

/// Semantic version of this crate, exposed for firmware capability reporting.
pub const IMPEDANCE_VERSION: &str = "0.1.0";
