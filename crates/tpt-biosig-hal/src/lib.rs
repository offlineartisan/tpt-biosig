//! HAL drivers for the tpt-biosig hardware platforms.
//!
//! Phase 10: sensor and AFE drivers built against `embedded-hal` 1.0 traits
//! so they are `#![no_std]`-compatible and verifiable on the host with mock
//! buses. Drivers implemented:
//!
//! * [`max30102`] — I2C PPG (Red + IR) front-end
//! * [`max30105`] — I2C PPG/ambient front-end (adds Green LED)
//! * [`max86150`] — I2C PPG (3-ch) + ECG combo front-end
//! * [`ad8232`] — single-lead ECG analog front-end
//! * [`mpu6050`] — I2C 6-axis IMU (accel + gyro)
//! * [`icm20948`] — I2C 9-axis IMU (accel + gyro + magnetometer)
//! * [`ad5933`] — I2C impedance AFE (frequency sweep)
//! * [`ad5940`] — SPI impedance AFE
//! * [`ov2640`] — camera SCCB config + DVP capture trigger
//! * [`ov5640`] — higher-resolution camera SCCB config (IR-cut noted)
//! * [`led`] — 850/940 nm NIR illumination (PWM)
//! * [`power`] — deep-sleep / wake-source + power-rail / battery abstraction
//! * [`ultrasound`] — piezo pulse gate + receive (ADC/DMA) config
//! * [`intercore`] — ESP32-C6 → ESP32-S3 inter-core wake signaling (GPIO / UART)
//!
//! All Phase 10 checklist drivers are now implemented against `embedded-hal`
//! traits; see `todo.md` for the originating task list.

#![cfg_attr(not(test), no_std)]
#![allow(dead_code)]

pub mod ad5933;
pub mod ad5940;
pub mod ad8232;
pub mod icm20948;
pub mod intercore;
pub mod led;
pub mod max30102;
pub mod max30105;
pub mod max86150;
pub mod mpu6050;
pub mod ov2640;
pub mod ov5640;
pub mod power;
pub mod ultrasound;

/// Crate version string.
pub const HAL_VERSION: &str = "0.3.0";
