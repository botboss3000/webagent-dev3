//! LOOP-CPU step counters (counters only; no behaviour change). How often this loop process
//! prepares a run step, sends a model call, ends a prepared step without sending it (by reason)
//! and has a claim refused. Plain atomics, no lock and no statement: the loop's SLOT-COUNTERS
//! row (`loop_members.counters`, written every 10 s) carries a snapshot as `steps`, which the
//! Capacity answer shows under `storage_in_force.loops[i].counters`.
//!
//! The same snapshot carries `hold`: how long the gate hold at the top of each run step spends
//! in each part of the step's preparation ([`Hold`], counters only).
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// One counted event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A step reached its preparation (the step's access inputs, `call_context`).
    Preparation,
    /// A prepared step sent its model call (every fence at dispatch passed).
    Dispatch,
    /// The context was rebuilt because a source or asset fence changed (`rebuild_context`).
    FenceRebuild,
    /// A prepared step started again because the workflow policy changed before dispatch.
    PolicyRestart,
    /// A prepared step started again because the retention or dedup settings changed.
    ConfigRestart,
    /// Context preparation paused the run (`pause_context_preparation`).
    PreparationPaused,
    /// A queued run's claim was refused (a limit held it back).
    ClaimRefused,
    /// RUN-SAVE A4: a step reused its own copy of the run (the fresh counter matched its save).
    RunReused,
    /// RUN-SAVE A4: a step held its own copy but read the run again (the counter had moved or
    /// could not be read).
    RunReread,
}

const EVENTS: usize = 9;
const NAMES: [&str; EVENTS] = [
    "preparations",
    "dispatches",
    "fence_rebuilds",
    "policy_restarts",
    "config_restarts",
    "preparations_paused",
    "claims_refused",
    "runs_reused",
    "runs_reread",
];

/// A set of counters; the process has one ([`note`], [`snapshot`]).
pub struct Counters([AtomicU64; EVENTS]);

impl Counters {
    pub const fn new() -> Self {
        Self([const { AtomicU64::new(0) }; EVENTS])
    }
    pub fn note(&self, event: Event) {
        self.0[event as usize].fetch_add(1, Ordering::Relaxed);
    }
    pub fn count(&self, event: Event) -> u64 {
        self.0[event as usize].load(Ordering::Relaxed)
    }
    pub fn snapshot(&self) -> Value {
        let mut out = serde_json::Map::new();
        for (index, name) in NAMES.iter().enumerate() {
            out.insert(
                (*name).to_owned(),
                json!(self.0[index].load(Ordering::Relaxed)),
            );
        }
        Value::Object(out)
    }
}

impl Default for Counters {
    fn default() -> Self {
        Self::new()
    }
}

static PROCESS: Counters = Counters::new();

/// Count one `event` in this process.
pub fn note(event: Event) {
    PROCESS.note(event);
}

/// This process's count of `event` since start.
pub fn count(event: Event) -> u64 {
    PROCESS.count(event)
}

/// This process's counters since start, by name, with the step hold parts under `hold`.
pub fn snapshot() -> Value {
    let mut out = PROCESS.snapshot();
    out["hold"] = HOLD.snapshot();
    out
}

/// A part of the gate hold a run step takes at its top (run.rs, `execute_run_inner`), in the
/// order a model step passes them. Each mark closes the part that ends there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Reading the run.
    RunRead,
    /// Participation, catalog, steering, model preference, live access and model grant, agent
    /// storage and shutoff.
    Checks,
    /// The step's access inputs (`call_context`) and the workflow policy.
    Policy,
    /// Model phase: optimization, background results, model selection, hydration, fences and
    /// limits.
    Preparation,
    /// Visibility, improvement reports, mode, tool schemas and gating, capability guidance.
    Tools,
    /// Reading the agent's own skill guidance (with its retries).
    SkillRead,
    /// Skill sync, the provider profile, mode and review guidance, gate controls.
    Guidance,
    /// Compaction settings, cache warmth, tool-output retention and dedup, capability.
    Settings,
    /// History placement and projection, the ceiling and the background compaction job.
    Projection,
    /// Context assembly (`components::prepare`).
    Assembly,
    /// Fold decisions after assembly.
    Compaction,
    /// Recording the attempt on the run (saves, workflow record, call options).
    Record,
    /// Preparing the provider request; the hold ends with it.
    ProviderRequest,
}

const PARTS: usize = 13;
const PART_NAMES: [&str; PARTS] = [
    "run_read",
    "checks",
    "policy",
    "preparation",
    "tools",
    "skill_read",
    "guidance",
    "settings",
    "projection",
    "assembly",
    "compaction",
    "record",
    "provider_request",
];

/// Microseconds spent in each [`Part`] and how often each was closed, plus the holds timed.
pub struct HoldCounters {
    holds: AtomicU64,
    count: [AtomicU64; PARTS],
    micros: [AtomicU64; PARTS],
}

impl HoldCounters {
    pub const fn new() -> Self {
        Self {
            holds: AtomicU64::new(0),
            count: [const { AtomicU64::new(0) }; PARTS],
            micros: [const { AtomicU64::new(0) }; PARTS],
        }
    }
    fn add(&self, part: Part, micros: u64) {
        self.count[part as usize].fetch_add(1, Ordering::Relaxed);
        self.micros[part as usize].fetch_add(micros, Ordering::Relaxed);
    }
    /// `{"holds": n, "<part>": {"count": n, "us": n}, ...}`.
    pub fn snapshot(&self) -> Value {
        let mut out = serde_json::Map::new();
        out.insert(
            "holds".to_owned(),
            json!(self.holds.load(Ordering::Relaxed)),
        );
        for (index, name) in PART_NAMES.iter().enumerate() {
            out.insert(
                (*name).to_owned(),
                json!({"count": self.count[index].load(Ordering::Relaxed),
                    "us": self.micros[index].load(Ordering::Relaxed)}),
            );
        }
        Value::Object(out)
    }
}

impl Default for HoldCounters {
    fn default() -> Self {
        Self::new()
    }
}

static HOLD: HoldCounters = HoldCounters::new();

/// Times one step's gate hold part by part (counters only; it decides nothing). Started right
/// after the gate is taken; [`Hold::mark`] closes a part; [`Hold::stop`] is called where the
/// hold ends early (the gate dropped or handed on), after which marks count nothing. Time after
/// the last mark is not counted, so the parts sum to at most the hold.
pub struct Hold {
    counters: &'static HoldCounters,
    last: Instant,
    stopped: bool,
}

impl Hold {
    /// Start timing a hold in this process's counters.
    pub fn start() -> Self {
        Self::start_in(&HOLD)
    }
    fn start_in(counters: &'static HoldCounters) -> Self {
        counters.holds.fetch_add(1, Ordering::Relaxed);
        Self {
            counters,
            last: Instant::now(),
            stopped: false,
        }
    }
    /// The time since the previous mark (or the start) was spent in `part`.
    pub fn mark(&mut self, part: Part) {
        if self.stopped {
            return;
        }
        let now = Instant::now();
        let micros = u64::try_from(now.duration_since(self.last).as_micros()).unwrap_or(u64::MAX);
        self.counters.add(part, micros);
        self.last = now;
    }
    /// The hold ends here without closing a part; later marks count nothing.
    pub fn stop(&mut self) {
        self.stopped = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Event; EVENTS] = [
        Event::Preparation,
        Event::Dispatch,
        Event::FenceRebuild,
        Event::PolicyRestart,
        Event::ConfigRestart,
        Event::PreparationPaused,
        Event::ClaimRefused,
        Event::RunReused,
        Event::RunReread,
    ];

    /// Each event moves its own counter exactly once and no other (own instance, so tests
    /// running at the same time cannot disturb it).
    #[test]
    fn each_event_moves_exactly_its_own_counter_once() {
        let counters = Counters::new();
        for (index, event) in ALL.iter().enumerate() {
            counters.note(*event);
            for (other, check) in ALL.iter().enumerate() {
                assert_eq!(
                    counters.count(*check),
                    u64::from(other <= index),
                    "{event:?}"
                );
            }
        }
        let snapshot = counters.snapshot();
        for name in NAMES {
            assert_eq!(snapshot[name], 1, "{name}");
        }
        assert_eq!(snapshot.as_object().expect("an object").len(), EVENTS);
    }

    /// Each mark closes its own part once; a stopped hold counts nothing more (own instance).
    #[test]
    fn gate_step_hold_marks_close_their_own_part_until_stopped() {
        static COUNTERS: HoldCounters = HoldCounters::new();
        let mut hold = Hold::start_in(&COUNTERS);
        hold.mark(Part::RunRead);
        hold.mark(Part::Checks);
        hold.mark(Part::Checks);
        hold.stop();
        hold.mark(Part::ProviderRequest);
        let snapshot = COUNTERS.snapshot();
        assert_eq!(snapshot["holds"], 1);
        assert_eq!(snapshot["run_read"]["count"], 1);
        assert_eq!(snapshot["checks"]["count"], 2);
        assert_eq!(snapshot["provider_request"]["count"], 0);
        assert_eq!(snapshot["provider_request"]["us"], 0);
        assert_eq!(snapshot.as_object().expect("an object").len(), PARTS + 1);
    }
}
