//! Cooperative shutdown for the listener threads.
//!
//! [`Shutdown`] is a cloneable flag polled by every loop in the daemon;
//! [`install_signal_handlers`] flips it from `SIGTERM`/`SIGINT` (and the
//! Windows console close/Ctrl-C events) so in-flight writes finish and the
//! backend is flushed before the process exits.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A cloneable "please stop" flag.
#[derive(Clone, Debug, Default)]
pub struct Shutdown {
    flag: Arc<AtomicBool>,
}

impl Shutdown {
    /// Create a flag in the running state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Request shutdown. Idempotent and safe from a signal handler.
    pub fn trigger(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    /// Whether shutdown has been requested.
    pub fn is_triggered(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    /// Sleep up to `total`, waking early when shutdown is requested.
    ///
    /// Returns `true` if the sleep completed without a shutdown request.
    pub fn sleep(&self, total: Duration) -> bool {
        let deadline = Instant::now() + total;
        let step = Duration::from_millis(25);
        while Instant::now() < deadline {
            if self.is_triggered() {
                return false;
            }
            std::thread::sleep(step.min(deadline.saturating_duration_since(Instant::now())));
        }
        !self.is_triggered()
    }

    /// Block until shutdown is requested.
    pub fn wait(&self) {
        while !self.is_triggered() {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Install process signal handlers that trigger `shutdown`.
///
/// Handles `SIGINT`, `SIGTERM` and `SIGHUP` on Unix (via the `ctrlc` crate's
/// `termination` feature) and Ctrl-C/Ctrl-Break/close on Windows. May only be
/// called once per process; the error is returned rather than panicking so
/// tests and embedders can ignore it.
pub fn install_signal_handlers(shutdown: &Shutdown) -> Result<(), ctrlc::Error> {
    let sd = shutdown.clone();
    ctrlc::set_handler(move || {
        sd.trigger();
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_is_observed_by_clones() {
        let a = Shutdown::new();
        let b = a.clone();
        assert!(!b.is_triggered());
        a.trigger();
        assert!(b.is_triggered());
    }

    #[test]
    fn sleep_returns_early_on_trigger() {
        let sd = Shutdown::new();
        let other = sd.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            other.trigger();
        });
        let start = Instant::now();
        assert!(!sd.sleep(Duration::from_secs(5)));
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}
