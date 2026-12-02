//! Revision shadow sampling under load (handoff 35 of the unified plan).
//!
//! The revision shadow (`revision_shadow`) reads the revision vector at each step top and again
//! at each check, only to count whether the revision answer would have agreed with the full
//! recomputation. Under high load this module lets it compare only a sample of those checks;
//! nothing here takes part in any decision: the real check, the dispatch fences and the
//! revision triggers run exactly as before, and `shadow_check_at` returns nothing.
//!
//! - **Signal:** this loop process's runs in flight against its share of the server's run limit,
//!   `scheduler.max_active_runs / scheduler.loops` rounded up (at least 1; a limit of 0 is no
//!   ceiling and never switches sampling on). The limit is server-wide (admission counts every
//!   loop's runs against it), so the share is what one loop can hold when the server is full.
//!   Published by the scheduler where it already holds the values (`note_in_flight` after each
//!   insert into or removal from `active`, `configure` when the pass adopts the live config).
//!   Atomics only: no new lock, no database read. With one agent at the default per-agent cap
//!   (half the limit) the threshold is not reached, by intent: sampling is for a server near
//!   its run limit.
//! - **Gauge** (`next`): on at `high_percent` or more; off after runs in flight stayed below
//!   `low_percent` for `hold_seconds`. Between the two it keeps its state (no flicker).
//! - **Per-kind countdown:** while on, one check in `sample_every` of each kind is compared, so
//!   every kind keeps evidence. A due kind waits for its next check that has a starting point.
//! - **Step top:** while on, the starting point (vector + baseline) is read only when a due kind
//!   asked for one and found none (its `wanted` mark), so a kind that never occurs never forces
//!   a read; that kind compares one check later. A mark pays for at most `WANTED_READS` step
//!   tops: if the kind has not compared by then (a rare kind), the mark is dropped and the kind
//!   waits `sample_every - 1` more of its own checks before it is due again. Otherwise the step forgets the run's remembered
//!   baseline, so a compared check always uses a starting point read at the top of its own step
//!   and a skipped check can never leave an older one to be compared later.
use super::config::{RevisionShadow, Sampling};
use super::revision_shadow::{Kind, KINDS};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicU8, Ordering};

/// The gauge's state: sampling on, and since when runs in flight stayed below `low_percent`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gauge {
    pub on: bool,
    pub below_since_ms: Option<i64>,
}

/// The gauge after one observation at `now_ms` (pure: tests pass their own clock).
#[must_use]
pub fn next(
    state: Gauge,
    in_flight: u64,
    ceiling: u64,
    settings: &RevisionShadow,
    now_ms: i64,
) -> Gauge {
    const ON: Gauge = Gauge {
        on: true,
        below_since_ms: None,
    };
    match settings.sampling {
        Sampling::Off => Gauge::default(),
        Sampling::Always => ON,
        Sampling::UnderLoad => {
            // No ceiling reads as no load.
            let percent = in_flight
                .saturating_mul(100)
                .checked_div(ceiling)
                .unwrap_or(0);
            if percent >= u64::from(settings.high_percent) {
                return ON;
            }
            if !state.on {
                return Gauge::default();
            }
            if percent >= u64::from(settings.low_percent) {
                return ON;
            }
            let since = state.below_since_ms.unwrap_or(now_ms);
            let hold_ms =
                i64::try_from(settings.hold_seconds.saturating_mul(1000)).unwrap_or(i64::MAX);
            if now_ms.saturating_sub(since) >= hold_ms {
                Gauge::default()
            } else {
                Gauge {
                    on: true,
                    below_since_ms: Some(since),
                }
            }
        }
    }
}

const NONE: i64 = i64::MIN;

/// Step-top reads one wanted mark may cause before it is dropped (a rare kind then waits
/// another `sample_every - 1` of its own checks).
pub const WANTED_READS: u32 = 4;

/// One loop's share of the server's run limit: `limit / loops` rounded up, at least 1; 0 (no
/// ceiling) stays 0, which never switches sampling on.
#[must_use]
pub fn share(limit: usize, loops: u32) -> u64 {
    let limit = u64::try_from(limit).unwrap_or(u64::MAX);
    if limit == 0 {
        return 0;
    }
    limit.div_ceil(u64::from(loops.max(1))).max(1)
}

/// One loop process's sampling state, in atomics. `SAMPLER` is the process's; tests use their
/// own value (`Sampler::new`, or `scope` around engine calls).
pub struct Sampler {
    mode: AtomicU8,
    high_percent: AtomicU32,
    low_percent: AtomicU32,
    hold_seconds: AtomicU64,
    sample_every: AtomicU32,
    in_flight: AtomicU64,
    ceiling: AtomicU64,
    on: AtomicBool,
    below_since_ms: AtomicI64,
    /// When the current on/off state began (ms; 0 = since the process started).
    since_ms: AtomicI64,
    /// Sampling switched on or off and the per-loop row has not been taken since (it is written
    /// at the next check's flush).
    flipped: AtomicBool,
    /// The mode, ceiling or runs in flight changed since the row was taken (written at the next
    /// regular flush; an idle loop with nothing changed writes nothing).
    changed: AtomicBool,
    /// Checks of each kind to skip before the next compared one (0 = due).
    left: [AtomicU32; KINDS.len()],
    /// A due check of the kind found no starting point: the next step top reads one. Cleared
    /// when the kind compares, when its read budget is spent and when sampling switches off.
    wanted: [AtomicBool; KINDS.len()],
    /// Step-top reads a wanted mark may still cause (`WANTED_READS` when set).
    budget: [AtomicU32; KINDS.len()],
}

impl Sampler {
    /// Compare every check until `configure` is called (the API process never calls it).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            mode: AtomicU8::new(0),
            high_percent: AtomicU32::new(80),
            low_percent: AtomicU32::new(60),
            hold_seconds: AtomicU64::new(60),
            sample_every: AtomicU32::new(10),
            in_flight: AtomicU64::new(0),
            ceiling: AtomicU64::new(0),
            on: AtomicBool::new(false),
            below_since_ms: AtomicI64::new(NONE),
            since_ms: AtomicI64::new(0),
            flipped: AtomicBool::new(false),
            changed: AtomicBool::new(false),
            left: [
                AtomicU32::new(0),
                AtomicU32::new(0),
                AtomicU32::new(0),
                AtomicU32::new(0),
                AtomicU32::new(0),
            ],
            wanted: [
                AtomicBool::new(false),
                AtomicBool::new(false),
                AtomicBool::new(false),
                AtomicBool::new(false),
                AtomicBool::new(false),
            ],
            budget: [
                AtomicU32::new(0),
                AtomicU32::new(0),
                AtomicU32::new(0),
                AtomicU32::new(0),
                AtomicU32::new(0),
            ],
        }
    }

    /// The validated live settings, the server's run limit (`scheduler.max_active_runs`) and
    /// the loop count (`scheduler.loops`): the gauge's ceiling is this loop's share of the limit.
    pub fn configure(&self, settings: &RevisionShadow, limit: usize, loops: u32) {
        let mode = match settings.sampling {
            Sampling::Off => 0,
            Sampling::UnderLoad => 1,
            Sampling::Always => 2,
        };
        let ceiling = share(limit, loops);
        // Bitwise `|`: both swaps always run.
        if (self.mode.swap(mode, Ordering::Relaxed) != mode)
            | (self.ceiling.swap(ceiling, Ordering::Relaxed) != ceiling)
        {
            self.changed.store(true, Ordering::Relaxed);
        }
        self.high_percent
            .store(settings.high_percent, Ordering::Relaxed);
        self.low_percent
            .store(settings.low_percent, Ordering::Relaxed);
        self.hold_seconds
            .store(settings.hold_seconds, Ordering::Relaxed);
        self.sample_every
            .store(settings.sample_every.max(1), Ordering::Relaxed);
    }

    /// This loop's runs in flight (`active.len()`, read where the scheduler holds it).
    pub fn note_in_flight(&self, runs: usize) {
        let runs = u64::try_from(runs).unwrap_or(u64::MAX);
        if self.in_flight.swap(runs, Ordering::Relaxed) != runs {
            self.changed.store(true, Ordering::Relaxed);
        }
    }

    /// The settings as last configured.
    #[must_use]
    pub fn settings(&self) -> RevisionShadow {
        RevisionShadow {
            sampling: match self.mode.load(Ordering::Relaxed) {
                1 => Sampling::UnderLoad,
                2 => Sampling::Always,
                _ => Sampling::Off,
            },
            high_percent: self.high_percent.load(Ordering::Relaxed),
            low_percent: self.low_percent.load(Ordering::Relaxed),
            hold_seconds: self.hold_seconds.load(Ordering::Relaxed),
            sample_every: self.sample_every.load(Ordering::Relaxed).max(1),
        }
    }

    /// Re-evaluates the gauge at `now_ms`; whether sampling is on.
    pub fn refresh(&self, now_ms: i64) -> bool {
        let below = self.below_since_ms.load(Ordering::Relaxed);
        let state = Gauge {
            on: self.on.load(Ordering::Relaxed),
            below_since_ms: (below != NONE).then_some(below),
        };
        let gauge = next(
            state,
            self.in_flight.load(Ordering::Relaxed),
            self.ceiling.load(Ordering::Relaxed),
            &self.settings(),
            now_ms,
        );
        self.below_since_ms
            .store(gauge.below_since_ms.unwrap_or(NONE), Ordering::Relaxed);
        if self.on.swap(gauge.on, Ordering::Relaxed) != gauge.on {
            self.since_ms.store(now_ms, Ordering::Relaxed);
            self.flipped.store(true, Ordering::Relaxed);
            if !gauge.on {
                for wanted in &self.wanted {
                    wanted.store(false, Ordering::Relaxed);
                }
            }
        }
        gauge.on
    }

    /// At a step top: read the starting point? Always while sampling is off or compares every
    /// check; while on, only when a due kind asked for one and found none (each read spends one
    /// of that mark's `WANTED_READS`).
    pub fn step_top(&self, now_ms: i64) -> bool {
        if !self.refresh(now_ms) {
            return true;
        }
        let every = self.sample_every.load(Ordering::Relaxed);
        if every <= 1 {
            return true;
        }
        let mut read = false;
        for (index, wanted) in self.wanted.iter().enumerate() {
            if !wanted.load(Ordering::Relaxed) {
                continue;
            }
            read = true;
            // This read spends one from the mark; the last one drops it and restarts the
            // kind's countdown, so a rare kind cannot keep every step top reading.
            let left = self.budget[index]
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                    Some(value.saturating_sub(1))
                })
                .unwrap_or(0)
                .saturating_sub(1);
            if left == 0 {
                wanted.store(false, Ordering::Relaxed);
                self.left[index].store(every - 1, Ordering::Relaxed);
            }
        }
        read
    }

    /// A check of `kind`: compare it? Always while sampling is off. While on, a due kind is
    /// compared when the check has a starting point (`has_baseline`), then waits
    /// `sample_every - 1` checks; a due check without one is skipped, the kind stays due and is
    /// marked wanted so the next step top reads a starting point.
    pub fn check(&self, kind: Kind, has_baseline: bool, now_ms: i64) -> bool {
        if !self.refresh(now_ms) {
            return true;
        }
        let every = self.sample_every.load(Ordering::Relaxed).max(1);
        let left = &self.left[kind as usize];
        let wanted = &self.wanted[kind as usize];
        match left.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
            if value == 0 {
                has_baseline.then_some(every - 1)
            } else {
                Some(value.min(every) - 1)
            }
        }) {
            Ok(0) => {
                wanted.store(false, Ordering::Relaxed);
                true
            }
            Ok(_) => false,
            Err(_) => {
                if !wanted.swap(true, Ordering::Relaxed) {
                    self.budget[kind as usize].store(WANTED_READS, Ordering::Relaxed);
                }
                false
            }
        }
    }

    /// Whether a due check of `kind` asked for a starting point and has not compared since.
    #[must_use]
    pub fn wanted(&self, kind: Kind) -> bool {
        self.wanted[kind as usize].load(Ordering::Relaxed)
    }


    /// The per-loop report row as last evaluated.
    #[must_use]
    pub fn state(&self) -> LoopRow {
        LoopRow {
            on: self.on.load(Ordering::Relaxed),
            since_ms: self.since_ms.load(Ordering::Relaxed),
            in_flight: self.in_flight.load(Ordering::Relaxed),
            ceiling: self.ceiling.load(Ordering::Relaxed),
            mode: self.mode.load(Ordering::Relaxed),
        }
    }

    /// The row to write when something changed since the last one was taken, clearing both
    /// flags whether or not the caller then writes it (a process without a loop place writes
    /// none, and its flags must not stay set).
    pub fn take_row(&self) -> Option<LoopRow> {
        // Bitwise `|`: both flags are always cleared.
        let taken = self.flipped.swap(false, Ordering::Relaxed)
            | self.changed.swap(false, Ordering::Relaxed);
        taken.then(|| self.state())
    }

    /// Writing the row failed: try again at the next regular flush, never at once, so a
    /// failing database is not written at every check.
    pub fn retry_row(&self) {
        self.changed.store(true, Ordering::Relaxed);
    }

    /// Checks of `kind` still to skip before its next compared one (0 = due).
    #[must_use]
    pub fn waiting(&self, kind: Kind) -> u32 {
        self.left[kind as usize].load(Ordering::Relaxed)
    }

    /// Whether sampling switched on or off since the per-loop row was last taken.
    #[must_use]
    pub fn flipped(&self) -> bool {
        self.flipped.load(Ordering::Relaxed)
    }
}

/// One loop's sampling state for the report (`mode`: 0 off, 1 under load, 2 always).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoopRow {
    pub on: bool,
    pub since_ms: i64,
    pub in_flight: u64,
    pub ceiling: u64,
    pub mode: u8,
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

/// This process's sampler.
pub static SAMPLER: Sampler = Sampler::new();

tokio::task_local! {
    static OVERRIDE: &'static Sampler;
}

/// The sampler for the current task: an override set by `scope`, otherwise `SAMPLER`.
#[must_use]
pub fn current() -> &'static Sampler {
    OVERRIDE.try_with(|sampler| *sampler).unwrap_or(&SAMPLER)
}

/// Runs `future` with `sampler` in place of the process's, for this task only (tests: a test
/// never changes the sampler other tests' checks use).
pub async fn scope<F: std::future::Future>(sampler: &'static Sampler, future: F) -> F::Output {
    OVERRIDE.scope(sampler, future).await
}

/// Milliseconds since the Unix epoch.
#[must_use]
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
#[path = "shadow_sampling_tests.rs"]
mod tests;
