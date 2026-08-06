//! HAL drivers for the tpt-biosig hardware platforms.
//!
//! Phase 10: sensor and AFE drivers built against `embedded-hal` 1.0 traits
//! so they are `#![no_std]`-compatible and verifiable on the host with mock
//! buses. Drivers implemented so far:
//!
//! * [`max30102`] — I2C PPG (Red + IR) front-end
//! * [`led`] — 850/940 nm NIR illumination (PWM)
//! * [`ad8232`] — single-lead ECG analog front-end
//! * [`power`] — deep-sleep / wake-source abstraction
//!
//! Remaining checklist items (MPU6050/ICM20948 IMU, OV2640/OV5640 camera,
//! AD5933/AD5940 impedance AFE, Max86150/ultrasound chain, ESP32 power
//! sequencing) are still pending and track the Phase 10 items in `todo.md`.
#![cfg_attr(not(test), no_std)]
#![allow(dead_code)]

pub mod ad8232;
pub mod led;
pub mod max30102;
pub mod power;

/// Crate version string.
pub const HAL_VERSION: &str = "0.2.0";
