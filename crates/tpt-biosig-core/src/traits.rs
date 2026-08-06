//! Sensor traits abstracting hardware behind the `tpt-biosig-hal` drivers.
//!
//! Async by design so the co-pilot MCU can poll sensors cooperatively. These
//! are intentionally minimal; concrete implementations live in the HAL crate.

use crate::raw::*;

/// A photoplethysmography sensor (e.g. MAX30102).
pub trait PpgSensor {
    type Error;
    async fn read(&mut self) -> Result<PpgRawSample, Self::Error>;
}

/// A 6-axis inertial measurement unit (e.g. MPU6050).
pub trait ImuSensor {
    type Error;
    async fn read(&mut self) -> Result<ImuVector, Self::Error>;
}

/// A bioelectrical impedance analog front end (e.g. AD5940).
pub trait ImpedanceAfe {
    type Error;
    async fn measure(
        &mut self,
        freq: f32,
        pair: (u8, u8),
    ) -> Result<ImpedanceMeasurement, Self::Error>;
}

/// An ultrasound analog front end producing I/Q frames.
pub trait UltrasoundAfe {
    type Error;
    async fn capture_frame(&mut self) -> Result<UltrasoundFrame, Self::Error>;
}

/// A near-infrared camera sensor.
pub trait CameraSensor {
    type Error;
    async fn capture(&mut self) -> Result<NirImage, Self::Error>;
}
