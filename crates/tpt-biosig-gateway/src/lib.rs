//! Library surface for the `tpt-biosig-gateway` daemon. The binary in
//! `main.rs` uses these modules; integration tests import them via the crate.

pub mod ble;
pub mod influx;
pub mod storage;

pub use storage::{InMemoryBackend, StorageBackend};
