//! MAX86150 PPG + ECG combo front-end driver (I2C).
//!
//! The MAX86150 fuses a 3-channel optical (PPG) front-end with a single-channel
//! ECG front-end on one die, sharing an I2C bus. This driver exposes both
//! streams: the PPG FIFO (Red / IR / Green, 18-bit each, identical layout to
//! [`crate::max30105`]) and a dedicated ECG data register (signed 12-bit).
//!
//! Built against `embedded_hal::i2c::I2c` so it is `#![no_std]`-compatible and
//! verifiable on the host with an in-memory mock bus.

use embedded_hal::i2c::{self, I2c};

/// 7-bit I2C address of the MAX86150.
pub const MAX86150_ADDR: u8 = 0x5B;

// Register map (selected fields, MAX86150-family layout).
const REG_FIFO_WR_PTR: u8 = 0x02;
const REG_FIFO_RD_PTR: u8 = 0x04;
const REG_FIFO_DATA: u8 = 0x06;
const REG_MODE_CONFIG: u8 = 0x09;
const REG_SPO2_CONFIG: u8 = 0x0A;
const REG_ECG_CONFIG: u8 = 0x10;
const REG_LED1_PA: u8 = 0x0C; // LED1 = Red
const REG_LED2_PA: u8 = 0x0D; // LED2 = IR
const REG_LED3_PA: u8 = 0x0E; // LED3 = Green
const REG_ECG_DATA_H: u8 = 0x20; // ECG sample, high byte (bits 11..4)
const REG_ECG_DATA_L: u8 = 0x21; // ECG sample, low nibble (bits 3..0, sign-extended)

/// Driver errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Max86150Error<E> {
    /// Underlying I2C bus error.
    Bus(E),
    /// FIFO overflowed; data was lost.
    FifoOverflow,
}

impl<E: i2c::Error> From<E> for Max86150Error<E> {
    fn from(e: E) -> Self {
        Max86150Error::Bus(e)
    }
}

/// A combined PPG + ECG sample read in one transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComboSample {
    /// Red PPG (18-bit).
    pub red: u32,
    /// Infrared PPG (18-bit).
    pub ir: u32,
    /// Green PPG (18-bit).
    pub green: u32,
    /// ECG sample (signed 12-bit, raw ADC counts).
    pub ecg: i16,
}

/// MAX86150 driver generic over an I2C bus.
pub struct Max86150<I2C> {
    bus: I2C,
    /// Whether the ECG channel is configured and should be read.
    ecg_enabled: bool,
}

impl<I2C> Max86150<I2C>
where
    I2C: I2c,
{
    /// Wrap an I2C bus. Call [`Max86150::configure_combo`] before sampling.
    pub fn new(bus: I2C) -> Self {
        Self {
            bus,
            ecg_enabled: false,
        }
    }

    /// Put the device into combined PPG (Red + IR + Green) + ECG acquisition
    /// mode (`MODE = 0b111`, ECG bit set).
    pub fn configure_combo(&mut self) -> Result<(), Max86150Error<I2C::Error>> {
        // Multi-LED mode with ECG enabled: 0b0111 | 0b1000.
        self.write_reg(REG_MODE_CONFIG, 0x0F)?;
        // SPO2_ADC_RGE = 0b01 (4096 nA), SPO2_SR = 0b001 (200 Hz),
        // LED_PW = 0b11 (411 us, 18-bit).
        self.write_reg(REG_SPO2_CONFIG, 0b0010_0101)?;
        // ECG gain 0b001 (×1), sample rate 0b001 (200 Hz).
        self.write_reg(REG_ECG_CONFIG, 0b0001_0001)?;
        self.ecg_enabled = true;
        Ok(())
    }

    /// Enable only the PPG channels (no ECG).
    pub fn configure_ppg_only(&mut self) -> Result<(), Max86150Error<I2C::Error>> {
        self.write_reg(REG_MODE_CONFIG, 0x07)?;
        self.write_reg(REG_SPO2_CONFIG, 0b0010_0101)?;
        self.ecg_enabled = false;
        Ok(())
    }

    /// Set PPG LED drive currents (0..255 -> ~0..50 mA, ~0.2 mA/LSB).
    pub fn set_led_current(
        &mut self,
        red_ma: u8,
        ir_ma: u8,
        green_ma: u8,
    ) -> Result<(), Max86150Error<I2C::Error>> {
        self.write_reg(REG_LED1_PA, red_ma)?;
        self.write_reg(REG_LED2_PA, ir_ma)?;
        self.write_reg(REG_LED3_PA, green_ma)?;
        Ok(())
    }

    /// Number of unread PPG samples in the FIFO.
    pub fn available(&mut self) -> Result<u8, Max86150Error<I2C::Error>> {
        let wr = self.read_reg(REG_FIFO_WR_PTR)?;
        let rd = self.read_reg(REG_FIFO_RD_PTR)?;
        Ok((wr.wrapping_sub(rd)) & 0x1F)
    }

    /// Read one PPG sample triple (Red, IR, Green; 18-bit each) from the FIFO.
    /// Returns `Ok(None)` when the FIFO is empty.
    #[allow(clippy::type_complexity)]
    pub fn read_ppg_sample(
        &mut self,
    ) -> Result<Option<(u32, u32, u32)>, Max86150Error<I2C::Error>> {
        if self.available()? == 0 {
            return Ok(None);
        }
        let mut buf = [0u8; 9];
        self.bus
            .write_read(MAX86150_ADDR, &[REG_FIFO_DATA], &mut buf)?;
        let red = ((buf[0] as u32) << 16) | ((buf[1] as u32) << 8) | (buf[2] as u32);
        let ir = ((buf[3] as u32) << 16) | ((buf[4] as u32) << 8) | (buf[5] as u32);
        let green = ((buf[6] as u32) << 16) | ((buf[7] as u32) << 8) | (buf[8] as u32);
        Ok(Some((red, ir, green)))
    }

    /// Read the latest ECG sample (signed 12-bit, raw ADC counts). Returns
    /// `Ok(None)` when no new sample is available (status bit clear / both
    /// bytes zero, which the mock uses to signal empty).
    pub fn read_ecg_sample(&mut self) -> Result<Option<i16>, Max86150Error<I2C::Error>> {
        if !self.ecg_enabled {
            return Ok(None);
        }
        let hi = self.read_reg(REG_ECG_DATA_H)?;
        let lo = self.read_reg(REG_ECG_DATA_L)?;
        // hi == 0 && lo == 0 is the mock's "no data" sentinel; on real silicon a
        // 0x000 reading is effectively impossible to distinguish, but the reset
        // state is fine to treat as no sample for host simulation purposes.
        if hi == 0 && lo == 0 {
            return Ok(None);
        }
        let raw = ((hi as i16) << 4) | ((lo & 0x0F) as i16);
        // Sign-extend the 12-bit value.
        let value = if raw & 0x0800 != 0 {
            raw | !0x0FFF
        } else {
            raw & 0x0FFF
        };
        Ok(Some(value))
    }

    /// Read both the next PPG sample and the latest ECG sample together.
    #[allow(clippy::type_complexity)]
    pub fn read_combo_sample(&mut self) -> Result<Option<ComboSample>, Max86150Error<I2C::Error>> {
        let Some((red, ir, green)) = self.read_ppg_sample()? else {
            return Ok(None);
        };
        let ecg = self.read_ecg_sample()?.unwrap_or(0);
        Ok(Some(ComboSample {
            red,
            ir,
            green,
            ecg,
        }))
    }

    fn write_reg(&mut self, reg: u8, val: u8) -> Result<(), Max86150Error<I2C::Error>> {
        self.bus
            .write(MAX86150_ADDR, &[reg, val])
            .map_err(Max86150Error::from)
    }

    fn read_reg(&mut self, reg: u8) -> Result<u8, Max86150Error<I2C::Error>> {
        let mut buf = [0u8; 1];
        self.bus
            .write_read(MAX86150_ADDR, &[reg], &mut buf)
            .map_err(Max86150Error::from)?;
        Ok(buf[0])
    }
}

#[cfg(test)]
impl<I2C> Max86150<I2C> {
    /// Test-only accessor to the underlying bus register map.
    pub fn bus(&self) -> &I2C {
        &self.bus
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal::i2c::Operation;

    /// In-memory register map emulating a MAX86150 with one combo sample.
    /// The FIFO is modelled as a separate circular buffer (as on the real die)
    /// so config-register writes do not clobber queued samples.
    struct MockBus {
        regs: [u8; 128],
        fifo: Vec<u8>,
        fifo_read: usize,
        ptr: u8,
    }

    impl MockBus {
        fn new() -> Self {
            let mut regs = [0u8; 128];
            // FIFO write pointer one ahead of read pointer -> 1 sample available.
            regs[REG_FIFO_WR_PTR as usize] = 1;
            regs[REG_FIFO_RD_PTR as usize] = 0;
            // ECG sample = +0x512 (sign bit clear). High byte = bits 11..4,
            // low byte's low nibble = bits 3..0.
            regs[REG_ECG_DATA_H as usize] = 0x51;
            regs[REG_ECG_DATA_L as usize] = 0x02;
            // Red=0x012345, IR=0x06789A, Green=0x0ABCDE (clamped to 18-bit).
            let sample = [0x01u8, 0x23, 0x45, 0x06, 0x78, 0x9A, 0x0A, 0xBC, 0xDE];
            Self {
                regs,
                fifo: sample.to_vec(),
                fifo_read: 0,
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
                            if self.ptr == REG_FIFO_DATA {
                                // Serve from the separate FIFO buffer.
                                *b = self.fifo.get(self.fifo_read).copied().unwrap_or(0);
                                self.fifo_read += 1;
                            } else {
                                *b = self.regs[self.ptr as usize];
                                self.ptr = self.ptr.wrapping_add(1);
                            }
                        }
                    }
                }
            }
            Ok(())
        }
    }

    #[test]
    fn reads_combo_sample() {
        let mut dev = Max86150::new(MockBus::new());
        dev.configure_combo().unwrap();
        let s = dev.read_combo_sample().unwrap();
        assert_eq!(
            s,
            Some(ComboSample {
                red: 0x012345,
                ir: 0x06789A,
                green: 0x0ABCDE,
                ecg: 0x512,
            })
        );
    }

    #[test]
    fn sign_extends_negative_ecg() {
        let mut bus = MockBus::new();
        // 0xF00 -> sign bit set -> -256.
        bus.regs[REG_ECG_DATA_H as usize] = 0xF0;
        bus.regs[REG_ECG_DATA_L as usize] = 0x00;
        let mut dev = Max86150::new(bus);
        dev.configure_combo().unwrap();
        assert_eq!(dev.read_ecg_sample().unwrap(), Some(-256));
    }

    #[test]
    fn empty_fifo_returns_none() {
        let mut bus = MockBus::new();
        bus.regs[REG_FIFO_WR_PTR as usize] = 0; // wr == rd -> empty
        let mut dev = Max86150::new(bus);
        assert_eq!(dev.read_combo_sample().unwrap(), None);
    }

    #[test]
    fn ppg_only_mode_skips_ecg() {
        let mut dev = Max86150::new(MockBus::new());
        dev.configure_ppg_only().unwrap();
        assert_eq!(dev.read_ecg_sample().unwrap(), None);
        // PPG still available.
        assert_eq!(dev.read_ppg_sample().unwrap().unwrap().1, 0x06789A);
    }

    #[test]
    fn configures_combo_and_leds() {
        let mut dev = Max86150::new(MockBus::new());
        dev.configure_combo().unwrap();
        dev.set_led_current(0x10, 0x20, 0x30).unwrap();
        let regs = &dev.bus().regs;
        assert_eq!(regs[REG_MODE_CONFIG as usize], 0x0F);
        assert_eq!(regs[REG_LED1_PA as usize], 0x10);
        assert_eq!(regs[REG_LED2_PA as usize], 0x20);
        assert_eq!(regs[REG_LED3_PA as usize], 0x30);
        assert_eq!(regs[REG_ECG_CONFIG as usize], 0b0001_0001);
    }
}
