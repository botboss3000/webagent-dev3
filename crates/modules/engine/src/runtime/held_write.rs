//! HELD-WRITE timer (diagnostics only; no behaviour change). Off by default. When
//! `diagnostics.held_write_warn_ms` in the loop configuration is above 0, the loop times its
//! account-database write transactions and logs a warning naming only the function and how long
//! the write lock was held, for each one held at least that long. A message send waits up to
//! the 5 s busy timeout for that lock and then fails (long chat fault, 12-02).
//!
//! Off costs one relaxed atomic load per transaction: no clock read, no counter. On costs two
//! monotonic clock reads and three relaxed atomic additions per transaction; [`snapshot`]
//! (in the loop's counters row as `held_writes`) gives the count and the time held, for
//! measuring that cost.
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// Largest threshold the configuration accepts, in milliseconds.
pub const MAX_WARN_MS: u64 = 60_000;

/// One timer setting and its counters; the process has one ([`configure`], [`start`]).
pub struct Timer {
    /// Warning threshold in milliseconds; 0 = off.
    warn_ms: AtomicU64,
    timed: AtomicU64,
    held_us: AtomicU64,
    warned: AtomicU64,
}

impl Timer {
    pub const fn new() -> Self {
        Self {
            warn_ms: AtomicU64::new(0),
            timed: AtomicU64::new(0),
            held_us: AtomicU64::new(0),
            warned: AtomicU64::new(0),
        }
    }
    pub fn configure(&self, warn_ms: u64) {
        self.warn_ms
            .store(warn_ms.min(MAX_WARN_MS), Ordering::Relaxed);
    }
    /// Begin timing one write transaction of `site`. Off: no clock read.
    pub fn start(&'static self, site: &'static str) -> Held {
        let warn_ms = self.warn_ms.load(Ordering::Relaxed);
        Held {
            timer: self,
            site,
            started: (warn_ms > 0).then(|| (Instant::now(), warn_ms)),
        }
    }
    /// Record one transaction held `held_us` microseconds; true when it reached `warn_ms`.
    fn record(&self, held_us: u64, warn_ms: u64) -> bool {
        self.timed.fetch_add(1, Ordering::Relaxed);
        self.held_us.fetch_add(held_us, Ordering::Relaxed);
        let long = held_us >= warn_ms.saturating_mul(1000);
        if long {
            self.warned.fetch_add(1, Ordering::Relaxed);
        }
        long
    }
    pub fn snapshot(&self) -> Value {
        json!({
            "warn_ms": self.warn_ms.load(Ordering::Relaxed),
            "timed": self.timed.load(Ordering::Relaxed),
            "held_us": self.held_us.load(Ordering::Relaxed),
            "warned": self.warned.load(Ordering::Relaxed),
        })
    }
}

impl Default for Timer {
    fn default() -> Self {
        Self::new()
    }
}

/// One timed transaction; declare it right after `begin`, so it drops after the commit.
#[must_use = "the timer measures until this value drops"]
pub struct Held {
    timer: &'static Timer,
    site: &'static str,
    started: Option<(Instant, u64)>,
}

impl Drop for Held {
    fn drop(&mut self) {
        let Some((started, warn_ms)) = self.started else {
            return;
        };
        let held_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        if self.timer.record(held_us, warn_ms) {
            tracing::warn!(
                site = self.site,
                held_ms = held_us / 1000,
                "Account database write transaction held long"
            );
        }
    }
}

static PROCESS: Timer = Timer::new();

/// Set this process's threshold from `diagnostics.held_write_warn_ms` (0 = off).
pub fn configure(warn_ms: u64) {
    PROCESS.configure(warn_ms);
}

/// Time one account-database write transaction of `site` (a function name).
pub fn start(site: &'static str) -> Held {
    PROCESS.start(site)
}

/// This process's timer setting and counters since start.
pub fn snapshot() -> Value {
    PROCESS.snapshot()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Off reads no clock and counts nothing; each test owns its timer, so tests running at
    /// the same time cannot disturb it.
    #[test]
    fn off_times_nothing() {
        static TIMER: Timer = Timer::new();
        let held = TIMER.start("save_run");
        assert!(held.started.is_none());
        drop(held);
        assert_eq!(TIMER.snapshot()["timed"], 0);
    }

    /// On counts every transaction and warns only from the threshold up.
    #[test]
    fn on_counts_and_warns_at_the_threshold() {
        static TIMER: Timer = Timer::new();
        assert!(!TIMER.record(4_999, 5));
        assert!(TIMER.record(5_000, 5));
        // A real transaction far below the largest threshold: timed, never warned, even on a
        // loaded machine.
        TIMER.configure(MAX_WARN_MS);
        let held = TIMER.start("save_run");
        assert!(held.started.is_some());
        drop(held);
        let snapshot = TIMER.snapshot();
        assert_eq!(snapshot["timed"], 3);
        assert_eq!(snapshot["warned"], 1);
        assert!(snapshot["held_us"].as_u64().unwrap() >= 9_999);
    }

    /// The threshold is capped at the configuration's maximum.
    #[test]
    fn threshold_is_capped() {
        static TIMER: Timer = Timer::new();
        TIMER.configure(u64::MAX);
        assert_eq!(TIMER.snapshot()["warn_ms"], MAX_WARN_MS);
    }
}
