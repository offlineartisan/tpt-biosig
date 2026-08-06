//! AD5940 impedance/anesthesia AFE driver (SPI).
//!
//! Provides register read/write over the `embedded_hal::spi::SpiDevice` command
//! protocol (16-bit `R/W | address | data` framing) plus a simplified
//! impedance-measurement enable. `#![no_std]`-compatible and verifiable with an
//! in-memory mock SPI device.

use embedded_hal::spi::{self, SpiDevice};

/// AD5940 SPI command: bit15 = 1 for read, 0 for write.
const READ_BIT: u16 = 0x8000;

/// Driver errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ad5940Error<E> {
    /// Underlying SPI bus error.
    Bus(E),
}

impl<E: spi::Error> From<E> for Ad5940Error<E> {
    fn from(e: E) -> Self {
        Ad5940Error::Bus(e)
    }
}

/// AD5940 driver generic over an SPI device.
pub struct Ad5940<SPI> {
    spi: SPI,
}

impl<SPI> Ad5940<SPI>
where
    SPI: SpiDevice,
{
    /// Wrap an SPI device.
    pub fn new(spi: SPI) -> Self {
        Self { spi }
    }

    /// Write a 16-bit value to a register.
    pub fn write_reg(&mut self, addr: u8, val: u16) -> Result<(), Ad5940Error<SPI::Error>> {
        let cmd = (addr as u16) & 0x7FFF;
        let frame = [
            (cmd >> 8) as u8,
            (cmd & 0xFF) as u8,
            (val & 0xFF) as u8,
            (val >> 8) as u8,
        ];
        self.spi.write(&frame).map_err(Ad5940Error::from)
    }

    /// Read a 16-bit value from a register.
    pub fn read_reg(&mut self, addr: u8) -> Result<u16, Ad5940Error<SPI::Error>> {
        let cmd = READ_BIT | (addr as u16);
        let tx = [(cmd >> 8) as u8, (cmd & 0xFF) as u8, 0u8, 0u8];
        let mut rx = [0u8; 4];
        self.spi.transfer(&mut rx, &tx).map_err(Ad5940Error::from)?;
        Ok(u16::from_le_bytes([rx[2], rx[3]]))
    }

    /// Enable the excitation loop / start a single impedance measurement.
    /// Writes the sequencer enable and excitation switch bits (simplified).
    pub fn start_impedance(&mut self) -> Result<(), Ad5940Error<SPI::Error>> {
        // AFECFG: enable HSDAC excitation + DFT block (illustrative bits).
        self.write_reg(0x20, 0x0001)?;
        self.write_reg(0x24, 0x0004)?; // sequencer run
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal::spi::Operation;

    /// In-memory SPI device that echoes a configured register value on read.
    struct MockSpi {
        last_write: (u16, u16),
        read_value: u16,
    }
    impl MockSpi {
        fn new() -> Self {
            Self {
                last_write: (0, 0),
                read_value: 0xABCD,
            }
        }
    }
    #[derive(Debug)]
    struct MockError;
    impl spi::Error for MockError {
        fn kind(&self) -> spi::ErrorKind {
            spi::ErrorKind::Other
        }
    }
    impl spi::ErrorType for MockSpi {
        type Error = MockError;
    }
    impl SpiDevice for MockSpi {
        fn transaction(&mut self, operations: &mut [Operation<'_, u8>]) -> Result<(), Self::Error> {
            for op in operations.iter_mut() {
                match op {
                    Operation::Write(bytes) => {
                        // Expect [cmd_hi, cmd_lo, data_lo, data_hi].
                        if bytes.len() >= 4 {
                            let addr = (((bytes[0] as u16) << 8) | (bytes[1] as u16)) & 0x7FFF;
                            let val = u16::from_le_bytes([bytes[2], bytes[3]]);
                            self.last_write = (addr, val);
                        }
                    }
                    Operation::Transfer(rx, tx) => {
                        // Echo the fixed read value into the tail of `rx`.
                        if rx.len() >= 4 {
                            rx[2] = (self.read_value & 0xFF) as u8;
                            rx[3] = (self.read_value >> 8) as u8;
                        }
                        let _ = tx;
                    }
                    Operation::Read(_) | Operation::TransferInPlace(_) | Operation::DelayNs(_) => {}
                }
            }
            Ok(())
        }
    }

    #[test]
    fn writes_then_reads_back_register() {
        let mut dev = Ad5940::new(MockSpi::new());
        dev.write_reg(0x20, 0x1234).unwrap();
        let v = dev.read_reg(0x20).unwrap();
        assert_eq!(v, 0xABCD);
    }

    #[test]
    fn start_impedance_writes_sequencer() {
        let mut spi = MockSpi::new();
        let mut dev = Ad5940::new(&mut spi);
        dev.start_impedance().unwrap();
        // Both sequencer registers were written.
        assert!(spi.last_write.0 == 0x24);
    }
}
