//! BLE central-role listener (scaffold).
//!
//! The full implementation (Phase 4) binds a BLE adapter, subscribes to the GATT
//! characteristics defined in `tpt_biosig_link::gatt`, and forwards decoded
//! [`BiometricPacket`]s to the storage backend. On hosts without a radio this is
//! a no-op entry point.

/// Record that no BLE listener could be started (headless CI / desktop dev).
pub fn note_listener_unavailable() {
    tracing::warn!("BLE listener unavailable in this environment; using stdin/simulated feed");
}
