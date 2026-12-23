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
    /// A step took the gate back after a read-only window and found its run written meanwhile,
    /// so it started again from the top (run.rs, `regain`).
    StepRestart,
    /// After two restarts in a row a step kept the gate through its whole preparation.
    HeldThrough,
}

const EVENTS: usize = 11;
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
    "step_restarts",
    "steps_held_through",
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

/// This process's counters since start, by name, with the step hold parts under `hold` and the
/// run save timings under `run_save`.
pub fn snapshot() -> Value {
    let mut out = PROCESS.snapshot();
    out["hold"] = HOLD.snapshot();
    out["run_save"] = run_save_snapshot();
    out
}

/// LONG-CHATS stage 0 (docs/roadmap/long-runs-incremental.md): where a run save spends its time,
/// counters only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunTime {
    /// A whole run save (`save_run_inner`), every exit included.
    Save,
    /// The claim's write of the run it takes (under the loop's lock).
    ClaimWrite,
    /// Unsealing the stored run record inside a save.
    MetadataUnseal,
}

const RUN_TIMES: usize = 3;
const RUN_TIME_NAMES: [&str; RUN_TIMES] = ["save", "claim_write", "metadata_unseal"];
static RUN_COUNT: [AtomicU64; RUN_TIMES] = [const { AtomicU64::new(0) }; RUN_TIMES];
static RUN_MICROS: [AtomicU64; RUN_TIMES] = [const { AtomicU64::new(0) }; RUN_TIMES];

/// Times one [`RunTime`] from `start` until it is dropped.
pub struct RunTimer(RunTime, Instant);

impl RunTimer {
    pub fn start(kind: RunTime) -> Self {
        Self(kind, Instant::now())
    }
}

impl Drop for RunTimer {
    fn drop(&mut self) {
        let micros = u64::try_from(self.1.elapsed().as_micros()).unwrap_or(u64::MAX);
        RUN_COUNT[self.0 as usize].fetch_add(1, Ordering::Relaxed);
        RUN_MICROS[self.0 as usize].fetch_add(micros, Ordering::Relaxed);
    }
}

/// `{"save": {"count": n, "us": n}, "claim_write": {...}, "metadata_unseal": {...}}`.
pub fn run_save_snapshot() -> Value {
    let mut out = serde_json::Map::new();
    for (index, name) in RUN_TIME_NAMES.iter().enumerate() {
        out.insert(
            (*name).to_owned(),
            json!({"count": RUN_COUNT[index].load(Ordering::Relaxed),
                "us": RUN_MICROS[index].load(Ordering::Relaxed)}),
        );
    }
    Value::Object(out)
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
/// `free_*` count the time a part spent in a read-only window, with the gate let go.
pub struct HoldCounters {
    holds: AtomicU64,
    count: [AtomicU64; PARTS],
    micros: [AtomicU64; PARTS],
    free_count: [AtomicU64; PARTS],
    free_micros: [AtomicU64; PARTS],
}

impl HoldCounters {
    pub const fn new() -> Self {
        Self {
            holds: AtomicU64::new(0),
            count: [const { AtomicU64::new(0) }; PARTS],
            micros: [const { AtomicU64::new(0) }; PARTS],
            free_count: [const { AtomicU64::new(0) }; PARTS],
            free_micros: [const { AtomicU64::new(0) }; PARTS],
        }
    }
    fn add(&self, part: Part, micros: u64, held: bool) {
        let (count, sum) = if held {
            (&self.count, &self.micros)
        } else {
            (&self.free_count, &self.free_micros)
        };
        count[part as usize].fetch_add(1, Ordering::Relaxed);
        sum[part as usize].fetch_add(micros, Ordering::Relaxed);
    }
    /// `{"holds": n, "<part>": {"count": n, "us": n}, ..., "free": {"<part>": {...}, ...}}`:
    /// the parts at the top count only time under the gate.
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
        let mut free = serde_json::Map::new();
        for (index, name) in PART_NAMES.iter().enumerate() {
            free.insert(
                (*name).to_owned(),
                json!({"count": self.free_count[index].load(Ordering::Relaxed),
                    "us": self.free_micros[index].load(Ordering::Relaxed)}),
            );
        }
        out.insert("free".to_owned(), Value::Object(free));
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
/// the last mark is not counted, so the parts sum to at most the hold. Between
/// [`Hold::release`] and [`Hold::regained`] marks count as `free` (gate let go); the wait to
/// take the gate back is counted by neither.
pub struct Hold {
    counters: &'static HoldCounters,
    last: Instant,
    stopped: bool,
    held: bool,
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
            held: true,
        }
    }
    /// The time since the previous mark (or the start) was spent in `part`.
    pub fn mark(&mut self, part: Part) {
        if self.stopped {
            return;
        }
        let now = Instant::now();
        let micros = u64::try_from(now.duration_since(self.last).as_micros()).unwrap_or(u64::MAX);
        self.counters.add(part, micros, self.held);
        self.last = now;
    }
    /// The gate is let go for a read-only window: `part` closes its held time, and later marks
    /// count as free until [`Self::regained`].
    pub fn release(&mut self, part: Part) {
        self.mark(part);
        self.held = false;
    }
    /// The gate is about to be taken back: `part` closes its free time. Called before the wait.
    pub fn regaining(&mut self, part: Part) {
        self.mark(part);
    }
    /// The gate is held again: the wait since [`Self::regaining`] is not counted.
    pub fn regained(&mut self) {
        self.last = Instant::now();
        self.held = true;
    }
    /// The hold ends here without closing a part; later marks count nothing.
    pub fn stop(&mut self) {
        self.stopped = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_timer_counts_once_when_dropped() {
        let count = || {
            run_save_snapshot()["claim_write"]["count"]
                .as_u64()
                .unwrap()
        };
        let before = count();
        drop(RunTimer::start(RunTime::ClaimWrite));
        // Other tests may time claims at the same moment: at least this one is counted.
        assert!(count() > before);
        assert!(snapshot()["run_save"]["metadata_unseal"]["us"].is_u64());
    }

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
        Event::StepRestart,
        Event::HeldThrough,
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
        assert_eq!(snapshot.as_object().expect("an object").len(), PARTS + 2);
        assert_eq!(snapshot["free"]["checks"]["count"], 0);
    }

    /// Marks between release and regained count as free, not held; the wait is not counted.
    #[test]
    fn gate_step_hold_free_window_counts_apart_from_the_hold() {
        static COUNTERS: HoldCounters = HoldCounters::new();
        let mut hold = Hold::start_in(&COUNTERS);
        hold.release(Part::Preparation);
        hold.mark(Part::Preparation);
        hold.regaining(Part::Tools);
        std::thread::sleep(std::time::Duration::from_millis(5));
        hold.regained();
        hold.mark(Part::Tools);
        let snapshot = COUNTERS.snapshot();
        assert_eq!(snapshot["preparation"]["count"], 1);
        assert_eq!(snapshot["free"]["preparation"]["count"], 1);
        assert_eq!(snapshot["free"]["tools"]["count"], 1);
        assert_eq!(snapshot["tools"]["count"], 1);
        // The 5 ms wait to take the gate back is in neither the held nor the free part.
        assert!(snapshot["tools"]["us"].as_u64().unwrap() < 5_000);
        assert!(snapshot["free"]["tools"]["us"].as_u64().unwrap() < 5_000);
    }
}
