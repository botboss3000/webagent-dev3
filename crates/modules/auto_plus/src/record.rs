//! The chat's record `auto_plus:{sid}` and the changes runs stage on it.

use crate::keys::{self, cut, similar, tool_of, ErrorLine};
use crate::settings::{Settings, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Key prefix of the chat's record (`auto_plus:{sid}`), kept in the chat owner's user
/// database and deleted with the chat.
pub const PREFIX: &str = "auto_plus";

/// Most step counts, and most error counts, one chat keeps; the least recent go first.
const MAX_KEYS: usize = 16;
/// Most tasks whose moves are remembered.
const MAX_TASKS: usize = 20;
/// Step keys kept per task: the most moves a task can have (`moves_per_task` at most 5).
const MAX_MOVED_STEPS: usize = 5;
/// Most build job and background task ids remembered as counted.
const MAX_JOBS: usize = 20;
/// Most step keys a run watches for a success worth counting.
const MAX_WATCHED: usize = 64;
/// Longest key kept.
const MAX_TEXT: usize = 240;
/// Longest error class kept.
const MAX_CLASS: usize = 64;
/// The hourly cap's rolling window, in seconds.
const HOUR: u64 = 3600;

/// The record of chat `sid`.
pub fn key(sid: &str) -> String {
    format!("{PREFIX}:{sid}")
}

/// What the app keeps about Auto-plus for one chat. Every field has a default, so a record a
/// newer release wrote still reads, and fields this release does not know are kept.
///
/// Counts belong to the chat, not to a request: a typed "try again" keeps them. A count ends
/// when its step succeeds or `max_idle_minutes` after its latest failure, and a repeat of an
/// error counts only within `repeat_calls` model calls of its first failure.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Record {
    #[serde(default)]
    pub schema_version: u32,
    /// Set while the chat is on Auto-plus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Marker>,
    /// The move a person chose to leave ("Back to Auto"), until the engine acts on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leave_requested: Option<String>,
    /// Nothing is counted in this chat (an audit chat).
    #[serde(default, skip_serializing_if = "is_false")]
    pub off: bool,
    /// The task of the chat's current work (`req:<message id>`): a typed message, an
    /// automation's occurrence or an agent's message starts one; a notice continues it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    /// Model calls counted while a count or a window needed them, for the repeat window.
    #[serde(default)]
    pub calls: u64,
    /// Counted failures per step key since that step last succeeded.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub steps: BTreeMap<String, StepCount>,
    /// Counted repeats per error key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub errors: BTreeMap<String, ErrorCount>,
    /// A trigger reached, waiting for the next model call of its task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<Due>,
    /// Moves up each task used.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tasks: BTreeMap<String, TaskMoves>,
    /// When the chat moved up (seconds), for the hourly cap.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ups: Vec<u64>,
    /// The open shadow window: a trigger that would have moved the chat up, followed to see
    /// whether Auto gets past the step by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<Window>,
    /// A window that ended at its step's success, until the engine records it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<Closed>,
    /// Build jobs and background tasks already counted: each counts once, whichever path
    /// reports its end.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jobs: Vec<String>,
    #[serde(default)]
    pub updated: u64,
    /// Fields a newer release wrote.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// The chat is on Auto-plus.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Marker {
    /// The move's id; "Back to Auto" names it.
    pub move_id: String,
    /// The session mode's revision at the move. The marker counts only while the mode is
    /// still Auto at this revision, so any mode change ends it.
    pub revision: u64,
    pub task: String,
    /// The step whose success ends the move.
    pub step: String,
    pub trigger: Trigger,
    pub since: u64,
    /// Model calls completed on Auto-plus since the move.
    #[serde(default)]
    pub calls: u32,
    /// When the latest model call on Auto-plus completed (0: none yet).
    #[serde(default)]
    pub last_call: u64,
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// Failures of one step.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct StepCount {
    pub n: u32,
    /// When it last failed.
    pub at: u64,
}

/// Repeats of one error.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct ErrorCount {
    pub n: u32,
    /// The step it last came from.
    pub step: String,
    /// The chat's call count at its first failure.
    #[serde(default)]
    pub first_call: u64,
    /// When it last came back.
    #[serde(default)]
    pub at: u64,
    /// The exact line's hash at its first failure.
    #[serde(default)]
    pub exact: String,
    /// A repeat's exact line differed: the lines matched only after normalizing.
    #[serde(default, skip_serializing_if = "is_false")]
    pub near: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub class: String,
    /// The failing script's lines or command's words, for a similar success.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sig: Vec<u32>,
}

/// A trigger reached: the move up it asks for, waiting for the next model call.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Due {
    pub trigger: Trigger,
    pub step: String,
    /// The error key of an error trigger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub near: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub class: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sig: Vec<u32>,
    /// The task the failure belonged to: only a model call of that task acts on it.
    pub task: String,
    pub at: u64,
}

/// Moves up one task used, the steps that moved, and whether a trigger past its moves stopped it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct TaskMoves {
    pub moves: u32,
    pub at: u64,
    /// The step keys that moved up in this task, newest last (at most `MAX_MOVED_STEPS`): a
    /// stop past the task's moves tells a step that already moved from a new one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<String>,
    /// The agent would have stopped and reported in this task: a later trigger of the same
    /// task is no new stop (with moves on, the agent stopped at the first).
    #[serde(default, skip_serializing_if = "is_false")]
    pub stopped: bool,
}

/// What made a trigger.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    /// The same step failed `step_failures` times.
    #[default]
    Step,
    /// The same error happened `error_repeats` times, the first failure included.
    Error,
}

impl Trigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Step => "step",
            Self::Error => "error",
        }
    }
}

/// A shadow window: what Auto does after a trigger that would have moved the chat up.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Window {
    pub task: String,
    pub step: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sig: Vec<u32>,
    pub trigger: Trigger,
    pub since: u64,
    /// Model calls completed since the window opened.
    #[serde(default)]
    pub calls: u32,
    /// The agent tried the step again (it failed again) while the window was open.
    #[serde(default, skip_serializing_if = "is_false")]
    pub tried: bool,
}

/// How a window ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The step that triggered succeeded, or a similar call of its tool.
    #[default]
    StepSucceeded,
    /// `max_calls` model calls passed first, and the agent had tried the step again.
    CallLimit,
    /// `max_calls` model calls passed and the agent never tried the step again: it was on
    /// other work, which a move up would have served.
    CallLimitUntried,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StepSucceeded => "step_succeeded",
            Self::CallLimit => "call_limit",
            Self::CallLimitUntried => "call_limit_untried",
        }
    }
}

/// A window that ended at its step's success, until the engine records it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Closed {
    pub outcome: Outcome,
    pub trigger: Trigger,
    pub step: String,
    #[serde(default)]
    pub calls: u32,
    pub at: u64,
}

/// An error as one failure saw it ([`ErrorLine`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Seen {
    pub key: String,
    pub exact: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub class: String,
}

impl From<ErrorLine> for Seen {
    fn from(line: ErrorLine) -> Self {
        Self {
            key: line.key,
            exact: line.exact,
            class: line.class,
        }
    }
}

/// One change a run stages on the record (`run._auto_plus_write`). The run's own save
/// applies it in the same database transaction, so it commits with the run or not at all.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// A counted failure of `step` in `task`. `count_step` is false when this model turn
    /// counted the step already; `job` is set for a build job's end or a background task.
    Failure {
        task: String,
        step: String,
        #[serde(default = "yes")]
        count_step: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<Seen>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sig: Vec<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        job: Option<String>,
    },
    /// A counted success of `step` (or of a call of its tool with signature `sig`).
    Success {
        step: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sig: Vec<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        job: Option<String>,
    },
    /// A message started the chat's current task.
    Request { key: String },
    /// A model call completed.
    Call,
    /// The trigger moved the chat up in `task`: in this release a shadow window opens.
    Open { task: String },
    /// The trigger no longer applies (too old, or another task's): it is dropped and the
    /// counts that reached it stay, so the next failure of the step triggers again.
    Discard,
    /// The trigger's task used its moves, or the chat its hourly ones: it is dropped and the
    /// counts that reached it reset.
    Stop,
    /// The shadow window ended without its step succeeding (the engine recorded it).
    ShadowClose,
    /// The engine recorded the window that ended at its step's success.
    ClosedReported,
    /// Nothing is counted in this chat from now on (an audit chat).
    Off,
}

fn yes() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Op {
    /// The operations a run staged, skipping any this release does not know.
    pub fn list(staged: &Value) -> Vec<Self> {
        staged
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|op| serde_json::from_value(op.clone()).ok())
            .collect()
    }

    /// The same failure or success, counted once under build job or background task `id`.
    #[must_use]
    pub fn once_as(self, id: &str) -> Self {
        match self {
            Self::Failure {
                task,
                step,
                count_step,
                error,
                sig,
                ..
            } => Self::Failure {
                task,
                step,
                count_step,
                error,
                sig,
                job: Some(id.to_owned()),
            },
            Self::Success { step, sig, .. } => Self::Success {
                step,
                sig,
                job: Some(id.to_owned()),
            },
            other => other,
        }
    }
}

/// Apply staged `ops` at `now` (seconds since the epoch). Never fails: an operation that no
/// longer fits (a job counted already, a window already open) changes nothing.
pub fn apply(record: &mut Record, ops: &[Op], settings: &Settings, now: u64) {
    record.expire(settings, now);
    for op in ops {
        record.apply_one(op, settings, now);
    }
    record.schema_version = SCHEMA_VERSION;
    record.updated = now;
}

/// Whether this call runs on Auto-plus: the marker is set at the session mode's current
/// revision, the mode is still Auto, the requester may use Auto-plus, nobody chose to leave
/// this move, and neither the call limit nor the idle limit has ended it.
pub fn effective_on(
    record: &Record,
    mode: &str,
    revision: u64,
    now: u64,
    settings: &Settings,
    eligible: bool,
) -> bool {
    let Some(marker) = &record.on else {
        return false;
    };
    let last = marker.last_call.max(marker.since);
    eligible
        && !record.off
        && mode == "auto"
        && marker.revision == revision
        && marker.calls < settings.max_calls
        && now.saturating_sub(last) < u64::from(settings.max_idle_minutes) * 60
        && record.leave_requested.as_deref() != Some(marker.move_id.as_str())
}

/// Whether the hourly cap still allows this chat a move up.
pub fn hour_allows(record: &Record, settings: &Settings, now: u64) -> bool {
    let recent = record
        .ups
        .iter()
        .filter(|at| now.saturating_sub(**at) < HOUR)
        .count();
    recent < usize::try_from(settings.moves_per_hour).unwrap_or(usize::MAX)
}

/// What a step knows of the record, read at its start: the steps whose success is worth
/// counting, the tools whose similar success is, and whether model calls must be counted.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Watch {
    #[serde(default)]
    pub steps: Vec<String>,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub calls: bool,
}

impl Record {
    /// The stored record, or a fresh one when none is stored. A record that cannot be read
    /// is replaced by a fresh one; the second value tells the caller to log that.
    pub fn read(stored: Option<Value>) -> (Self, bool) {
        match stored {
            None => (Self::default(), false),
            Some(value) => match serde_json::from_value(value) {
                Ok(record) => (record, false),
                Err(_) => (Self::default(), true),
            },
        }
    }

    /// The record as stored.
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| Value::Object(Map::new()))
    }

    /// What a step must watch: every step with a count, every step an error count came
    /// from, the steps of the trigger and the open move or window (at most 64); the tools of
    /// those with a signature; and whether a count or a window needs the model calls.
    pub fn watch(&self) -> Watch {
        let mut watch = Watch {
            calls: self.on.is_some() || self.shadow.is_some() || !self.errors.is_empty(),
            ..Watch::default()
        };
        let signed = self
            .shadow
            .iter()
            .map(|window| (&window.step, &window.sig))
            .chain(self.due.iter().map(|due| (&due.step, &due.sig)))
            .chain(self.errors.values().map(|count| (&count.step, &count.sig)));
        for (step, sig) in signed {
            let tool = tool_of(step).to_owned();
            if !sig.is_empty() && !watch.tools.contains(&tool) {
                watch.tools.push(tool);
            }
        }
        let steps = self
            .on
            .iter()
            .map(|marker| &marker.step)
            .chain(self.shadow.iter().map(|window| &window.step))
            .chain(self.due.iter().map(|due| &due.step))
            .chain(self.steps.keys())
            .chain(self.errors.values().map(|count| &count.step));
        for step in steps {
            if watch.steps.len() >= MAX_WATCHED {
                break;
            }
            if !watch.steps.contains(step) {
                watch.steps.push(step.clone());
            }
        }
        watch
    }

    fn apply_one(&mut self, op: &Op, settings: &Settings, now: u64) {
        match op {
            Op::Request { key } => self.request = Some(cut(key, MAX_TEXT)),
            Op::Failure {
                task,
                step,
                count_step,
                error,
                sig,
                job,
            } => {
                if !self.counted_job(job.as_deref()) {
                    self.tried(step, sig);
                    self.failure(task, step, *count_step, error.as_ref(), sig, settings, now);
                }
            }
            Op::Success { step, sig, job } => {
                if !self.counted_job(job.as_deref()) {
                    self.success(&cut(step, MAX_TEXT), sig, now);
                }
            }
            Op::Call => {
                self.calls = self.calls.saturating_add(1);
                if let Some(marker) = self.on.as_mut() {
                    marker.calls = marker.calls.saturating_add(1);
                    marker.last_call = now;
                } else if let Some(window) = self.shadow.as_mut() {
                    window.calls = window.calls.saturating_add(1);
                }
            }
            Op::Open { task } => self.open(task, now),
            Op::Discard => self.due = None,
            Op::Stop => {
                if let Some(due) = self.due.take() {
                    self.reset(&due);
                    let task = cut(&due.task, MAX_TEXT);
                    let moves = self.tasks.entry(task.clone()).or_default();
                    moves.stopped = true;
                    moves.at = now;
                    trim(&mut self.tasks, &task, MAX_TASKS, |moves| moves.at);
                }
            }
            Op::ShadowClose => self.shadow = None,
            Op::ClosedReported => self.closed = None,
            Op::Off => self.off = true,
        }
    }

    /// Drop counts older than `max_idle_minutes` and moves up older than an hour.
    fn expire(&mut self, settings: &Settings, now: u64) {
        let age = u64::from(settings.max_idle_minutes) * 60;
        self.steps
            .retain(|_, count| now.saturating_sub(count.at) <= age);
        self.errors
            .retain(|_, count| now.saturating_sub(count.at) <= age);
        self.ups.retain(|at| now.saturating_sub(*at) < HOUR);
    }

    /// Count one failure of `step`, and of its error when it has one, and make a trigger
    /// due when a count reaches its setting, unless one is due already or the chat is on
    /// Auto-plus or in a window. The error trigger wins a tie, because it names the cause.
    #[allow(clippy::too_many_arguments)]
    fn failure(
        &mut self,
        task: &str,
        step: &str,
        count_step: bool,
        error: Option<&Seen>,
        sig: &[u32],
        settings: &Settings,
        now: u64,
    ) {
        let step = cut(step, MAX_TEXT);
        let sig: Vec<u32> = sig.iter().take(keys::SIGNATURE).copied().collect();
        if count_step {
            let count = self.steps.entry(step.clone()).or_default();
            count.n = count.n.saturating_add(1);
            count.at = now;
            trim(&mut self.steps, &step, MAX_KEYS, |count| count.at);
        }
        let class = error.map_or_else(String::new, |seen| cut(&seen.class, MAX_CLASS));
        let mut error_hit = None;
        if let Some(seen) = error {
            let key = cut(&seen.key, MAX_TEXT);
            let calls = self.calls;
            let count = self.errors.entry(key.clone()).or_default();
            // A repeat counts only within `repeat_calls` model calls of the first failure.
            let since = calls.saturating_sub(count.first_call);
            // A repeat from another step counts only within `cross_step_calls`.
            let fresh = since > u64::from(settings.repeat_calls)
                || (count.n > 0
                    && count.step != step
                    && since > u64::from(settings.cross_step_calls));
            if count.n == 0 || fresh {
                *count = ErrorCount {
                    first_call: calls,
                    exact: seen.exact.clone(),
                    ..ErrorCount::default()
                };
            } else if count.exact != seen.exact {
                count.near = true;
            }
            count.n = count.n.saturating_add(1);
            count.step = step.clone();
            count.at = now;
            count.class = class.clone();
            count.sig = sig.clone();
            if count.n >= settings.error_repeats {
                error_hit = Some((key.clone(), count.near));
            }
            trim(&mut self.errors, &key, MAX_KEYS, |count| count.at);
        }
        let step_hit = self
            .steps
            .get(&step)
            .is_some_and(|count| count.n >= settings.step_failures);
        if self.due.is_some() || self.on.is_some() || self.shadow.is_some() {
            return;
        }
        let (trigger, error, near) = match error_hit {
            Some((key, near)) => (Trigger::Error, Some(key), near),
            None if step_hit => (Trigger::Step, None, false),
            None => return,
        };
        self.due = Some(Due {
            trigger,
            step,
            error,
            near,
            class,
            sig,
            task: cut(task, MAX_TEXT),
            at: now,
        });
    }

    /// A success of `step`, or of a call of its tool with signature `sig`: it clears the
    /// counts it gets past and the trigger on it, and ends a window on it.
    /// A failure of the open window's step, or of a similar call of its tool: the agent tried
    /// the step again.
    fn tried(&mut self, step: &str, sig: &[u32]) {
        let step = cut(step, MAX_TEXT);
        if let Some(window) = self.shadow.as_mut().filter(|window| {
            window.step == step
                || (tool_of(&window.step) == tool_of(&step) && similar(&window.sig, sig))
        }) {
            window.tried = true;
        }
    }

    fn success(&mut self, step: &str, sig: &[u32], now: u64) {
        let tool = tool_of(step);
        let passes = |failed: &str, failed_sig: &[u32]| {
            failed == step || (tool_of(failed) == tool && similar(failed_sig, sig))
        };
        self.steps.remove(step);
        self.errors
            .retain(|_, count| !passes(count.step.as_str(), count.sig.as_slice()));
        if self
            .due
            .as_ref()
            .is_some_and(|due| passes(due.step.as_str(), due.sig.as_slice()))
        {
            self.due = None;
        }
        // Auto got past the step without help: the window ends.
        if let Some(window) = self
            .shadow
            .take_if(|window| passes(window.step.as_str(), window.sig.as_slice()))
        {
            self.closed = Some(Closed {
                outcome: Outcome::StepSucceeded,
                trigger: window.trigger,
                step: window.step,
                calls: window.calls,
                at: now,
            });
        }
    }

    /// The trigger moves the chat up in `task`: its counts reset, the task's moves and the
    /// chat's hourly ones count it, and (in this release) a shadow window follows Auto.
    fn open(&mut self, task: &str, now: u64) {
        let Some(due) = self.due.take() else {
            return;
        };
        self.reset(&due);
        if self.on.is_some() || self.shadow.is_some() {
            return;
        }
        let task = cut(task, MAX_TEXT);
        let moves = self.tasks.entry(task.clone()).or_default();
        moves.moves = moves.moves.saturating_add(1);
        moves.at = now;
        moves.stopped = false;
        if !moves.steps.contains(&due.step) {
            moves.steps.push(due.step.clone());
            if moves.steps.len() > MAX_MOVED_STEPS {
                moves.steps.remove(0);
            }
        }
        trim(&mut self.tasks, &task, MAX_TASKS, |moves| moves.at);
        self.ups.push(now);
        self.shadow = Some(Window {
            task,
            step: due.step,
            sig: due.sig,
            trigger: due.trigger,
            since: now,
            calls: 0,
            tried: false,
        });
    }

    /// Reset the counts that reached `due`.
    fn reset(&mut self, due: &Due) {
        self.steps.remove(&due.step);
        if let Some(error) = &due.error {
            self.errors.remove(error);
        }
    }

    /// Whether build job or background task `job` was counted already; otherwise it is
    /// remembered as counted.
    fn counted_job(&mut self, job: Option<&str>) -> bool {
        let Some(job) = job else {
            return false;
        };
        let job = cut(job, MAX_TEXT);
        if self.jobs.contains(&job) {
            return true;
        }
        self.jobs.push(job);
        if self.jobs.len() > MAX_JOBS {
            let extra = self.jobs.len() - MAX_JOBS;
            self.jobs.drain(..extra);
        }
        false
    }
}

/// Drop the least recent entries past `max`, never `keep`.
fn trim<T>(map: &mut BTreeMap<String, T>, keep: &str, max: usize, at: impl Fn(&T) -> u64) {
    while map.len() > max {
        let oldest = map
            .iter()
            .filter(|(key, _)| key.as_str() != keep)
            .min_by_key(|(_, value)| at(*value))
            .map(|(key, _)| key.clone());
        match oldest {
            Some(key) => {
                map.remove(&key);
            }
            None => break,
        }
    }
}
