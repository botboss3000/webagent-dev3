//! Content-free timing counters for message admission in this process: how long admissions
//! wait for and hold the API gate, how long slot reconcile passes take and how many accounts
//! they walk, and how long the slot transaction takes. Counts and microseconds only; they
//! start at zero when the process starts and only grow, so a measurement reads them before and
//! after and takes the difference.
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// One timed step: how many times it ran and its total and longest time in microseconds.
pub struct Timer {
    count: AtomicU64,
    total_us: AtomicU64,
    max_us: AtomicU64,
}

impl Timer {
    const fn new() -> Self {
        Self {
            count: AtomicU64::new(0),
            total_us: AtomicU64::new(0),
            max_us: AtomicU64::new(0),
        }
    }

    /// Count one run of the step that took `elapsed`.
    pub fn record(&self, elapsed: Duration) {
        let micros = u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX);
        self.count.fetch_add(1, Relaxed);
        self.total_us.fetch_add(micros, Relaxed);
        self.max_us.fetch_max(micros, Relaxed);
    }

    /// Start timing a step that ends when the returned value is dropped.
    #[must_use]
    pub fn start(&'static self) -> Running {
        Running {
            timer: self,
            started: Instant::now(),
        }
    }

    fn report(&self) -> Value {
        json!({
            "count": self.count.load(Relaxed),
            "total_us": self.total_us.load(Relaxed),
            "max_us": self.max_us.load(Relaxed),
        })
    }
}

/// A step being timed; records its time when dropped (also on an early return or an error).
pub struct Running {
    timer: &'static Timer,
    started: Instant,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.timer.record(self.started.elapsed());
    }
}

/// Waiting for the API gate (shared mode) before an admission (`send_message`).
pub static GATE_WAIT: Timer = Timer::new();
/// Waiting for the admission's account stripes, after the gate.
pub static STRIPE_WAIT: Timer = Timer::new();
/// Holding the API gate and stripes during an admission, until `send_message` returns.
pub static GATE_HOLD: Timer = Timer::new();
/// Waiting for the process-wide slot reconcile lock.
pub static RECONCILE_WAIT: Timer = Timer::new();
/// One slot reconcile pass, from taking its lock to its commit.
pub static RECONCILE_PASS: Timer = Timer::new();
/// Accounts a reconcile pass walked (changed since its last pass), summed over all passes.
pub static RECONCILE_ACCOUNTS: AtomicU64 = AtomicU64::new(0);
/// Reconcile callers that took the result of a pass another caller ran after they arrived.
pub static RECONCILE_SHARED: AtomicU64 = AtomicU64::new(0);
/// The check before each count for set-aside slots whose run is going again (R5).
pub static RETAKE_CHECK: Timer = Timer::new();
/// Reservations that would have been refused and ran a full pass before counting again (R5).
pub static REFUSAL_PASSES: AtomicU64 = AtomicU64::new(0);
/// The slot reserve's own `app.db` write transaction, from begin to commit.
pub static SLOT_TRANSACTION: Timer = Timer::new();

/// All counters as one content-free report.
#[must_use]
pub fn report() -> Value {
    json!({
        "schema_version": 1,
        "scope": "this process since it started",
        "gate_wait": GATE_WAIT.report(),
        "stripe_wait": STRIPE_WAIT.report(),
        "gate_hold": GATE_HOLD.report(),
        "reconcile_wait": RECONCILE_WAIT.report(),
        "reconcile_pass": RECONCILE_PASS.report(),
        "reconcile_accounts": RECONCILE_ACCOUNTS.load(Relaxed),
        "reconcile_shared": RECONCILE_SHARED.load(Relaxed),
        "slot_transaction": SLOT_TRANSACTION.report(),
        "retake_check": RETAKE_CHECK.report(),
        "refusal_passes": REFUSAL_PASSES.load(Relaxed),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timer_counts_sums_and_keeps_the_longest() {
        static TIMER: Timer = Timer::new();
        TIMER.record(Duration::from_micros(30));
        TIMER.record(Duration::from_micros(10));
        drop(TIMER.start());
        let report = TIMER.report();
        assert_eq!(report["count"], 3);
        assert!(report["total_us"].as_u64().unwrap() >= 40);
        assert!(report["max_us"].as_u64().unwrap() >= 30);
    }

    #[test]
    fn the_report_names_every_counter() {
        let report = report();
        assert_eq!(report["schema_version"], 1);
        for name in [
            "gate_wait",
            "stripe_wait",
            "gate_hold",
            "reconcile_wait",
            "reconcile_pass",
            "slot_transaction",
            "retake_check",
        ] {
            assert!(report[name]["count"].is_u64(), "{name}");
        }
        assert!(report["reconcile_accounts"].is_u64());
        assert!(report["reconcile_shared"].is_u64());
        assert!(report["refusal_passes"].is_u64());
    }
}
