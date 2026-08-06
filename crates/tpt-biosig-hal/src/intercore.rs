//! ESP32-C6 → ESP32-S3 inter-core wake signaling.
//!
//! On the tpt-biosig board the low-power ESP32-C6 (sensor hub) wakes the
//! higher-power ESP32-S3 (imager / compute) either by strobing a dedicated GPIO
//! line or by sending a magic byte over the inter-MCU UART. This module provides
//! a portable abstraction, [`IntercoreWake`], generic over an
//! [`embedded_hal::digital::OutputPin`] (for the GPIO strobe) and a byte sink
//! ([`SerialByte`], for the UART command). It is `#![no_std]`-compatible and
//! verifiable on the host with in-memory mocks.
//!
//! The S3 firmware is expected to (a) arm the GPIO as a wake source and (b) poll
//! the UART for the magic byte [`WAKE_MAGIC`]; either signal alone is sufficient
//! to bring it out of light-sleep, matching the `WakeSource::Gpio` /
//! `WakeSource::Uart` cases in [`crate::power`].

use embedded_hal::digital::OutputPin;

/// Magic byte sent over the UART to request an S3 wake.
pub const WAKE_MAGIC: u8 = 0xA5;

/// Errors surfaced by [`IntercoreWake`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntercoreError<PinE, SerE> {
    /// GPIO strobe failed.
    Pin(PinE),
    /// UART command send failed.
    Serial(SerE),
}

/// Minimal byte-sink abstraction for the inter-MCU UART. Implemented for any
/// type that can push one byte (e.g. an `embedded_hal::serial::Write` adapter
/// or a ring buffer in the firmware).
pub trait SerialByte {
    /// Error type for a failed write.
    type Error;
    /// Send a single byte.
    fn write_byte(&mut self, b: u8) -> Result<(), Self::Error>;
}

/// A UART sink that does nothing — used when only the GPIO strobe is wired.
#[derive(Default, Clone, Copy, Debug)]
pub struct NoSerial;

impl SerialByte for NoSerial {
    type Error = core::convert::Infallible;
    fn write_byte(&mut self, _b: u8) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// Drives a wake signal to the ESP32-S3 from the ESP32-C6.
pub struct IntercoreWake<P, S = NoSerial> {
    pin: P,
    serial: S,
    /// How long (ms) the GPIO strobe is held high. Default 10 ms.
    hold_ms: u32,
}

impl<P, S> IntercoreWake<P, S> {
    /// Build a waker from a GPIO output pin and a UART byte sink.
    pub fn new(pin: P, serial: S) -> Self {
        Self {
            pin,
            serial,
            hold_ms: 10,
        }
    }

    /// Set the GPIO high-time for the strobe pulse (milliseconds).
    pub fn set_hold(&mut self, hold_ms: u32) {
        self.hold_ms = hold_ms;
    }

    /// GPIO hold time configured (ms).
    pub fn hold(&self) -> u32 {
        self.hold_ms
    }
}

impl<P, S> IntercoreWake<P, S>
where
    P: OutputPin,
    S: SerialByte,
{
    /// Assert the GPIO strobe (high), send the magic UART byte, then release the
    /// strobe (low). Both actions are best-effort: a pin or serial failure is
    /// returned, but a successful call guarantees the pin ends in the low state.
    pub fn wake(&mut self) -> Result<(), IntercoreError<P::Error, S::Error>> {
        self.pin.set_high().map_err(IntercoreError::Pin)?;
        self.serial
            .write_byte(WAKE_MAGIC)
            .map_err(IntercoreError::Serial)?;
        // The hold time would be honoured by a real delay provider here; the
        // portable abstraction only needs to guarantee a clean high→low edge.
        let _ = self.hold_ms;
        self.pin.set_low().map_err(IntercoreError::Pin)?;
        Ok(())
    }

    /// Send only the UART magic byte (no GPIO strobe).
    pub fn send_command(&mut self) -> Result<(), IntercoreError<P::Error, S::Error>> {
        self.serial
            .write_byte(WAKE_MAGIC)
            .map_err(IntercoreError::Serial)
    }

    /// Pulse only the GPIO strobe high→low.
    pub fn pulse(&mut self) -> Result<(), IntercoreError<P::Error, S::Error>> {
        self.pin.set_high().map_err(IntercoreError::Pin)?;
        self.pin.set_low().map_err(IntercoreError::Pin)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal::digital::ErrorType;

    /// Records GPIO transitions and the UART bytes sent.
    struct MockWake {
        pin_high: bool,
        pin_events: Vec<bool>,
        bytes: Vec<u8>,
    }
    impl MockWake {
        fn new() -> Self {
            Self {
                pin_high: false,
                pin_events: Vec::new(),
                bytes: Vec::new(),
            }
        }
    }
    #[derive(Debug, PartialEq, Eq)]
    struct MockErr;
    impl embedded_hal::digital::Error for MockErr {
        fn kind(&self) -> embedded_hal::digital::ErrorKind {
            embedded_hal::digital::ErrorKind::Other
        }
    }
    impl ErrorType for MockWake {
        type Error = MockErr;
    }
    impl OutputPin for MockWake {
        fn set_low(&mut self) -> Result<(), Self::Error> {
            self.pin_high = false;
            self.pin_events.push(false);
            Ok(())
        }
        fn set_high(&mut self) -> Result<(), Self::Error> {
            self.pin_high = true;
            self.pin_events.push(true);
            Ok(())
        }
    }
    impl SerialByte for MockWake {
        type Error = MockErr;
        fn write_byte(&mut self, b: u8) -> Result<(), Self::Error> {
            self.bytes.push(b);
            Ok(())
        }
    }

    #[test]
    fn wake_pulses_pin_and_sends_magic() {
        let mut w = IntercoreWake::new(MockWake::new(), MockWake::new());
        w.wake().unwrap();
        let pin = &w.pin;
        // high then low
        assert_eq!(pin.pin_events, vec![true, false]);
        assert!(!pin.pin_high);
        assert_eq!(w.serial.bytes, vec![WAKE_MAGIC]);
    }

    #[test]
    fn send_command_only_writes_byte() {
        let mut w = IntercoreWake::new(MockWake::new(), MockWake::new());
        w.send_command().unwrap();
        assert_eq!(w.serial.bytes, vec![WAKE_MAGIC]);
        assert!(w.pin.pin_events.is_empty());
    }

    #[test]
    fn pulse_toggles_pin() {
        let mut w = IntercoreWake::new(MockWake::new(), MockWake::new());
        w.pulse().unwrap();
        assert_eq!(w.pin.pin_events, vec![true, false]);
    }

    #[test]
    fn no_serial_wake_still_strobes() {
        let mut w = IntercoreWake::new(MockWake::new(), NoSerial);
        w.wake().unwrap();
        assert_eq!(w.pin.pin_events, vec![true, false]);
    }
}
