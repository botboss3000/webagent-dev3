//! Direct tool calls of outside agents (docs/outside-agents/direct-tools.md): each call is a run
//! of its own that carries one tool call and never has a model step. This starts such a run, finds
//! a repeated call again, counts the calls, and waits for the result. It has no route yet.
//!
//! The tools, their approvals, the critical-tool guard and every live check are the loop's own;
//! nothing here decides a right. Which call came when is in `outside_calls` of the person's own
//! database; arguments and results are only in the run and the chat.
mod admit;
mod burst;
mod repeat;
mod wait;

pub use admit::{start_call, Call, NotStarted, Reason, Started};
pub use wait::{cancel, wait_call, Answer, Part, State};

use serde_json::Value;
use std::future::Future;
use webagent_app_state::App;
use webagent_host_core::ApiError;
use webagent_outside_agents::Connection;

/// What direct calls need from the app's own runtime, which is no crate of its own.
pub trait ToolPort: Sync {
    /// The tools `from` may call in chat `chat` now, by name: `name`, `description` and
    /// `parameters` as the agent's own model gets them, `effect` (`read` or `write`), `critical`,
    /// `asks_person` and `has_guide`.
    fn offered(
        &self,
        app: &App,
        from: &Connection,
        chat: &str,
    ) -> impl Future<Output = Result<Vec<Value>, ApiError>> + Send;
    /// Stop this one run; one that has ended is no error. `request` makes a repeat harmless.
    fn stop_run(
        &self,
        app: &App,
        chat: &str,
        run: &str,
        request: &str,
    ) -> impl Future<Output = Result<(), ApiError>> + Send;
}

/// The time now, in seconds.
fn seconds() -> i64 {
    i64::try_from(webagent_host_core::now()).unwrap_or(i64::MAX)
}
