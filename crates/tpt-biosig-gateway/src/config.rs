//! Gateway configuration (`config.toml`): device pairing, listener binding,
//! storage selection and MQTT topic subscriptions.
//!
//! The file is optional: [`GatewayConfig::default`] produces a working
//! in-memory configuration. CLI flags take precedence over the file, which in
//! turn takes precedence over the defaults.
//!
//! ```toml
//! [listen]
//! bind = "0.0.0.0"
//! port = 7878
//! tcp = true
//! udp = true
//!
//! [storage]
//! backend = "sqlite"
//! url = "biosig.db"
//! blob_dir = "blobs"
//!
//! [[devices]]
//! id = "wrist-01"
//! name = "Left wrist band"
//! ble_address = "C0:FF:EE:00:00:01"
//! paired = true
//! topics = ["tpt-biosig/wrist-01/ppg"]
//!
//! [mqtt]
//! broker = "tcp://127.0.0.1:1883"
//! client_id = "tpt-biosig-gateway"
//! topics = ["tpt-biosig/+/ppg"]
//! ```

use std::fmt;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tpt_biosig_link::gatt::{GattSecurity, PairingPolicy};

/// Default TCP/UDP ingestion port.
pub const DEFAULT_LISTEN_PORT: u16 = 7878;

/// Errors produced while loading a `config.toml`.
#[derive(Debug)]
#[non_exhaustive]
pub enum ConfigError {
    /// The configuration file could not be read.
    Io(String),
    /// The configuration file is not valid TOML / has unexpected fields.
    Parse(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Io(m) => write!(f, "config i/o error: {m}"),
            ConfigError::Parse(m) => write!(f, "config parse error: {m}"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Storage backend selector, shared by the `config.toml` and the `--db-backend`
/// CLI flag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
#[value(rename_all = "lowercase")]
pub enum BackendKind {
    /// Volatile in-process store (default; always available).
    #[default]
    Memory,
    /// SQLite file store. Requires the `sqlite` cargo feature.
    Sqlite,
    /// InfluxDB line-protocol store. Requires the `influxdb` cargo feature.
    Influxdb,
}

impl fmt::Display for BackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            BackendKind::Memory => "memory",
            BackendKind::Sqlite => "sqlite",
            BackendKind::Influxdb => "influxdb",
        };
        f.write_str(s)
    }
}

/// Listener (Wi-Fi / MQTT-bridge) configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ListenConfig {
    /// Address to bind the TCP/UDP listeners to.
    pub bind: String,
    /// Port to bind the TCP/UDP listeners to (`0` picks an ephemeral port).
    pub port: u16,
    /// Enable the length-framed TCP listener.
    pub tcp: bool,
    /// Enable the datagram UDP listener.
    pub udp: bool,
}

impl Default for ListenConfig {
    fn default() -> Self {
        Self {
            bind: "0.0.0.0".to_string(),
            port: DEFAULT_LISTEN_PORT,
            tcp: true,
            udp: true,
        }
    }
}

impl ListenConfig {
    /// Resolve the configured bind address into a [`SocketAddr`].
    ///
    /// Falls back to `0.0.0.0` when the configured address cannot be parsed.
    pub fn socket_addr(&self) -> SocketAddr {
        let ip: IpAddr = self
            .bind
            .parse()
            .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        SocketAddr::new(ip, self.port)
    }
}

/// Storage configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StorageConfig {
    /// Which backend to instantiate.
    pub backend: BackendKind,
    /// SQLite path or InfluxDB base URL (mirrors `--db-url`).
    pub url: Option<String>,
    /// Directory used for imaging blobs when the InfluxDB backend is active.
    pub blob_dir: Option<PathBuf>,
    /// InfluxDB organisation (unused by the SQLite backend).
    pub org: Option<String>,
    /// InfluxDB bucket (unused by the SQLite backend).
    pub bucket: Option<String>,
}

/// A paired peripheral.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DeviceConfig {
    /// Stable device identifier used as the storage/tag key.
    pub id: String,
    /// Human-readable label.
    pub name: Option<String>,
    /// BLE MAC / address string used by the central-role listener.
    pub ble_address: Option<String>,
    /// Whether the device is allowed to ingest data.
    pub paired: bool,
    /// Additional MQTT topics carrying this device's packets.
    pub topics: Vec<String>,
}

impl Default for DeviceConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: None,
            ble_address: None,
            paired: true,
            topics: Vec::new(),
        }
    }
}

/// MQTT bridge configuration (topic subscriptions).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MqttConfig {
    /// Broker URL, e.g. `tcp://127.0.0.1:1883`.
    pub broker: Option<String>,
    /// Client identifier presented to the broker.
    pub client_id: Option<String>,
    /// Topic filters the gateway subscribes to.
    pub topics: Vec<String>,
}

/// BLE GATT pairing/security policy for the peripheral side.
///
/// Defaults to a hardened configuration: passkey entry is required (Just-Works
/// pairing is rejected). The `passkey` is the expected 6-digit code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BleSecurityConfig {
    /// When `true` (default) only passkey pairing is accepted; Just-Works is
    /// denied.
    pub require_passkey: bool,
    /// The 6-digit passkey expected when `require_passkey` is `true`.
    pub passkey: u32,
}

impl Default for BleSecurityConfig {
    fn default() -> Self {
        Self {
            require_passkey: true,
            passkey: 0,
        }
    }
}

impl BleSecurityConfig {
    /// Build the shared [`GattSecurity`] view used by the link layer.
    pub fn to_gatt_security(&self) -> GattSecurity {
        if self.require_passkey {
            GattSecurity::new(self.passkey)
        } else {
            GattSecurity {
                policy: PairingPolicy::JustWorks,
                passkey: self.passkey,
            }
        }
    }

    /// Enforce a pairing attempt. `provided` is the passkey entered by the peer
    /// (or `None` for a Just-Works attempt).
    pub fn verify_pairing(&self, provided: Option<u32>) -> bool {
        self.to_gatt_security().verify_pairing(provided)
    }
}

/// Root of `config.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GatewayConfig {
    /// Socket listener settings.
    pub listen: ListenConfig,
    /// Storage backend settings.
    pub storage: StorageConfig,
    /// Known/paired devices. An empty list means "accept any device".
    pub devices: Vec<DeviceConfig>,
    /// MQTT bridge settings.
    pub mqtt: MqttConfig,
    /// BLE GATT pairing/security policy for the peripheral side.
    pub ble: BleSecurityConfig,
}

impl GatewayConfig {
    /// Parse a configuration from a TOML string.
    pub fn from_toml_str(text: &str) -> Result<Self, ConfigError> {
        toml::from_str(text).map_err(|e| ConfigError::Parse(e.to_string()))
    }

    /// Load a configuration from `path`.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let text = fs::read_to_string(path)
            .map_err(|e| ConfigError::Io(format!("{}: {e}", path.display())))?;
        Self::from_toml_str(&text)
    }

    /// Load `path` if it is `Some` and exists, otherwise return the defaults.
    pub fn load_optional(path: Option<&Path>) -> Result<Self, ConfigError> {
        match path {
            Some(p) if p.exists() => Self::load(p),
            Some(p) => Err(ConfigError::Io(format!("{}: not found", p.display()))),
            None => Ok(Self::default()),
        }
    }

    /// Serialize back to TOML (used for `--print-config` style diagnostics).
    pub fn to_toml_string(&self) -> Result<String, ConfigError> {
        toml::to_string_pretty(self).map_err(|e| ConfigError::Parse(e.to_string()))
    }

    /// Look up a configured device by identifier.
    pub fn device(&self, id: &str) -> Option<&DeviceConfig> {
        self.devices.iter().find(|d| d.id == id)
    }

    /// Whether `device_id` may ingest data.
    ///
    /// With no `[[devices]]` entries the gateway accepts every device; once at
    /// least one device is configured the list becomes an allowlist.
    pub fn is_paired(&self, device_id: &str) -> bool {
        if self.devices.is_empty() {
            return true;
        }
        self.device(device_id).map(|d| d.paired).unwrap_or(false)
    }

    /// All topic subscriptions: the `[mqtt] topics` plus every per-device topic.
    pub fn topic_subscriptions(&self) -> Vec<String> {
        let mut out = self.mqtt.topics.clone();
        for d in &self.devices {
            out.extend(d.topics.iter().cloned());
        }
        out.sort();
        out.dedup();
        out
    }

    /// Override the listener port (CLI precedence).
    pub fn set_listen_port(&mut self, port: u16) {
        self.listen.port = port;
    }

    /// Override the storage backend (CLI precedence).
    pub fn set_backend(&mut self, kind: BackendKind) {
        self.storage.backend = kind;
    }

    /// Override the storage URL (CLI precedence).
    pub fn set_db_url(&mut self, url: impl Into<String>) {
        self.storage.url = Some(url.into());
    }

    /// Override the bind address (CLI precedence).
    pub fn set_bind(&mut self, bind: impl Into<String>) {
        self.listen.bind = bind.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
[listen]
bind = "127.0.0.1"
port = 9000
udp = false

[storage]
backend = "sqlite"
url = "biosig.db"

[[devices]]
id = "wrist-01"
name = "Left wrist"
ble_address = "C0:FF:EE:00:00:01"
topics = ["tpt-biosig/wrist-01/ppg"]

[[devices]]
id = "revoked-02"
paired = false

[mqtt]
broker = "tcp://127.0.0.1:1883"
topics = ["tpt-biosig/+/imu"]
"#;

    #[test]
    fn parses_sample_config() {
        let cfg = GatewayConfig::from_toml_str(SAMPLE).expect("parse");
        assert_eq!(cfg.listen.port, 9000);
        assert_eq!(cfg.listen.bind, "127.0.0.1");
        assert!(cfg.listen.tcp);
        assert!(!cfg.listen.udp);
        assert_eq!(cfg.storage.backend, BackendKind::Sqlite);
        assert_eq!(cfg.storage.url.as_deref(), Some("biosig.db"));
        assert_eq!(cfg.devices.len(), 2);
        assert_eq!(
            cfg.device("wrist-01")
                .and_then(|d| d.ble_address.as_deref()),
            Some("C0:FF:EE:00:00:01")
        );
        assert!(cfg.is_paired("wrist-01"));
        assert!(!cfg.is_paired("revoked-02"));
        assert!(!cfg.is_paired("unknown-99"));
        assert_eq!(
            cfg.topic_subscriptions(),
            vec![
                "tpt-biosig/+/imu".to_string(),
                "tpt-biosig/wrist-01/ppg".to_string()
            ]
        );
        assert_eq!(cfg.listen.socket_addr().port(), 9000);
    }

    #[test]
    fn defaults_accept_any_device() {
        let cfg = GatewayConfig::default();
        assert!(cfg.is_paired("anything"));
        assert_eq!(cfg.listen.port, DEFAULT_LISTEN_PORT);
        assert_eq!(cfg.storage.backend, BackendKind::Memory);
    }

    #[test]
    fn roundtrips_through_toml() {
        let mut cfg = GatewayConfig::default();
        cfg.set_listen_port(1234);
        cfg.set_backend(BackendKind::Influxdb);
        cfg.set_db_url("http://localhost:8086");
        let text = cfg.to_toml_string().expect("serialize");
        let back = GatewayConfig::from_toml_str(&text).expect("parse");
        assert_eq!(cfg, back);
    }

    #[test]
    fn rejects_unknown_keys() {
        assert!(GatewayConfig::from_toml_str("[listen]\nnope = 1\n").is_err());
    }

    #[test]
    fn ble_passkey_enforced() {
        // Default config requires a passkey and rejects Just-Works (None).
        let cfg = GatewayConfig::default();
        assert!(cfg.ble.require_passkey);
        assert!(!cfg.ble.verify_pairing(None));
        assert!(!cfg.ble.verify_pairing(Some(cfg.ble.passkey + 1)));
        assert!(cfg.ble.verify_pairing(Some(cfg.ble.passkey)));

        // Explicit config can downgrade to Just-Works (still deny-only helper).
        let toml = "[ble]\nrequire_passkey = false\npasskey = 123456\n";
        let cfg = GatewayConfig::from_toml_str(toml).expect("parse");
        assert!(!cfg.ble.require_passkey);
        let sec = cfg.ble.to_gatt_security();
        assert_eq!(sec.policy, PairingPolicy::JustWorks);
    }
}
