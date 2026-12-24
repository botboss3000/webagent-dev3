//! What one step does with the record: how a tool result or a build job's end counts
//! ([`observe`], [`observe_job`]) and what happens at the start of a model call ([`at_step`]).

use crate::classify::{classify, classify_job, Counted};
use crate::keys::{
    error_of, job_error_of, job_step_key, signature, step_key, tool_of, SIGNATURE,
    SUCCESS_SIGNATURE,
};
use crate::record::{hour_allows, Op, Outcome, Record, Seen, Trigger, Watch};
use crate::settings::Settings;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What one model turn counted already: a parallel batch that repeats a call, or a call and
/// its error, counts once per step key and once per error key.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Turn {
    #[serde(default)]
    pub turn: u64,
    #[serde(default)]
    pub steps: Vec<String>,
    #[serde(default)]
    pub errors: Vec<String>,
}

impl Turn {
    /// Model turn `turn`: a new turn forgets what the previous one counted.
    pub fn at(&mut self, turn: u64) {
        if self.turn != turn {
            *self = Self {
                turn,
                ..Self::default()
            };
        }
    }

    /// Whether `key` is new in `list`; it is added if so.
    fn first(list: &mut Vec<String>, key: &str) -> bool {
        if list.iter().any(|seen| seen == key) {
            return false;
        }
        list.push(key.to_owned());
        true
    }
}

/// What a step records about the chat for the measurements (no text, no arguments).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A trigger would have moved the chat up.
    WouldMoveUp {
        trigger: Trigger,
        near: bool,
        tool: String,
        class: String,
    },
    /// A trigger would have stopped the agent: its task used its moves, or the chat its
    /// hourly ones.
    WouldStop {
        trigger: Trigger,
        reason: &'static str,
        tool: String,
        class: String,
    },
    /// A window ended: the move would have gone back to Auto.
    WouldEnd {
        trigger: Trigger,
        outcome: Outcome,
        calls: u32,
        tool: String,
    },
    /// A trigger was dropped: too old, another task's, or the chat already on.
    Dropped {
        trigger: Trigger,
        reason: &'static str,
        tool: String,
    },
}

/// How the result of a call counts, as an operation for the chat's record: `None` when it
/// does not. `tool` is the tool the call is judged as; `watch` is the record as the step read
/// it; `task` the run's task.
pub fn observe(
    tool: &str,
    args: &Value,
    result: &Value,
    watch: &Watch,
    turn: &mut Turn,
    task: &str,
) -> Option<Op> {
    let counted = classify(tool, args, result)?;
    let step = step_key(tool, args);
    match counted {
        Counted::Success => {
            let sig = signature(tool, args, SUCCESS_SIGNATURE);
            let watched = watch.steps.contains(&step)
                || (!sig.is_empty() && watch.tools.iter().any(|t| t == tool));
            watched.then(|| Op::Success {
                step,
                sig,
                job: None,
            })
        }
        // An identical repeat of a call that failed: the model is stuck on the step.
        Counted::Held => {
            (watch.steps.contains(&step) && Turn::first(&mut turn.steps, &step)).then(|| {
                Op::Failure {
                    task: task.to_owned(),
                    step,
                    count_step: true,
                    error: None,
                    sig: Vec::new(),
                    job: None,
                }
            })
        }
        Counted::Failure(kind) => {
            let action = args["action"].as_str().unwrap_or_default();
            let error = error_of(tool, action, &kind, args, result)
                .filter(|line| Turn::first(&mut turn.errors, &line.key))
                .map(Seen::from);
            let count_step = Turn::first(&mut turn.steps, &step);
            (count_step || error.is_some()).then(|| Op::Failure {
                task: task.to_owned(),
                sig: signature(tool, args, SIGNATURE),
                step,
                count_step,
                error,
                job: None,
            })
        }
    }
}

/// How a build job's end counts: a failed test or compile is a failure of the step
/// `job|check|<check>` (`job|build|` for a release), a completed job its success. `None` for
/// a result that is not a job's end (a stalled job returned early, a status read) or a
/// failure the agent did not cause.
pub fn observe_job(args: &Value, output: &Value, task: &str) -> Option<Op> {
    let job = output["job_id"]
        .as_str()
        .filter(|job| !job.is_empty())?
        .to_owned();
    let step = job_step_key(args);
    Some(match classify_job(output)? {
        Counted::Success => Op::Success {
            step,
            sig: Vec::new(),
            job: Some(job),
        },
        _ => Op::Failure {
            task: task.to_owned(),
            step,
            count_step: true,
            error: job_error_of(output).map(Seen::from),
            sig: Vec::new(),
            job: Some(job),
        },
    })
}

/// At the start of a model call of `task`: report a window that ended, end one that used its
/// calls, and act on a trigger that is due. A trigger acts only for its own task and while it
/// is younger than `max_idle_minutes`; otherwise it is dropped. Within its task's moves and
/// the chat's hourly ones it moves the chat up (in this release: opens a shadow window);
/// past them it would stop the agent.
pub fn at_step(
    record: &Record,
    task: &str,
    now: u64,
    settings: &Settings,
) -> (Vec<Op>, Vec<Event>) {
    let mut ops = Vec::new();
    let mut events = Vec::new();
    if let Some(closed) = &record.closed {
        events.push(Event::WouldEnd {
            trigger: closed.trigger,
            outcome: closed.outcome,
            calls: closed.calls,
            tool: tool_of(&closed.step).to_owned(),
        });
        ops.push(Op::ClosedReported);
    }
    let mut open = record.on.is_some() || record.shadow.is_some();
    if let Some(window) = record
        .shadow
        .as_ref()
        .filter(|window| window.calls >= settings.max_calls)
    {
        events.push(Event::WouldEnd {
            trigger: window.trigger,
            outcome: if window.tried {
                Outcome::CallLimit
            } else {
                Outcome::CallLimitUntried
            },
            calls: window.calls,
            tool: tool_of(&window.step).to_owned(),
        });
        ops.push(Op::ShadowClose);
        open = record.on.is_some();
    }
    let Some(due) = &record.due else {
        return (ops, events);
    };
    let tool = tool_of(&due.step).to_owned();
    let dropped = if open {
        Some("already_on")
    } else if now.saturating_sub(due.at) > u64::from(settings.max_idle_minutes) * 60 {
        Some("stale")
    } else if due.task != task {
        Some("other_task")
    } else {
        None
    };
    if let Some(reason) = dropped {
        events.push(Event::Dropped {
            trigger: due.trigger,
            reason,
            tool,
        });
        ops.push(Op::Discard);
        return (ops, events);
    }
    let moved = record.tasks.get(task);
    let used = moved.map_or(0, |moves| moves.moves);
    let stop = if used >= settings.moves_per_task {
        // The open product question (docs/auto-plus.md, "Planned"): past its moves a task stops
        // and reports. Measured apart: a step that already moved up, or a new one.
        Some(
            if moved.is_some_and(|moves| moves.steps.contains(&due.step)) {
                "task_budget"
            } else {
                "task_budget_other_step"
            },
        )
    } else if !hour_allows(record, settings, now) {
        Some("hour_cap")
    } else {
        None
    };
    match stop {
        Some(reason) => {
            // A task stops once: with moves on, the agent stopped and reported at the first.
            if !record.tasks.get(task).is_some_and(|moves| moves.stopped) {
                events.push(Event::WouldStop {
                    trigger: due.trigger,
                    reason,
                    tool,
                    class: due.class.clone(),
                });
            }
            ops.push(Op::Stop);
        }
        None => {
            events.push(Event::WouldMoveUp {
                trigger: due.trigger,
                near: due.near,
                tool,
                class: due.class.clone(),
            });
            ops.push(Op::Open {
                task: task.to_owned(),
            });
        }
    }
    (ops, events)
}
