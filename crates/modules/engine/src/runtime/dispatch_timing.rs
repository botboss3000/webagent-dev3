//! DISPATCH-TIMING (diagnostics only; no behaviour change). The loop's per-account dispatch
//! steps (the account gate, loop commands, follow-ups, message queues and the run index) each
//! await the account database. A wait that never ends stops every account's queued runs until
//! the watchdog restarts the loop, and the watchdog only names the stage.
//!
//! [`watch`] logs a warning naming the step and the account each time a step has waited another
//! `diagnostics.dispatch_wait_warn_ms` (loop configuration, read live; 0 = off), and keeps
//! waiting: it never cancels the step. [`Pass`] logs one line per account pass with each step's
//! duration, at info level under this module's log target, which `config/system/logging.json`
//! turns on or off (docs/logging.md).
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Largest threshold the configuration accepts, in milliseconds.
pub const MAX_WARN_MS: u64 = 60_000;
/// Threshold when the configuration leaves it out.
pub const DEFAULT_WARN_MS: u64 = 10_000;

static WARN_MS: AtomicU64 = AtomicU64::new(DEFAULT_WARN_MS);

/// Set this process's threshold from `diagnostics.dispatch_wait_warn_ms` (0 = off).
pub fn configure(warn_ms: u64) {
    WARN_MS.store(warn_ms.min(MAX_WARN_MS), Ordering::Relaxed);
}

/// Await `step` of `account`'s dispatch, warning each time it has waited another threshold.
pub async fn watch<T>(step: &'static str, account: &str, future: impl Future<Output = T>) -> T {
    let warn_ms = WARN_MS.load(Ordering::Relaxed);
    if warn_ms == 0 {
        return future.await;
    }
    let started = Instant::now();
    let mut future = std::pin::pin!(future);
    loop {
        tokio::select! {
            output = &mut future => return output,
            () = tokio::time::sleep(Duration::from_millis(warn_ms)) => {
                tracing::warn!(
                    step,
                    account,
                    waited_ms = started.elapsed().as_millis() as u64,
                    "Loop dispatch step still waiting"
                );
            }
        }
    }
}

/// One account pass's step durations; logged by [`Pass::finish`] when the target is enabled.
pub struct Pass {
    /// None when the timing line is off: no clock reads.
    last: Option<Instant>,
    steps: Vec<(&'static str, u64)>,
}

impl Pass {
    pub fn start() -> Self {
        let on = tracing::enabled!(tracing::Level::INFO);
        Self {
            last: on.then(Instant::now),
            steps: Vec::new(),
        }
    }
    /// Record the time since the previous mark as `step`.
    pub fn mark(&mut self, step: &'static str) {
        if let Some(last) = self.last {
            let now = Instant::now();
            self.steps
                .push((step, now.duration_since(last).as_millis() as u64));
            self.last = Some(now);
        }
    }
    pub fn finish(self, account: &str) {
        if self.last.is_none() {
            return;
        }
        let total: u64 = self.steps.iter().map(|(_, ms)| ms).sum();
        let steps = self
            .steps
            .iter()
            .map(|(step, ms)| format!("{step}={ms}"))
            .collect::<Vec<_>>()
            .join(" ");
        tracing::info!(account, total_ms = total, steps, "Loop dispatch pass");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A step that finishes returns its output whatever the threshold.
    #[tokio::test]
    async fn returns_the_step_output() {
        assert_eq!(watch("commands", "a", async { 7 }).await, 7);
    }

    /// With no subscriber the timing line is off and reads no clock.
    #[test]
    fn pass_off_without_subscriber() {
        let mut pass = Pass::start();
        pass.mark("commands");
        assert!(pass.steps.is_empty());
        pass.finish("a");
    }
}
