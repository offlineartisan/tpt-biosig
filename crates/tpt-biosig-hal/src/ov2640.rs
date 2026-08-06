//! OV2640 camera sensor driver (SCCB/I2C configuration + DVP capture trigger).
//!
//! SCCB is electrically I2C; this driver reuses `embedded_hal::i2c::I2c` for the
//! register programming and models the DVP frame capture as a trigger bit. It is
//! `#![no_std]`-compatible and verifiable with an in-memory mock bus. The actual
//! pixel DMA is performed by the ISP/DVP peripheral and is out of scope here.

use embedded_hal::i2c::{self, I2c};

/// 7-bit SCCB address of the OV2640.
pub const OV2640_ADDR: u8 = 0x30;

// Selected registers.
const REG_PID: u8 = 0x0A; // product ID high
const REG_VER: u8 = 0x0B; // product ID low
const REG_COM7: u8 = 0x12; // format/reset
const REG_COM10: u8 = 0x15; // timing/polarity

/// Driver errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ov2640Error<E> {
    /// Underlying I2C bus error.
    Bus(E),
    /// Product ID did not match OV2640.
    BadId(u16),
}

impl<E: i2c::Error> From<E> for Ov2640Error<E> {
    fn from(e: E) -> Self {
        Ov2640Error::Bus(e)
    }
}

/// OV2640 driver generic over an I2C bus.
pub struct Ov2640<I2C> {
    bus: I2C,
}

impl<I2C> Ov2640<I2C>
where
    I2C: I2c,
{
    /// Wrap an I2C bus and verify the sensor identity.
    pub fn new(bus: I2C) -> Result<Self, Ov2640Error<I2C::Error>> {
        let mut dev = Self { bus };
        let pid = dev.read_reg(REG_PID)? as u16;
        let ver = dev.read_reg(REG_VER)? as u16;
        let id = (pid << 8) | ver;
        if id != 0x2642 {
            return Err(Ov2640Error::BadId(id));
        }
        Ok(dev)
    }

    /// Apply the default UXGA/RGB565 configuration table.
    pub fn configure(&mut self) -> Result<(), Ov2640Error<I2C::Error>> {
        // Minimal, illustrative table: reset, RGB mode, vsync polarity.
        self.write_reg(REG_COM7, 0x80)?; // reset to defaults
        self.write_reg(REG_COM7, 0x00)?; // RGB
        self.write_reg(REG_COM10, 0x02)?; // HREF edge
        Ok(())
    }

    /// Trigger a single-frame capture (sets the snapshot bit in COM7).
    pub fn trigger_capture(&mut self) -> Result<(), Ov2640Error<I2C::Error>> {
        self.write_reg(REG_COM7, 0x01) // snapshot bit
    }

    fn write_reg(&mut self, reg: u8, val: u8) -> Result<(), Ov2640Error<I2C::Error>> {
        self.bus
            .write(OV2640_ADDR, &[reg, val])
            .map_err(Ov2640Error::from)
    }

    fn read_reg(&mut self, reg: u8) -> Result<u8, Ov2640Error<I2C::Error>> {
        let mut buf = [0u8; 1];
        self.bus
            .write_read(OV2640_ADDR, &[reg], &mut buf)
            .map_err(Ov2640Error::from)?;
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
            regs[REG_PID as usize] = 0x26;
            regs[REG_VER as usize] = 0x42;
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
    fn verifies_id_and_configures() {
        let mut dev = Ov2640::new(MockBus::new()).unwrap();
        dev.configure().unwrap();
        dev.trigger_capture().unwrap();
        assert_eq!(dev.bus.regs[REG_COM7 as usize], 0x01);
    }

    #[test]
    fn rejects_wrong_id() {
        let mut bus = MockBus::new();
        bus.regs[REG_PID as usize] = 0x00;
        assert!(matches!(Ov2640::new(bus), Err(Ov2640Error::BadId(_))));
    }
}
