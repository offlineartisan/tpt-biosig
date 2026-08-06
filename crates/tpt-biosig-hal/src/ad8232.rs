//! AD8232 single-lead ECG analog front-end driver.
//!
//! Reads the AD8232 analog output through a generic ADC source and monitors
//! the LO+ / LO- leads-off digital indicators. The ADC abstraction is kept
//! local (`EcgAdc`) because `embedded-hal` 1.0 no longer ships an ADC trait;
//! concrete targets supply an implementation (e.g. an ESP ADC channel).

use embedded_hal::digital::InputPin;

/// Minimal analog source for the AD8232 `OUT` pin.
///
/// `embedded-hal` 1.0 removed the ADC trait, so we define a tiny abstraction
/// here: one conversion returning a raw `u16` count. A target HAL wraps its
/// ADC channel in this trait.
pub trait EcgAdc {
    /// Conversion error.
    type Error;
    /// Perform one conversion and return the raw digital value.
    fn read(&mut self) -> Result<u16, Self::Error>;
}

/// AD8232 driver generic over an ADC source and the two leads-off inputs.
pub struct Ad8232<A, LO> {
    adc: A,
    lo_plus: LO,
    lo_minus: LO,
    /// Most recent raw sample (for quick polling without an allocation).
    last: u16,
}

impl<A, LO> Ad8232<A, LO>
where
    A: EcgAdc,
    LO: InputPin,
{
    /// Build a driver from an ADC source and the LO+/LO- input pins.
    pub fn new(adc: A, lo_plus: LO, lo_minus: LO) -> Self {
        Self {
            adc,
            lo_plus,
            lo_minus,
            last: 0,
        }
    }

    /// True when either leads-off line is asserted (electrode disconnected).
    pub fn leads_off(&mut self) -> Result<bool, LO::Error> {
        let p = self.lo_plus.is_high()?;
        let m = self.lo_minus.is_high()?;
        Ok(p || m)
    }

    /// Sample the ECG output. Returns `Ok(None)` if leads are off (the reading
    /// would be invalid), otherwise `Ok(Some(raw))`.
    pub fn sample(&mut self) -> Result<Option<u16>, Ad8232Error<A::Error, LO::Error>> {
        if self.leads_off().map_err(Ad8232Error::Leads)? {
            return Ok(None);
        }
        let v = self.adc.read().map_err(Ad8232Error::Adc)?;
        self.last = v;
        Ok(Some(v))
    }

    /// Last raw sample retained by the driver.
    pub fn last_raw(&self) -> u16 {
        self.last
    }
}

/// AD8232 errors combining ADC and leads-off pin failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ad8232Error<EAdc, ELeads> {
    /// ADC conversion failure.
    Adc(EAdc),
    /// Leads-off pin read failure.
    Leads(ELeads),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Controllable ADC mock returning a fixed ramp value.
    struct MockAdc {
        value: u16,
    }
    impl EcgAdc for MockAdc {
        type Error = core::convert::Infallible;
        fn read(&mut self) -> Result<u16, Self::Error> {
            Ok(self.value)
        }
    }

    /// Leads-off input that can be forced high/low.
    struct MockLead {
        high: bool,
    }
    #[derive(Debug, PartialEq, Eq)]
    struct MockPinError;
    impl embedded_hal::digital::Error for MockPinError {
        fn kind(&self) -> embedded_hal::digital::ErrorKind {
            embedded_hal::digital::ErrorKind::Other
        }
    }
    impl embedded_hal::digital::ErrorType for MockLead {
        type Error = MockPinError;
    }
    impl InputPin for MockLead {
        fn is_high(&mut self) -> Result<bool, Self::Error> {
            Ok(self.high)
        }
        fn is_low(&mut self) -> Result<bool, Self::Error> {
            Ok(!self.high)
        }
    }

    #[test]
    fn samples_when_leads_connected() {
        let mut dev = Ad8232::new(
            MockAdc { value: 2048 },
            MockLead { high: false },
            MockLead { high: false },
        );
        assert_eq!(dev.sample().unwrap(), Some(2048));
        assert_eq!(dev.last_raw(), 2048);
    }

    #[test]
    fn rejects_sample_when_leads_off() {
        let mut dev = Ad8232::new(
            MockAdc { value: 2048 },
            MockLead { high: true },
            MockLead { high: false },
        );
        assert!(dev.leads_off().unwrap());
        assert_eq!(dev.sample().unwrap(), None);
    }
}
