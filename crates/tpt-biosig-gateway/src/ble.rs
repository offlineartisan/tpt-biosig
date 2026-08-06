//! BLE central-role listener.
//!
//! The gateway subscribes to the GATT characteristics defined in
//! [`tpt_biosig_link::gatt`] and forwards every notification payload to the
//! [`Ingestor`]. Radio access is abstracted by the [`BleTransport`] trait so the
//! crate builds and tests on hosts without a Bluetooth adapter:
//!
//! * [`MockBleTransport`] — in-memory queue used by the integration tests.
//! * [`NullBleTransport`] — always reports "no radio", used on headless hosts.
//!
//! A platform transport (btleplug/BlueZ/WinRT) only has to implement
//! [`BleTransport`]; nothing else in the daemon changes.

use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use tpt_biosig_core::raw::BiometricPacket;
use tpt_biosig_link::gatt;

use crate::ingest::Ingestor;
use crate::shutdown::Shutdown;

/// One GATT notification received from a peripheral.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    /// Device identifier (BLE address or configured alias).
    pub device_id: String,
    /// Characteristic UUID the notification arrived on.
    pub char_uuid: u16,
    /// Raw postcard payload.
    pub payload: Vec<u8>,
}

/// Errors reported by a BLE transport.
#[derive(Debug)]
#[non_exhaustive]
pub enum BleError {
    /// No adapter/peripheral is available in this environment.
    Unavailable(String),
    /// The adapter reported a transport failure.
    Transport(String),
}

impl fmt::Display for BleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BleError::Unavailable(m) => write!(f, "ble unavailable: {m}"),
            BleError::Transport(m) => write!(f, "ble transport error: {m}"),
        }
    }
}

impl std::error::Error for BleError {}

/// Hardware abstraction for the BLE central role.
pub trait BleTransport {
    /// Short transport name used in logs.
    fn name(&self) -> &str;

    /// Connect and subscribe to the biometric characteristics.
    fn connect(&mut self) -> Result<(), BleError> {
        Ok(())
    }

    /// Wait up to `timeout` for the next notification.
    ///
    /// `Ok(None)` means "nothing arrived" (the listener then re-checks the
    /// shutdown flag), not "end of stream".
    fn next_notification(&mut self, timeout: Duration) -> Result<Option<Notification>, BleError>;

    /// Unsubscribe and drop the connection.
    fn disconnect(&mut self) -> Result<(), BleError> {
        Ok(())
    }
}

/// Map a GATT characteristic UUID to its modality tag.
pub fn modality_for_characteristic(uuid: u16) -> Option<&'static str> {
    match uuid {
        gatt::PPG_CHAR_UUID => Some("ppg"),
        gatt::IMU_CHAR_UUID => Some("imu"),
        gatt::IMPEDANCE_CHAR_UUID => Some("impedance"),
        gatt::ULTRASOUND_CHAR_UUID => Some("ultrasound"),
        gatt::NIR_CHAR_UUID => Some("nir"),
        gatt::CONTROL_CHAR_UUID => Some("control"),
        _ => None,
    }
}

/// Characteristics the central subscribes to on connect.
pub const SUBSCRIBED_CHARACTERISTICS: [u16; 5] = [
    gatt::PPG_CHAR_UUID,
    gatt::IMU_CHAR_UUID,
    gatt::IMPEDANCE_CHAR_UUID,
    gatt::ULTRASOUND_CHAR_UUID,
    gatt::NIR_CHAR_UUID,
];

/// In-memory transport used by tests and simulations.
#[derive(Debug, Default)]
pub struct MockBleTransport {
    device_id: String,
    queue: VecDeque<Notification>,
    connected: bool,
}

impl MockBleTransport {
    /// Create a transport that reports notifications from `device_id`.
    pub fn new(device_id: impl Into<String>) -> Self {
        Self {
            device_id: device_id.into(),
            queue: VecDeque::new(),
            connected: false,
        }
    }

    /// Queue an encoded packet as if the peripheral had notified it.
    pub fn push_packet(
        &mut self,
        char_uuid: u16,
        packet: &BiometricPacket,
    ) -> Result<(), postcard::Error> {
        let mut scratch = [0u8; tpt_biosig_link::MAX_PACKET_BYTES];
        let n = tpt_biosig_link::encode(packet, &mut scratch)?;
        self.push_raw(char_uuid, scratch[..n].to_vec());
        Ok(())
    }

    /// Queue a raw notification payload (used to test decode failures).
    pub fn push_raw(&mut self, char_uuid: u16, payload: Vec<u8>) {
        let device_id = self.device_id.clone();
        self.queue.push_back(Notification {
            device_id,
            char_uuid,
            payload,
        });
    }

    /// Number of queued notifications.
    pub fn pending(&self) -> usize {
        self.queue.len()
    }

    /// Whether [`BleTransport::connect`] has been called.
    pub fn is_connected(&self) -> bool {
        self.connected
    }
}

impl BleTransport for MockBleTransport {
    fn name(&self) -> &str {
        "mock-ble"
    }

    fn connect(&mut self) -> Result<(), BleError> {
        self.connected = true;
        Ok(())
    }

    fn next_notification(&mut self, _timeout: Duration) -> Result<Option<Notification>, BleError> {
        Ok(self.queue.pop_front())
    }

    fn disconnect(&mut self) -> Result<(), BleError> {
        self.connected = false;
        Ok(())
    }
}

/// Transport used when the host has no BLE radio: connecting always fails.
#[derive(Debug, Default, Clone, Copy)]
pub struct NullBleTransport;

impl BleTransport for NullBleTransport {
    fn name(&self) -> &str {
        "null-ble"
    }

    fn connect(&mut self) -> Result<(), BleError> {
        Err(BleError::Unavailable(
            "no BLE adapter compiled into this build".to_string(),
        ))
    }

    fn next_notification(&mut self, timeout: Duration) -> Result<Option<Notification>, BleError> {
        std::thread::sleep(timeout);
        Ok(None)
    }
}

/// Counters for a BLE listener run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BleStats {
    /// Notifications pulled from the transport.
    pub notifications: u64,
    /// Notifications successfully decoded and stored.
    pub stored: u64,
    /// Notifications that failed to decode or store.
    pub errors: u64,
}

/// Pumps notifications from a [`BleTransport`] into an [`Ingestor`].
pub struct BleListener<T: BleTransport> {
    transport: T,
    ingestor: Arc<Ingestor>,
    poll_interval: Duration,
    stats: BleStats,
}

impl<T: BleTransport> BleListener<T> {
    /// Wire a transport to the ingestion funnel.
    pub fn new(transport: T, ingestor: Arc<Ingestor>) -> Self {
        Self {
            transport,
            ingestor,
            poll_interval: Duration::from_millis(100),
            stats: BleStats::default(),
        }
    }

    /// Override how long each `next_notification` call may block.
    pub fn with_poll_interval(mut self, interval: Duration) -> Self {
        self.poll_interval = interval;
        self
    }

    /// Counters accumulated so far.
    pub fn stats(&self) -> BleStats {
        self.stats
    }

    /// Borrow the underlying transport.
    pub fn transport(&self) -> &T {
        &self.transport
    }

    /// Connect and subscribe.
    pub fn connect(&mut self) -> Result<(), BleError> {
        self.transport.connect()?;
        tracing::info!(
            transport = self.transport.name(),
            characteristics = ?SUBSCRIBED_CHARACTERISTICS,
            service = gatt::SERVICE_UUID,
            "BLE central subscribed"
        );
        Ok(())
    }

    /// Consume every currently queued notification and return.
    ///
    /// Used by tests and by simulated feeds; the daemon uses [`Self::run`].
    pub fn drain(&mut self) -> Result<BleStats, BleError> {
        while let Some(n) = self.transport.next_notification(self.poll_interval)? {
            self.handle(n);
        }
        Ok(self.stats)
    }

    /// Pump notifications until `shutdown` is triggered.
    pub fn run(&mut self, shutdown: &Shutdown) -> Result<BleStats, BleError> {
        while !shutdown.is_triggered() {
            match self.transport.next_notification(self.poll_interval) {
                Ok(Some(n)) => self.handle(n),
                Ok(None) => std::thread::sleep(self.poll_interval),
                Err(e) => {
                    tracing::error!(error = %e, "BLE transport failure; stopping listener");
                    let _ = self.transport.disconnect();
                    return Err(e);
                }
            }
        }
        let _ = self.transport.disconnect();
        Ok(self.stats)
    }

    fn handle(&mut self, n: Notification) {
        self.stats.notifications += 1;
        let modality = modality_for_characteristic(n.char_uuid).unwrap_or("unknown");
        tracing::trace!(
            device = %n.device_id,
            uuid = format_args!("{:#06x}", n.char_uuid),
            modality,
            bytes = n.payload.len(),
            "GATT notification"
        );
        match self.ingestor.ingest_payload(&n.device_id, &n.payload) {
            Ok(()) => self.stats.stored += 1,
            Err(e) => {
                self.stats.errors += 1;
                tracing::warn!(device = %n.device_id, error = %e, "dropping BLE notification");
            }
        }
    }
}

/// Open the platform BLE transport.
///
/// This build ships no radio driver, so it always reports
/// [`BleError::Unavailable`]; the daemon logs the condition and keeps the socket
/// listeners running.
pub fn open_default_transport() -> Result<NullBleTransport, BleError> {
    let mut t = NullBleTransport;
    t.connect()?;
    Ok(t)
}

/// Record that no BLE listener could be started (headless CI / desktop dev).
pub fn note_listener_unavailable() {
    tracing::warn!("BLE listener unavailable in this environment; socket ingestion only");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{shared_storage, InMemoryBackend};
    use tpt_biosig_core::raw::PpgRawSample;

    #[test]
    fn drains_notifications_into_storage() {
        let storage = shared_storage(InMemoryBackend::new());
        let ing = Arc::new(Ingestor::new(storage));
        let mut transport = MockBleTransport::new("wrist-01");
        for i in 0..4u64 {
            transport
                .push_packet(
                    gatt::PPG_CHAR_UUID,
                    &BiometricPacket::Ppg(PpgRawSample::new(i as u32, 0, 100 + i)),
                )
                .unwrap();
        }
        let mut listener = BleListener::new(transport, Arc::clone(&ing));
        listener.connect().unwrap();
        let stats = listener.drain().unwrap();
        assert_eq!(stats.notifications, 4);
        assert_eq!(stats.stored, 4);
        assert_eq!(stats.errors, 0);
        assert_eq!(ing.stored_count(), 4);
        assert!(listener.transport().is_connected());
    }

    #[test]
    fn counts_bad_payloads() {
        let storage = shared_storage(InMemoryBackend::new());
        let ing = Arc::new(Ingestor::new(storage));
        let mut transport = MockBleTransport::new("dev");
        transport.push_raw(gatt::PPG_CHAR_UUID, vec![0xff, 0xff, 0xff, 0xff]);
        let mut listener = BleListener::new(transport, ing);
        let stats = listener.drain().unwrap();
        assert_eq!(stats.notifications, 1);
        assert_eq!(stats.stored, 0);
        assert_eq!(stats.errors, 1);
    }

    #[test]
    fn characteristic_mapping() {
        assert_eq!(
            modality_for_characteristic(gatt::PPG_CHAR_UUID),
            Some("ppg")
        );
        assert_eq!(modality_for_characteristic(0x0000), None);
        assert_eq!(SUBSCRIBED_CHARACTERISTICS.len(), 5);
    }

    #[test]
    fn null_transport_reports_unavailable() {
        assert!(matches!(
            open_default_transport(),
            Err(BleError::Unavailable(_))
        ));
    }
}
