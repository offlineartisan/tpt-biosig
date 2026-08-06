//! AD5933 impedance-analyzer AFE driver (I2C).
//!
//! Programs the frequency sweep (start frequency, increment, number of points)
//! and reads back the measured实部/虚部 (real/imaginary) of the impedance at
//! each point. Built against `embedded_hal::i2c::I2c`, `#![no_std]`-compatible,
//! and verifiable with an in-memory mock bus.

use embedded_hal::i2c::{self, I2c};

/// 7-bit I2C address of the AD5933.
pub const AD5933_ADDR: u8 = 0x0D;

// Register addresses (16-bit registers are accessed LSB-first across two bytes).
const REG_CONTROL: u8 = 0x80;
const REG_START_FREQ: u8 = 0x82;
const REG_FREQ_INCREMENT: u8 = 0x85;
const REG_NUM_INCREMENTS: u8 = 0x88;
const REG_SETTLE_TIME: u8 = 0x8A;
const REG_STATUS: u8 = 0x8F;
const REG_REAL: u8 = 0x94;
const REG_IMAG: u8 = 0x96;

/// Driver errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ad5933Error<E> {
    /// Underlying I2C bus error.
    Bus(E),
    /// A sweep was not started before a measurement was requested.
    SweepNotStarted,
}

impl<E: i2c::Error> From<E> for Ad5933Error<E> {
    fn from(e: E) -> Self {
        Ad5933Error::Bus(e)
    }
}

/// AD5933 driver generic over an I2C bus.
pub struct Ad5933<I2C> {
    bus: I2C,
    sweeping: bool,
}

impl<I2C> Ad5933<I2C>
where
    I2C: I2c,
{
    /// Wrap an I2C bus.
    pub fn new(bus: I2C) -> Self {
        Self {
            bus,
            sweeping: false,
        }
    }

    /// Issue a device reset (control register, bit 4 of the high byte).
    pub fn reset(&mut self) -> Result<(), Ad5933Error<I2C::Error>> {
        // High byte 0x10 = reset; low byte irrelevant on reset.
        self.write_u16(REG_CONTROL, 0x1000)
    }

    /// Program the sweep start frequency (24-bit code).
    pub fn set_start_frequency(&mut self, code: u32) -> Result<(), Ad5933Error<I2C::Error>> {
        let code = code & 0x00FF_FFFF;
        self.bus
            .write(
                AD5933_ADDR,
                &[
                    REG_START_FREQ,
                    code as u8,
                    (code >> 8) as u8,
                    (code >> 16) as u8,
                ],
            )
            .map_err(Ad5933Error::from)
    }

    /// Program the frequency increment (24-bit code).
    pub fn set_frequency_increment(&mut self, code: u32) -> Result<(), Ad5933Error<I2C::Error>> {
        let code = code & 0x00FF_FFFF;
        self.bus
            .write(
                AD5933_ADDR,
                &[
                    REG_FREQ_INCREMENT,
                    code as u8,
                    (code >> 8) as u8,
                    (code >> 16) as u8,
                ],
            )
            .map_err(Ad5933Error::from)
    }

    /// Program the number of frequency points in the sweep (16-bit).
    pub fn set_num_increments(&mut self, n: u16) -> Result<(), Ad5933Error<I2C::Error>> {
        self.write_u16(REG_NUM_INCREMENTS, n)
    }

    /// Program the settling-time count (16-bit).
    pub fn set_settling_time(&mut self, cycles: u16) -> Result<(), Ad5933Error<I2C::Error>> {
        self.write_u16(REG_SETTLE_TIME, cycles)
    }

    /// Begin the sweep (control register: standby -> start).
    pub fn start_sweep(&mut self) -> Result<(), Ad5933Error<I2C::Error>> {
        // D2=1 (init with start freq), D1=1 (start sweep), D0=init.
        self.write_u16(REG_CONTROL, 0x0021)?;
        self.sweeping = true;
        Ok(())
    }

    /// Whether a valid measurement is ready (status bit 2: `valid_impedance`).
    pub fn data_ready(&mut self) -> Result<bool, Ad5933Error<I2C::Error>> {
        let status = self.read_u8(REG_STATUS)?;
        Ok(status & 0x02 != 0)
    }

    /// Read the current real/imaginary result (two's-complement 16-bit).
    pub fn read_result(&mut self) -> Result<(i16, i16), Ad5933Error<I2C::Error>> {
        if !self.sweeping {
            return Err(Ad5933Error::SweepNotStarted);
        }
        let real = self.read_u16(REG_REAL)? as i16;
        let imag = self.read_u16(REG_IMAG)? as i16;
        Ok((real, imag))
    }

    /// Step to the next frequency point (control register D3=1).
    pub fn increment_frequency(&mut self) -> Result<(), Ad5933Error<I2C::Error>> {
        self.write_u16(REG_CONTROL, 0x0031)
    }

    fn write_u16(&mut self, reg: u8, val: u16) -> Result<(), Ad5933Error<I2C::Error>> {
        self.bus
            .write(AD5933_ADDR, &[reg, (val & 0xFF) as u8, (val >> 8) as u8])
            .map_err(Ad5933Error::from)
    }

    fn read_u16(&mut self, reg: u8) -> Result<u16, Ad5933Error<I2C::Error>> {
        let mut buf = [0u8; 2];
        self.bus.write_read(AD5933_ADDR, &[reg], &mut buf)?;
        Ok(u16::from_le_bytes(buf))
    }

    fn read_u8(&mut self, reg: u8) -> Result<u8, Ad5933Error<I2C::Error>> {
        let mut buf = [0u8; 1];
        self.bus.write_read(AD5933_ADDR, &[reg], &mut buf)?;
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
            // After start, data is ready; return real=0x1234, imag=0x9ABC.
            regs[REG_STATUS as usize] = 0x02;
            let r = 0x1234u16;
            let i = 0x9ABCu16;
            regs[REG_REAL as usize] = (r & 0xFF) as u8;
            regs[REG_REAL as usize + 1] = (r >> 8) as u8;
            regs[REG_IMAG as usize] = (i & 0xFF) as u8;
            regs[REG_IMAG as usize + 1] = (i >> 8) as u8;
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
    fn programs_sweep_and_reads_result() {
        let mut dev = Ad5933::new(MockBus::new());
        dev.reset().unwrap();
        dev.set_start_frequency(0x0F_0000).unwrap();
        dev.set_frequency_increment(0x000_100).unwrap();
        dev.set_num_increments(100).unwrap();
        dev.start_sweep().unwrap();
        assert!(dev.data_ready().unwrap());
        assert_eq!(dev.read_result().unwrap(), (0x1234, 0x9ABCu16 as i16));
    }

    #[test]
    fn reading_before_start_fails() {
        let mut dev = Ad5933::new(MockBus::new());
        assert!(matches!(
            dev.read_result(),
            Err(Ad5933Error::SweepNotStarted)
        ));
    }
}
