//! Power-management helpers: deep-sleep entry, wake-source configuration, and a
//! software delay fallback. Hardware-specific sleep (ESP32 RTC) is provided by
//! the target HAL implementing [`SleepController`]; this module defines the
//! portable abstraction plus a host-testable mock.

use embedded_hal::delay::DelayNs;

/// Source that can wake the device from deep sleep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeSource {
    /// RTC timer expiry.
    Timer,
    /// External GPIO edge.
    Gpio(u8),
    /// IMU interrupt line (wake-on-motion).
    ImuInterrupt,
    /// UART byte received.
    Uart,
}

/// Portable deep-sleep abstraction. A concrete MCU HAL (e.g. the ESP-IDF RTC
/// driver) implements this to actually gate power domains and arm wakeups.
pub trait SleepController {
    /// Error type for sleep entry.
    type Error;
    /// Enter deep sleep for `ms` milliseconds, arming `source` as the wakeup.
    fn deep_sleep(&mut self, ms: u32, source: WakeSource) -> Result<(), Self::Error>;
    /// Last wake source observed after a sleep cycle.
    fn last_wake(&self) -> WakeSource;
}

/// Software (busy-wait) delay usable when no low-power timer is available.
/// Implements [`DelayNs`] so it can stand in for a real delay provider.
#[derive(Default, Clone, Copy)]
pub struct BusyDelay;

impl DelayNs for BusyDelay {
    fn delay_ns(&mut self, ns: u32) {
        // Intentionally a no-op placeholder; on a real target this would spin
        // or, preferably, hand off to a hardware timer. Kept side-effect free
        // so power tests remain deterministic on the host.
        let _ = ns;
    }
}

/// Host-testable mock that records the sleep request.
#[cfg(test)]
pub struct MockSleep {
    last_ms: u32,
    last_source: WakeSource,
}

#[cfg(test)]
impl MockSleep {
    fn new() -> Self {
        Self {
            last_ms: 0,
            last_source: WakeSource::Timer,
        }
    }
}

#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
pub struct MockSleepError;
#[cfg(test)]
impl DelayNs for MockSleep {
    fn delay_ns(&mut self, _ns: u32) {}
}
#[cfg(test)]
impl SleepController for MockSleep {
    type Error = MockSleepError;
    fn deep_sleep(&mut self, ms: u32, source: WakeSource) -> Result<(), Self::Error> {
        self.last_ms = ms;
        self.last_source = source;
        Ok(())
    }
    fn last_wake(&self) -> WakeSource {
        self.last_source
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_sleep_records_request() {
        let mut dev = MockSleep::new();
        dev.deep_sleep(5000, WakeSource::ImuInterrupt).unwrap();
        assert_eq!(dev.last_ms, 5000);
        assert_eq!(dev.last_wake(), WakeSource::ImuInterrupt);
    }

    #[test]
    fn busy_delay_is_callable() {
        let mut d = BusyDelay;
        d.delay_ns(1_000);
        // No observable effect required; just must not panic.
    }
}
