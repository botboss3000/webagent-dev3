//! Auto-plus bookkeeping (docs/auto-plus.md): the chat's record `auto_plus:{sid}`, the
//! changes runs stage on it, the keys that decide "the same step" and "the same error", which
//! results count, what a step does with the record, and the settings in
//! `config/chat/auto-plus.json`.
//!
//! Pure: serde, sha2 and hex only. The engine, the chat host and store-host read and change
//! the record only through this crate, so every reader and writer agrees on its shape.
//! Auto-plus never changes permissions: nothing here reads or writes the session mode.

mod classify;
mod keys;
mod record;
mod settings;
mod step;
#[cfg(test)]
mod tests;

pub use classify::{classify, classify_job, Counted, UNPARSEABLE};
pub use keys::{
    command_error_line, error_of, failure_summary, job_error_of, job_step_key, normalize, piped,
    signature, similar, step_key, tool_of, ErrorLine, SIGNATURE, SUCCESS_SIGNATURE,
};
pub use record::{
    apply, effective_on, hour_allows, key, Closed, Due, ErrorCount, Marker, Op, Outcome, Record,
    Seen, StepCount, TaskMoves, Trigger, Watch, Window, PREFIX,
};
pub use settings::{Settings, FILE, SCHEMA_VERSION};
pub use step::{at_step, observe, observe_job, Event, Turn};
