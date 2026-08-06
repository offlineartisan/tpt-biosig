//! 850 nm / 940 nm near-infrared illumination driver (PWM).
//!
//! Controls two LED channels (850 nm and 940 nm) for NIR vein imaging and
//! SpO2. Intensity is driven via `embedded_hal::pwm::SetDutyCycle`. A single
//! `set_intensity` ramps the active wavelength and quenches the other to avoid
//! cross-talk during multi-wavelength StO2 capture.

use embedded_hal::pwm::SetDutyCycle;

/// Near-infrared illumination wavelengths used for vein imaging / StO2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wavelength {
    /// 850 nm (deoxygenated-haemoglobin sensitive).
    W850,
    /// 940 nm (oxygenated-haemoglobin sensitive).
    W940,
}

/// Dual-wavelength LED driver over two PWM channels.
pub struct NirLed<P850, P940> {
    led_850: P850,
    led_940: P940,
}

impl<P850, P940> NirLed<P850, P940>
where
    P850: SetDutyCycle,
    P940: SetDutyCycle,
{
    /// Create a driver from the two PWM channels (850 nm, 940 nm).
    pub fn new(led_850: P850, led_940: P940) -> Self {
        Self { led_850, led_940 }
    }

    /// Set both channels fully off (safe idle state).
    pub fn all_off(&mut self) -> Result<(), DualLedError<P850::Error, P940::Error>> {
        self.led_850
            .set_duty_cycle_fully_off()
            .map_err(DualLedError::W850)?;
        self.led_940
            .set_duty_cycle_fully_off()
            .map_err(DualLedError::W940)?;
        Ok(())
    }

    /// Drive a single wavelength at `percent` (0..=100) and turn the other off.
    pub fn set_active(
        &mut self,
        wavelength: Wavelength,
        percent: u8,
    ) -> Result<(), DualLedError<P850::Error, P940::Error>> {
        let pct = percent.min(100);
        match wavelength {
            Wavelength::W850 => {
                self.led_940
                    .set_duty_cycle_fully_off()
                    .map_err(DualLedError::W940)?;
                self.led_850
                    .set_duty_cycle_percent(pct)
                    .map_err(DualLedError::W850)?;
            }
            Wavelength::W940 => {
                self.led_850
                    .set_duty_cycle_fully_off()
                    .map_err(DualLedError::W850)?;
                self.led_940
                    .set_duty_cycle_percent(pct)
                    .map_err(DualLedError::W940)?;
            }
        }
        Ok(())
    }

    /// Alternating StO2 capture: drive `wavelength` at `percent` while keeping
    /// the other off. Returns the active wavelength for logging.
    pub fn strobe(
        &mut self,
        wavelength: Wavelength,
        percent: u8,
    ) -> Result<Wavelength, DualLedError<P850::Error, P940::Error>> {
        self.set_active(wavelength, percent)?;
        Ok(wavelength)
    }
}

/// Errors from either PWM channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DualLedError<E850, E940> {
    /// 850 nm channel error.
    W850(E850),
    /// 940 nm channel error.
    W940(E940),
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal::pwm::ErrorType;

    /// Records the last duty-cycle percentage written to each channel.
    struct MockPwm {
        last: u16,
        max: u16,
        off: bool,
    }

    impl MockPwm {
        fn new() -> Self {
            Self {
                last: 0,
                max: 255,
                off: true,
            }
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    struct MockPwmError;
    impl embedded_hal::pwm::Error for MockPwmError {
        fn kind(&self) -> embedded_hal::pwm::ErrorKind {
            embedded_hal::pwm::ErrorKind::Other
        }
    }
    impl ErrorType for MockPwm {
        type Error = MockPwmError;
    }
    impl SetDutyCycle for MockPwm {
        fn max_duty_cycle(&self) -> u16 {
            self.max
        }
        fn set_duty_cycle(&mut self, duty: u16) -> Result<(), Self::Error> {
            self.last = duty.min(self.max);
            self.off = duty == 0;
            Ok(())
        }
    }

    #[test]
    fn active_channel_drives_other_off() {
        let mut led = NirLed::new(MockPwm::new(), MockPwm::new());
        led.set_active(Wavelength::W940, 60).unwrap();
        // 850 off, 940 at 60% of 255 = 153.
        assert!(led.led_850.off);
        assert_eq!(led.led_940.last, 153);

        led.set_active(Wavelength::W850, 100).unwrap();
        assert!(led.led_940.off);
        assert_eq!(led.led_850.last, 255);
    }

    #[test]
    fn all_off_is_safe() {
        let mut led = NirLed::new(MockPwm::new(), MockPwm::new());
        led.set_active(Wavelength::W850, 80).unwrap();
        led.all_off().unwrap();
        assert!(led.led_850.off);
        assert!(led.led_940.off);
    }
}
