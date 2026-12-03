//! LOOP-CPU step counters (counters only; no behaviour change). How often this loop process
//! prepares a run step, sends a model call, ends a prepared step without sending it (by reason)
//! and has a claim refused. Plain atomics, no lock and no statement: the loop's SLOT-COUNTERS
//! row (`loop_members.counters`, written every 10 s) carries a snapshot as `steps`, which the
//! Capacity answer shows under `storage_in_force.loops[i].counters`.
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};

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

/// This process's counters since start, by name.
pub fn snapshot() -> Value {
    PROCESS.snapshot()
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
        assert_eq!(snapshot.as_object().unwrap().len(), EVENTS);
    }
}
