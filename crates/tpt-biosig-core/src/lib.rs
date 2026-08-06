//! `tpt-biosig-core` — the universal language of the ecosystem.
//!
//! Defines raw sample types, spatial/volumetric types, sensor traits, FHIR R5
//! mappings, and the tagged [`BiometricPacket`] enum that flows across the
//! transport layer. `no_std` / `no_alloc`; all collections use `heapless`.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]
// Sensor traits intentionally use `async fn in trait` (the simpler, pre-RPITIT
// syntax) for firmware ergonomics; the firmware targets do not need `Send`
// bounds on the returned futures.
#![allow(async_fn_in_trait)]

extern crate heapless;
extern crate serde;
// Make the math crate reachable as `crate::math` from submodules.
extern crate tpt_biosig_math as math;

#[cfg(test)]
extern crate std;

pub mod fhir;
pub mod raw;
pub mod spatial;
pub mod traits;

pub use raw::*;
pub use spatial::*;
pub use traits::*;
