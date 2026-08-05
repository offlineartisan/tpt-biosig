//! Adapter that lets the dashboard drive a **gateway** storage backend.
//!
//! Enabled by the `gateway`, `sqlite` and `influxdb` features. The gateway's
//! `StorageBackend` trait has the same shape as [`crate::storage::StorageBackend`]
//! (see that module for why the contract is restated locally), so this adapter
//! is pure delegation: the dashboard reuses the gateway's SQLite schema,
//! migrations and InfluxDB line-protocol writer rather than duplicating them.

use tpt_biosig_core::raw::BiometricPacket;
use tpt_biosig_gateway::storage as gw;

use crate::storage::{StorageBackend, StorageError, StoredPacket};

/// A gateway backend exposed through the dashboard's storage trait.
pub struct GatewayBackend {
    inner: Box<dyn gw::StorageBackend + Send>,
}

impl std::fmt::Debug for GatewayBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatewayBackend")
            .field("name", &self.inner.name())
            .finish()
    }
}

impl GatewayBackend {
    /// Wrap an already constructed gateway backend.
    #[must_use]
    pub fn new(inner: Box<dyn gw::StorageBackend + Send>) -> Self {
        Self { inner }
    }

    /// Gateway in-memory backend (used to smoke-test this adapter).
    #[must_use]
    pub fn memory() -> Self {
        Self::new(Box::new(gw::InMemoryBackend::new()))
    }

    /// Gateway SQLite backend at `path` (`":memory:"` for a private database).
    ///
    /// # Errors
    /// [`StorageError::Unavailable`] when the database cannot be opened or
    /// migrated.
    #[cfg(feature = "sqlite")]
    pub fn sqlite(path: &str) -> Result<Self, StorageError> {
        let backend = gw::SqliteBackend::open(path).map_err(map_err_unavailable)?;
        Ok(Self::new(Box::new(backend)))
    }

    /// Gateway InfluxDB backend targeting `url`.
    ///
    /// # Errors
    /// [`StorageError::Unavailable`] when the client cannot be constructed.
    #[cfg(feature = "influxdb")]
    pub fn influxdb(url: &str) -> Result<Self, StorageError> {
        Ok(Self::new(Box::new(gw::InfluxBackend::new(url.to_string()))))
    }

    /// Backend name reported by the gateway implementation.
    #[must_use]
    pub fn backend_name(&self) -> &'static str {
        self.inner.name()
    }
}

#[cfg(feature = "sqlite")]
fn map_err_unavailable<E: std::fmt::Display>(e: E) -> StorageError {
    StorageError::Unavailable(e.to_string())
}

fn map_err_write<E: std::fmt::Display>(e: E) -> StorageError {
    StorageError::Write(e.to_string())
}

fn map_err_query<E: std::fmt::Display>(e: E) -> StorageError {
    StorageError::Query(e.to_string())
}

impl StorageBackend for GatewayBackend {
    fn write_packet(
        &mut self,
        device_id: &str,
        packet: &BiometricPacket,
    ) -> Result<(), StorageError> {
        self.inner
            .write_packet(device_id, packet)
            .map_err(map_err_write)
    }

    fn query_range(
        &self,
        device_id: Option<&str>,
        from_us: u64,
        to_us: u64,
    ) -> Result<Vec<StoredPacket>, StorageError> {
        let rows = self
            .inner
            .query_range(device_id, from_us, to_us)
            .map_err(map_err_query)?;
        Ok(rows
            .into_iter()
            .map(|r| StoredPacket {
                device_id: r.device_id,
                timestamp_us: r.timestamp_us,
                packet: r.packet,
            })
            .collect())
    }

    fn count(&self) -> usize {
        self.inner.count()
    }

    fn flush(&mut self) -> Result<(), StorageError> {
        self.inner.flush().map_err(map_err_write)
    }

    fn name(&self) -> &'static str {
        self.inner.name()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tpt_biosig_core::raw::PpgRawSample;

    #[test]
    fn delegates_to_gateway_memory_backend() {
        let mut b = GatewayBackend::memory();
        let p = BiometricPacket::Ppg(PpgRawSample::new(1, 2, 100));
        b.write_packet("s1", &p).expect("write");
        assert_eq!(b.count(), 1);
        let rows = b.query_range(Some("s1"), 0, u64::MAX).expect("query");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].packet, p);
    }
}
