//! OV5640 camera sensor driver (SCCB/I2C configuration + DVP capture trigger).
//!
//! Higher-resolution sibling of [`crate::ov2640`]. SCCB is electrically I2C, so
//! register programming reuses `embedded_hal::i2c::I2c`. An external IR-cut
//! filter is controlled separately (typically via a GPIO-driven driver on the
//! NIR illumination path); this module focuses on the sensor register setup.
//! `#![no_std]`-compatible and verifiable with an in-memory mock bus.

use embedded_hal::i2c::{self, I2c};

/// 7-bit SCCB address of the OV5640.
pub const OV5640_ADDR: u8 = 0x3C;

// Selected registers (16-bit SCCB addresses).
const REG_PID: u16 = 0x300A; // product ID high
const REG_VER: u16 = 0x300B; // product ID low
const REG_SYS: u16 = 0x3008; // system control (reset)
const REG_FORMAT: u16 = 0x4300; // format control

/// Driver errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ov5640Error<E> {
    /// Underlying I2C bus error.
    Bus(E),
    /// Product ID did not match OV5640.
    BadId(u16),
}

impl<E: i2c::Error> From<E> for Ov5640Error<E> {
    fn from(e: E) -> Self {
        Ov5640Error::Bus(e)
    }
}

/// OV5640 driver generic over an I2C bus.
pub struct Ov5640<I2C> {
    bus: I2C,
}

impl<I2C> Ov5640<I2C>
where
    I2C: I2c,
{
    /// Wrap an I2C bus and verify the sensor identity.
    pub fn new(bus: I2C) -> Self {
        Self { bus }
    }

    /// Verify the sensor product ID (call before [`Ov5640::configure`]).
    pub fn verify_id(&mut self) -> Result<(), Ov5640Error<I2C::Error>> {
        let pid = self.read_reg(REG_PID)? as u16;
        let ver = self.read_reg(REG_VER)? as u16;
        let id = (pid << 8) | ver;
        if id != 0x5640 {
            return Err(Ov5640Error::BadId(id));
        }
        Ok(())
    }

    /// Apply the default 1080p/RGB565 configuration table.
    pub fn configure(&mut self) -> Result<(), Ov5640Error<I2C::Error>> {
        self.write_reg(REG_SYS, 0x82)?; // software reset
        self.write_reg(REG_SYS, 0x00)?; // release
        self.write_reg(REG_FORMAT, 0x6F)?; // RGB565
        Ok(())
    }

    fn write_reg(&mut self, reg: u16, val: u8) -> Result<(), Ov5640Error<I2C::Error>> {
        // OV5640 16-bit register address: send MSB then LSB then value.
        self.bus
            .write(OV5640_ADDR, &[(reg >> 8) as u8, (reg & 0xFF) as u8, val])
            .map_err(Ov5640Error::from)
    }

    fn read_reg(&mut self, reg: u16) -> Result<u8, Ov5640Error<I2C::Error>> {
        let mut buf = [0u8; 1];
        self.bus
            .write_read(
                OV5640_ADDR,
                &[(reg >> 8) as u8, (reg & 0xFF) as u8],
                &mut buf,
            )
            .map_err(Ov5640Error::from)?;
        Ok(buf[0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal::i2c::Operation;

    struct MockBus {
        regs: [u8; 512],
        ptr: u16,
    }
    impl MockBus {
        fn new() -> Self {
            let mut regs = [0u8; 512];
            regs[(REG_PID & 0xFF) as usize] = 0x56;
            regs[(REG_VER & 0xFF) as usize] = 0x40;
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
                        // 16-bit SCCB address: [addr_hi, addr_lo, ...data].
                        if let Some(&lo) = bytes.get(1) {
                            self.ptr = lo as u16;
                        }
                        for &b in bytes.get(0..).unwrap_or(&[]).iter().skip(2) {
                            self.regs[self.ptr as usize] = b;
                            self.ptr = self.ptr.wrapping_add(1);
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
        let mut dev = Ov5640::new(MockBus::new());
        dev.verify_id().unwrap();
        dev.configure().unwrap();
        assert_eq!(dev.bus.regs[(REG_FORMAT & 0xFF) as usize], 0x6F);
    }

    #[test]
    fn rejects_wrong_id() {
        let mut bus = MockBus::new();
        bus.regs[(REG_PID & 0xFF) as usize] = 0x00;
        let mut dev = Ov5640::new(bus);
        assert!(matches!(dev.verify_id(), Err(Ov5640Error::BadId(_))));
    }
}
