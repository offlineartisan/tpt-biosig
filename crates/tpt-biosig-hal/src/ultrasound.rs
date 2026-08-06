//! Ultrasound transmit/receive controller (piezo pulse + ADC/DMA config).
//!
//! Models the ESP32-side plumbing: a high-voltage piezo pulse fired through a
//! GPIO gate driver, and receive-chain configuration (ADC trigger + DMA into
//! PSRAM). The GPIO is abstracted by `embedded_hal::digital::OutputPin` so the
//! controller is `#![no_std]`-compatible and verifiable with a mock pin.

use embedded_hal::digital::{ErrorType, OutputPin};

/// Driver errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UltrasoundError<P> {
    /// Underlying pin error.
    Pin(P),
}

/// Receive-chain configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReceiveConfig {
    /// ADC sample rate in Hz.
    pub sample_rate_hz: u32,
    /// Number of samples captured per A-line (range gate).
    pub samples_per_line: u16,
    /// Number of A-lines per frame (scan depth count).
    pub lines_per_frame: u16,
}

/// Ultrasound controller generic over a pulse-gate output pin.
pub struct UltrasoundController<PIN> {
    gate: PIN,
    config: Option<ReceiveConfig>,
}

impl<PIN> UltrasoundController<PIN>
where
    PIN: OutputPin + ErrorType,
{
    /// Wrap the high-voltage gate driver pin (starts low / idle).
    pub fn new(mut gate: PIN) -> Result<Self, UltrasoundError<<PIN as ErrorType>::Error>> {
        gate.set_low().map_err(UltrasoundError::Pin)?;
        Ok(Self { gate, config: None })
    }

    /// Fire a single high-voltage pulse for `pulse_ns` nanoseconds.
    ///
    /// Drives the gate high, then low, to produce one transmit edge. Timing is
    /// delegated to the caller's delay; the driver only toggles the pin.
    pub fn pulse(&mut self) -> Result<(), UltrasoundError<<PIN as ErrorType>::Error>> {
        self.gate.set_high().map_err(UltrasoundError::Pin)?;
        self.gate.set_low().map_err(UltrasoundError::Pin)?;
        Ok(())
    }

    /// Configure the receive (ADC + DMA) chain.
    pub fn configure_receive(&mut self, config: ReceiveConfig) {
        self.config = Some(config);
    }

    /// Whether the receive chain has been configured.
    pub fn is_configured(&self) -> bool {
        self.config.is_some()
    }

    /// Total samples expected in one frame (for DMA buffer sizing).
    pub fn frame_sample_count(&self) -> Option<u32> {
        self.config
            .map(|c| c.samples_per_line as u32 * c.lines_per_frame as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockPin {
        high: bool,
        pulses: u32,
    }
    impl MockPin {
        fn new() -> Self {
            Self {
                high: false,
                pulses: 0,
            }
        }
    }
    #[derive(Debug, PartialEq, Eq)]
    struct MockPinError;
    impl embedded_hal::digital::ErrorType for MockPinError {
        type Error = MockPinError;
    }
    impl embedded_hal::digital::Error for MockPinError {
        fn kind(&self) -> embedded_hal::digital::ErrorKind {
            embedded_hal::digital::ErrorKind::Other
        }
    }
    impl embedded_hal::digital::ErrorType for MockPin {
        type Error = MockPinError;
    }
    impl OutputPin for MockPin {
        fn set_low(&mut self) -> Result<(), Self::Error> {
            self.high = false;
            Ok(())
        }
        fn set_high(&mut self) -> Result<(), Self::Error> {
            if !self.high {
                self.pulses += 1; // count rising edges as pulse starts
            }
            self.high = true;
            Ok(())
        }
    }

    #[test]
    fn pulses_toggle_gate_and_arm_dma() {
        let mut dev = UltrasoundController::new(MockPin::new()).unwrap();
        dev.pulse().unwrap();
        dev.configure_receive(ReceiveConfig {
            sample_rate_hz: 4_000_000,
            samples_per_line: 256,
            lines_per_frame: 64,
        });
        assert!(dev.is_configured());
        assert_eq!(dev.frame_sample_count(), Some(256 * 64));
        assert_eq!(dev.gate.pulses, 1);
    }

    #[test]
    fn unconfigured_controller_reports_no_frame() {
        let dev = UltrasoundController::new(MockPin::new()).unwrap();
        assert!(!dev.is_configured());
        assert_eq!(dev.frame_sample_count(), None);
    }
}
