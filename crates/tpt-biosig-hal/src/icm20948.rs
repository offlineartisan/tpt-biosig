//! ICM20948 9-axis IMU driver (I2C accelerometer + gyroscope + magnetometer).
//!
//! Reads `WHO_AM_I`, configures full-scale ranges, and samples accel/gyro from
//! bank 0. The magnetometer (AK09916) is reached through the on-chip I2C master;
//! this best-effort driver models that as a second `I2c` transaction to the
//! magnetometer's address. Built against `embedded_hal::i2c::I2c`, `#![no_std]`-
//! compatible, and verifiable with in-memory mock buses.

use embedded_hal::i2c::{self, I2c};

/// 7-bit I2C address of the ICM20948 (AD0 low).
pub const ICM20948_ADDR: u8 = 0x68;
/// 7-bit I2C address of the AK09916 magnetometer behind the ICM20948 master.
pub const AK09916_ADDR: u8 = 0x0C;

// Bank-0 register map.
const REG_WHO_AM_I: u8 = 0x00;
const REG_PWR_MGMT_1: u8 = 0x06;
const REG_ACCEL_XOUT_H: u8 = 0x2D;
const REG_GYRO_XOUT_H: u8 = 0x33;
const REG_ACCEL_CONFIG: u8 = 0x14;
const REG_GYRO_CONFIG_1: u8 = 0x01;

// AK09916 registers.
const AK_REG_WHO_AM_I: u8 = 0x00;
const AK_REG_ST1: u8 = 0x10;
const AK_REG_HXL: u8 = 0x11;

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
    /// Sensitivity in LSB per g.
    pub fn lsb_per_g(self) -> f32 {
        match self {
            AccelRange::G2 => 16384.0,
            AccelRange::G4 => 8192.0,
            AccelRange::G8 => 4096.0,
            AccelRange::G16 => 2048.0,
        }
    }
    fn fs_sel(self) -> u8 {
        match self {
            AccelRange::G2 => 0b00,
            AccelRange::G4 => 0b01,
            AccelRange::G8 => 0b10,
            AccelRange::G16 => 0b11,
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
    /// Sensitivity in LSB per rad/s.
    pub fn lsb_per_rad(self) -> f32 {
        let dps = match self {
            GyroRange::Dps250 => 131.0,
            GyroRange::Dps500 => 65.5,
            GyroRange::Dps1000 => 32.8,
            GyroRange::Dps2000 => 16.4,
        };
        dps * 180.0 / core::f32::consts::PI
    }
    fn fs_sel(self) -> u8 {
        match self {
            GyroRange::Dps250 => 0b00,
            GyroRange::Dps500 => 0b01,
            GyroRange::Dps1000 => 0b10,
            GyroRange::Dps2000 => 0b11,
        }
    }
}

/// Driver errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Icm20948Error<E> {
    /// Underlying I2C bus error.
    Bus(E),
    /// `WHO_AM_I` did not return the expected value.
    BadWhoAmI(u8),
    /// Magnetometer `WHO_AM_I` mismatch.
    BadMagWhoAmI(u8),
    /// No new magnetometer data was ready.
    MagNotReady,
}

impl<E: i2c::Error> From<E> for Icm20948Error<E> {
    fn from(e: E) -> Self {
        Icm20948Error::Bus(e)
    }
}

/// ICM20948 driver generic over an I2C bus.
pub struct Icm20948<I2C> {
    bus: I2C,
    accel: AccelRange,
    gyro: GyroRange,
}

impl<I2C> Icm20948<I2C>
where
    I2C: I2c,
{
    /// Wrap an I2C bus and verify the device identity.
    pub fn new(bus: I2C) -> Result<Self, Icm20948Error<I2C::Error>> {
        let mut dev = Self {
            bus,
            accel: AccelRange::G2,
            gyro: GyroRange::Dps250,
        };
        let id = dev.read_reg(ICM20948_ADDR, REG_WHO_AM_I)?;
        if id != 0xEA {
            return Err(Icm20948Error::BadWhoAmI(id));
        }
        Ok(dev)
    }

    /// Wake the device and select full-scale ranges.
    pub fn configure(
        &mut self,
        accel: AccelRange,
        gyro: GyroRange,
    ) -> Result<(), Icm20948Error<I2C::Error>> {
        self.write_reg(ICM20948_ADDR, REG_PWR_MGMT_1, 0x01)?; // auto clock
        self.write_reg(ICM20948_ADDR, REG_ACCEL_CONFIG, accel.fs_sel() << 1)?;
        self.write_reg(ICM20948_ADDR, REG_GYRO_CONFIG_1, gyro.fs_sel() << 1)?;
        self.accel = accel;
        self.gyro = gyro;
        Ok(())
    }

    /// Read the 3-axis accelerometer as raw 16-bit values (X, Y, Z).
    pub fn read_accel_raw(&mut self) -> Result<(i16, i16, i16), Icm20948Error<I2C::Error>> {
        let b = self.read_block(ICM20948_ADDR, REG_ACCEL_XOUT_H)?;
        Ok((
            i16::from_be_bytes([b[0], b[1]]),
            i16::from_be_bytes([b[2], b[3]]),
            i16::from_be_bytes([b[4], b[5]]),
        ))
    }

    /// Read the 3-axis gyroscope as raw 16-bit values (X, Y, Z).
    pub fn read_gyro_raw(&mut self) -> Result<(i16, i16, i16), Icm20948Error<I2C::Error>> {
        let b = self.read_block(ICM20948_ADDR, REG_GYRO_XOUT_H)?;
        Ok((
            i16::from_be_bytes([b[0], b[1]]),
            i16::from_be_bytes([b[2], b[3]]),
            i16::from_be_bytes([b[4], b[5]]),
        ))
    }

    /// Accelerometer in g.
    pub fn read_accel_g(&mut self) -> Result<(f32, f32, f32), Icm20948Error<I2C::Error>> {
        let (x, y, z) = self.read_accel_raw()?;
        let s = self.accel.lsb_per_g();
        Ok((x as f32 / s, y as f32 / s, z as f32 / s))
    }

    /// Gyroscope in rad/s.
    pub fn read_gyro_rad(&mut self) -> Result<(f32, f32, f32), Icm20948Error<I2C::Error>> {
        let (x, y, z) = self.read_gyro_raw()?;
        let s = self.gyro.lsb_per_rad();
        Ok((x as f32 / s, y as f32 / s, z as f32 / s))
    }

    /// Read the 3-axis magnetometer (microtesla-ish raw counts) via the AK09916.
    /// Returns `Err(MagNotReady)` when no new sample is available.
    pub fn read_magnetometer_raw(&mut self) -> Result<(i16, i16, i16), Icm20948Error<I2C::Error>> {
        let status = self.read_reg(AK09916_ADDR, AK_REG_ST1)?;
        if status & 0x01 == 0 {
            return Err(Icm20948Error::MagNotReady);
        }
        let b = self.read_block(AK09916_ADDR, AK_REG_HXL)?;
        Ok((
            i16::from_le_bytes([b[0], b[1]]),
            i16::from_le_bytes([b[2], b[3]]),
            i16::from_le_bytes([b[4], b[5]]),
        ))
    }

    fn read_block(&mut self, addr: u8, reg: u8) -> Result<[u8; 6], Icm20948Error<I2C::Error>> {
        let mut buf = [0u8; 6];
        self.bus.write_read(addr, &[reg], &mut buf)?;
        Ok(buf)
    }

    fn write_reg(&mut self, addr: u8, reg: u8, val: u8) -> Result<(), Icm20948Error<I2C::Error>> {
        self.bus
            .write(addr, &[reg, val])
            .map_err(Icm20948Error::from)
    }

    fn read_reg(&mut self, addr: u8, reg: u8) -> Result<u8, Icm20948Error<I2C::Error>> {
        let mut buf = [0u8; 1];
        self.bus
            .write_read(addr, &[reg], &mut buf)
            .map_err(Icm20948Error::from)?;
        Ok(buf[0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal::i2c::Operation;

    /// Mock that serves both the ICM20948 and the AK09916 on one bus.
    struct MockBus {
        regs: [u8; 256],
        mag_regs: [u8; 256],
        ptr: u8,
    }
    impl MockBus {
        fn new() -> Self {
            let mut regs = [0u8; 256];
            regs[REG_WHO_AM_I as usize] = 0xEA;
            let ax = 1638i16; // ~0.1g at G2
            let ay = -819i16;
            let az = 409i16;
            let a = ax.to_be_bytes();
            let b = ay.to_be_bytes();
            let c = az.to_be_bytes();
            let mut i = REG_ACCEL_XOUT_H as usize;
            for v in [a[0], a[1], b[0], b[1], c[0], c[1]] {
                regs[i] = v;
                i += 1;
            }
            let mut mag_regs = [0u8; 256];
            // Magnetometer ready with raw (10, -20, 30) little-endian.
            mag_regs[AK_REG_ST1 as usize] = 0x01;
            let mx = 10i16;
            let my = -20i16;
            let mz = 30i16;
            let m = mx.to_le_bytes();
            let n = my.to_le_bytes();
            let p = mz.to_le_bytes();
            let mut j = AK_REG_HXL as usize;
            for v in [m[0], m[1], n[0], n[1], p[0], p[1]] {
                mag_regs[j] = v;
                j += 1;
            }
            Self {
                regs,
                mag_regs,
                ptr: 0,
            }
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
            address: u8,
            operations: &mut [Operation<'_>],
        ) -> Result<(), Self::Error> {
            // The AK09916 magnetometer lives behind a separate I2C address.
            let regs = if address == AK09916_ADDR {
                &mut self.mag_regs
            } else {
                &mut self.regs
            };
            for op in operations.iter_mut() {
                match op {
                    Operation::Write(bytes) => {
                        if let Some((&reg, rest)) = bytes.split_first() {
                            self.ptr = reg;
                            for &b in rest {
                                regs[self.ptr as usize] = b;
                                self.ptr = self.ptr.wrapping_add(1);
                            }
                        }
                    }
                    Operation::Read(bytes) => {
                        for b in bytes.iter_mut() {
                            *b = regs[self.ptr as usize];
                            self.ptr = self.ptr.wrapping_add(1);
                        }
                    }
                }
            }
            Ok(())
        }
    }

    #[test]
    fn verifies_identity_and_reads() {
        let mut dev = Icm20948::new(MockBus::new()).unwrap();
        dev.configure(AccelRange::G2, GyroRange::Dps250).unwrap();
        let a = dev.read_accel_g().unwrap();
        assert!((a.0 - 1638.0 / 16384.0).abs() < 1e-4);
        let m = dev.read_magnetometer_raw().unwrap();
        assert_eq!(m, (10, -20, 30));
    }

    #[test]
    fn rejects_wrong_identity() {
        let mut bus = MockBus::new();
        bus.regs[REG_WHO_AM_I as usize] = 0x00;
        assert!(matches!(
            Icm20948::new(bus),
            Err(Icm20948Error::BadWhoAmI(0x00))
        ));
    }
}
