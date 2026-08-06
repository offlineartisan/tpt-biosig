//! MPU6050 6-axis IMU driver (I2C accelerometer + gyroscope).
//!
//! Reads `WHO_AM_I`, configures the full-scale ranges, and samples the
//! accelerometer/gyroscope over the `embedded_hal::i2c::I2c` trait.
//! `#![no_std]`-compatible and verifiable with an in-memory mock bus.

use embedded_hal::i2c::{self, I2c};

/// 7-bit I2C address of the MPU6050 (AD0 low).
pub const MPU6050_ADDR: u8 = 0x68;

// Register map.
const REG_WHO_AM_I: u8 = 0x75;
const REG_PWR_MGMT_1: u8 = 0x6B;
const REG_ACCEL_CONFIG: u8 = 0x1C;
const REG_GYRO_CONFIG: u8 = 0x1B;
const REG_ACCEL_XOUT_H: u8 = 0x3B;
const REG_GYRO_XOUT_H: u8 = 0x43;

/// Accelerometer full-scale range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccelRange {
    /// ±2 g.
    G2,
    /// ±4 g.
    G4,
    /// ±8 g.
    G8,
    /// ±16 g.
    G16,
}

impl AccelRange {
    /// Register value for the `ACCEL_CONFIG` FS_SEL field.
    pub fn bits(self) -> u8 {
        match self {
            AccelRange::G2 => 0b00,
            AccelRange::G4 => 0b01,
            AccelRange::G8 => 0b10,
            AccelRange::G16 => 0b11,
        }
    }
    /// Sensitivity in LSB per g.
    pub fn lsb_per_g(self) -> f32 {
        match self {
            AccelRange::G2 => 16384.0,
            AccelRange::G4 => 8192.0,
            AccelRange::G8 => 4096.0,
            AccelRange::G16 => 2048.0,
        }
    }
}

/// Gyroscope full-scale range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GyroRange {
    /// ±250 °/s.
    Dps250,
    /// ±500 °/s.
    Dps500,
    /// ±1000 °/s.
    Dps1000,
    /// ±2000 °/s.
    Dps2000,
}

impl GyroRange {
    /// Register value for the `GYRO_CONFIG` FS_SEL field.
    pub fn bits(self) -> u8 {
        match self {
            GyroRange::Dps250 => 0b00,
            GyroRange::Dps500 => 0b01,
            GyroRange::Dps1000 => 0b10,
            GyroRange::Dps2000 => 0b11,
        }
    }
    /// Sensitivity in LSB per (°/s).
    pub fn lsb_per_dps(self) -> f32 {
        match self {
            GyroRange::Dps250 => 131.0,
            GyroRange::Dps500 => 65.5,
            GyroRange::Dps1000 => 32.8,
            GyroRange::Dps2000 => 16.4,
        }
    }
    /// Sensitivity in LSB per rad/s.
    pub fn lsb_per_rad(self) -> f32 {
        self.lsb_per_dps() * 180.0 / core::f32::consts::PI
    }
}

/// Driver errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mpu6050Error<E> {
    /// Underlying I2C bus error.
    Bus(E),
    /// `WHO_AM_I` did not return the expected value.
    BadWhoAmI(u8),
}

impl<E: i2c::Error> From<E> for Mpu6050Error<E> {
    fn from(e: E) -> Self {
        Mpu6050Error::Bus(e)
    }
}

/// MPU6050 driver generic over an I2C bus.
pub struct Mpu6050<I2C> {
    bus: I2C,
    accel: AccelRange,
    gyro: GyroRange,
}

impl<I2C> Mpu6050<I2C>
where
    I2C: I2c,
{
    /// Wrap an I2C bus and verify the device identity.
    pub fn new(bus: I2C) -> Result<Self, Mpu6050Error<I2C::Error>> {
        let mut dev = Self {
            bus,
            accel: AccelRange::G2,
            gyro: GyroRange::Dps250,
        };
        let id = dev.read_reg(REG_WHO_AM_I)?;
        if id != 0x68 {
            return Err(Mpu6050Error::BadWhoAmI(id));
        }
        Ok(dev)
    }

    /// Wake the device (clear the sleep bit) and select full-scale ranges.
    pub fn configure(
        &mut self,
        accel: AccelRange,
        gyro: GyroRange,
    ) -> Result<(), Mpu6050Error<I2C::Error>> {
        self.write_reg(REG_PWR_MGMT_1, 0x00)?;
        self.write_reg(REG_ACCEL_CONFIG, accel.bits() << 3)?;
        self.write_reg(REG_GYRO_CONFIG, gyro.bits() << 3)?;
        self.accel = accel;
        self.gyro = gyro;
        Ok(())
    }

    /// Read the 3-axis accelerometer as raw 16-bit values (X, Y, Z).
    pub fn read_accel_raw(&mut self) -> Result<(i16, i16, i16), Mpu6050Error<I2C::Error>> {
        let b = self.read_block(REG_ACCEL_XOUT_H)?;
        Ok((
            i16::from_be_bytes([b[0], b[1]]),
            i16::from_be_bytes([b[2], b[3]]),
            i16::from_be_bytes([b[4], b[5]]),
        ))
    }

    /// Read the 3-axis gyroscope as raw 16-bit values (X, Y, Z).
    pub fn read_gyro_raw(&mut self) -> Result<(i16, i16, i16), Mpu6050Error<I2C::Error>> {
        let b = self.read_block(REG_GYRO_XOUT_H)?;
        Ok((
            i16::from_be_bytes([b[0], b[1]]),
            i16::from_be_bytes([b[2], b[3]]),
            i16::from_be_bytes([b[4], b[5]]),
        ))
    }

    /// Accelerometer in g (scaled by the configured range).
    pub fn read_accel_g(&mut self) -> Result<(f32, f32, f32), Mpu6050Error<I2C::Error>> {
        let (x, y, z) = self.read_accel_raw()?;
        let s = self.accel.lsb_per_g();
        Ok((x as f32 / s, y as f32 / s, z as f32 / s))
    }

    /// Gyroscope in rad/s (scaled by the configured range).
    pub fn read_gyro_rad(&mut self) -> Result<(f32, f32, f32), Mpu6050Error<I2C::Error>> {
        let (x, y, z) = self.read_gyro_raw()?;
        let s = self.gyro.lsb_per_rad();
        Ok((x as f32 / s, y as f32 / s, z as f32 / s))
    }

    fn read_block(&mut self, reg: u8) -> Result<[u8; 6], Mpu6050Error<I2C::Error>> {
        let mut buf = [0u8; 6];
        self.bus.write_read(MPU6050_ADDR, &[reg], &mut buf)?;
        Ok(buf)
    }

    fn write_reg(&mut self, reg: u8, val: u8) -> Result<(), Mpu6050Error<I2C::Error>> {
        self.bus
            .write(MPU6050_ADDR, &[reg, val])
            .map_err(Mpu6050Error::from)
    }

    fn read_reg(&mut self, reg: u8) -> Result<u8, Mpu6050Error<I2C::Error>> {
        let mut buf = [0u8; 1];
        self.bus
            .write_read(MPU6050_ADDR, &[reg], &mut buf)
            .map_err(Mpu6050Error::from)?;
        Ok(buf[0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal::i2c::Operation;

    struct MockBus {
        regs: [u8; 256],
        ptr: u8,
    }
    impl MockBus {
        fn new() -> Self {
            let mut regs = [0u8; 256];
            regs[REG_WHO_AM_I as usize] = 0x68;
            // Accel = (1000, -500, 250) scaled at G2 (16384 LSB/g) -> raws.
            let ax = 1000i16;
            let ay = -500i16;
            let az = 250i16;
            let gx = 200i16;
            let gy = -100i16;
            let gz = 50i16;
            let a = ax.to_be_bytes();
            let b = ay.to_be_bytes();
            let c = az.to_be_bytes();
            let d = gx.to_be_bytes();
            let e = gy.to_be_bytes();
            let f = gz.to_be_bytes();
            let mut i = REG_ACCEL_XOUT_H as usize;
            for v in [a[0], a[1], b[0], b[1], c[0], c[1]] {
                regs[i] = v;
                i += 1;
            }
            let mut j = REG_GYRO_XOUT_H as usize;
            for v in [d[0], d[1], e[0], e[1], f[0], f[1]] {
                regs[j] = v;
                j += 1;
            }
            Self { regs, ptr: 0 }
        }
    }

    #[derive(Debug)]
    struct MockError;
    impl i2c::Error for MockError {
        fn kind(&self) -> i2c::ErrorKind {
            i2c::ErrorKind::Other
        }
    }
    impl i2c::ErrorType for MockBus {
        type Error = MockError;
    }
    impl I2c for MockBus {
        fn transaction(
            &mut self,
            _address: u8,
            operations: &mut [Operation<'_>],
        ) -> Result<(), Self::Error> {
            for op in operations.iter_mut() {
                match op {
                    Operation::Write(bytes) => {
                        if let Some((&reg, rest)) = bytes.split_first() {
                            self.ptr = reg;
                            for &b in rest {
                                self.regs[self.ptr as usize] = b;
                                self.ptr = self.ptr.wrapping_add(1);
                            }
                        }
                    }
                    Operation::Read(bytes) => {
                        for b in bytes.iter_mut() {
                            *b = self.regs[self.ptr as usize];
                            self.ptr = self.ptr.wrapping_add(1);
                        }
                    }
                }
            }
            Ok(())
        }
    }

    #[test]
    fn rejects_wrong_identity() {
        let mut bus = MockBus::new();
        bus.regs[REG_WHO_AM_I as usize] = 0x00;
        assert!(matches!(
            Mpu6050::new(bus),
            Err(Mpu6050Error::BadWhoAmI(0x00))
        ));
    }

    #[test]
    fn reads_scaled_accel_and_gyro() {
        let mut dev = Mpu6050::new(MockBus::new()).unwrap();
        dev.configure(AccelRange::G2, GyroRange::Dps250).unwrap();
        let a = dev.read_accel_g().unwrap();
        assert!((a.0 - 1000.0 / 16384.0).abs() < 1e-4);
        assert!((a.1 - (-500.0 / 16384.0)).abs() < 1e-4);
        let g = dev.read_gyro_rad().unwrap();
        // 200 LSB / 131 LSB/deg * deg2rad.
        let expected = 200.0 / 131.0 * core::f32::consts::PI / 180.0;
        assert!((g.0 - expected).abs() < 1e-4);
    }
}
