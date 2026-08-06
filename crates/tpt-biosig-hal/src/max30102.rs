//! MAX30102 PPG optical heart-rate / SpO2 front-end driver (I2C).
//!
//! Implements FIFO polling, SPO2 mode configuration, and LED current
//! programming against the `embedded_hal::i2c::I2c` trait so it is
//! `#![no_std]`-compatible and verifiable with an in-memory mock bus.

use embedded_hal::i2c::{self, I2c};

/// 7-bit I2C address of the MAX30102.
pub const MAX30102_ADDR: u8 = 0x57;

// Register map (selected fields).
const REG_FIFO_WR_PTR: u8 = 0x02;
const REG_FIFO_RD_PTR: u8 = 0x04;
const REG_FIFO_DATA: u8 = 0x06;
const REG_MODE_CONFIG: u8 = 0x09;
const REG_SPO2_CONFIG: u8 = 0x0A;
const REG_LED1_PA: u8 = 0x0C; // LED1 = Red
const REG_LED2_PA: u8 = 0x0D; // LED2 = IR

/// Driver errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Max30102Error<E> {
    /// Underlying I2C bus error.
    Bus(E),
    /// FIFO overflowed; data was lost.
    FifoOverflow,
}

impl<E: i2c::Error> From<E> for Max30102Error<E> {
    fn from(e: E) -> Self {
        Max30102Error::Bus(e)
    }
}

/// MAX30102 driver generic over an I2C bus.
pub struct Max30102<I2C> {
    bus: I2C,
}

impl<I2C> Max30102<I2C>
where
    I2C: I2c,
{
    /// Wrap an I2C bus. Call [`Max30102::configure_spo2`] before sampling.
    pub fn new(bus: I2C) -> Self {
        Self { bus }
    }

    /// Put the device into SPO2 (Red + IR) acquisition mode.
    pub fn configure_spo2(&mut self) -> Result<(), Max30102Error<I2C::Error>> {
        // MODE = 0b011 (SPO2), SHDN = 0.
        self.write_reg(REG_MODE_CONFIG, 0x03)?;
        // SPO2_ADC_RGE = 0b01 (4096 nA), SPO2_SR = 0b001 (200 Hz),
        // LED_PW = 0b11 (411 us, 18-bit).
        self.write_reg(REG_SPO2_CONFIG, 0b0010_0101)?;
        Ok(())
    }

    /// Set LED drive currents (0..255 -> ~0..50 mA, ~0.2 mA/LSB).
    pub fn set_led_current(
        &mut self,
        red_ma: u8,
        ir_ma: u8,
    ) -> Result<(), Max30102Error<I2C::Error>> {
        self.write_reg(REG_LED1_PA, red_ma)?;
        self.write_reg(REG_LED2_PA, ir_ma)?;
        Ok(())
    }

    /// Number of unread samples in the FIFO.
    pub fn available(&mut self) -> Result<u8, Max30102Error<I2C::Error>> {
        let wr = self.read_reg(REG_FIFO_WR_PTR)?;
        let rd = self.read_reg(REG_FIFO_RD_PTR)?;
        Ok((wr.wrapping_sub(rd)) & 0x1F)
    }

    /// Read one Red/IR sample pair (18-bit each) from the FIFO.
    /// Returns `Ok(None)` when the FIFO is empty.
    pub fn read_sample(&mut self) -> Result<Option<(u32, u32)>, Max30102Error<I2C::Error>> {
        if self.available()? == 0 {
            return Ok(None);
        }
        let mut buf = [0u8; 6];
        self.bus
            .write_read(MAX30102_ADDR, &[REG_FIFO_DATA], &mut buf)?;
        let red = ((buf[0] as u32) << 16) | ((buf[1] as u32) << 8) | (buf[2] as u32);
        let ir = ((buf[3] as u32) << 16) | ((buf[4] as u32) << 8) | (buf[5] as u32);
        Ok(Some((red, ir)))
    }

    fn write_reg(&mut self, reg: u8, val: u8) -> Result<(), Max30102Error<I2C::Error>> {
        self.bus
            .write(MAX30102_ADDR, &[reg, val])
            .map_err(Max30102Error::from)
    }

    fn read_reg(&mut self, reg: u8) -> Result<u8, Max30102Error<I2C::Error>> {
        let mut buf = [0u8; 1];
        self.bus
            .write_read(MAX30102_ADDR, &[reg], &mut buf)
            .map_err(Max30102Error::from)?;
        Ok(buf[0])
    }
}

#[cfg(test)]
impl<I2C> Max30102<I2C> {
    /// Test-only accessor to the underlying bus.
    pub fn bus(&self) -> &I2C {
        &self.bus
    }
}

// ---------------------------------------------------------------------------
// Mock I2C bus for host-side unit tests (no hardware required).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal::i2c::Operation;

    /// In-memory register map emulating a MAX30102.
    struct MockBus {
        regs: [u8; 128],
        ptr: u8,
    }

    impl MockBus {
        fn new() -> Self {
            let mut regs = [0u8; 128];
            // Pretend one sample is already in the FIFO: Red=0x12345, IR=0x6789A.
            let sample = [0x01u8, 0x23, 0x45, 0x06, 0x78, 0x9A];
            regs[REG_FIFO_DATA as usize..REG_FIFO_DATA as usize + 6].copy_from_slice(&sample);
            // FIFO write pointer one ahead of read pointer -> 1 sample available.
            regs[REG_FIFO_WR_PTR as usize] = 1;
            regs[REG_FIFO_RD_PTR as usize] = 0;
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
    fn reads_a_sample_from_fifo() {
        let mut dev = Max30102::new(MockBus::new());
        assert_eq!(dev.available().unwrap(), 1);
        let sample = dev.read_sample().unwrap();
        assert_eq!(sample, Some((0x012345, 0x06789A)));
    }

    #[test]
    fn empty_fifo_returns_none() {
        let mut bus = MockBus::new();
        bus.regs[REG_FIFO_WR_PTR as usize] = 0; // wr == rd -> empty
        let mut dev = Max30102::new(bus);
        assert_eq!(dev.read_sample().unwrap(), None);
    }

    #[test]
    fn configures_mode_and_leds() {
        let mut dev = Max30102::new(MockBus::new());
        dev.configure_spo2().unwrap();
        dev.set_led_current(0x20, 0x20).unwrap();
        let regs = &dev.bus().regs;
        assert_eq!(regs[REG_MODE_CONFIG as usize], 0x03);
        assert_eq!(regs[REG_LED1_PA as usize], 0x20);
        assert_eq!(regs[REG_LED2_PA as usize], 0x20);
    }
}
