//! Direct tool calls of outside agents (docs/outside-agents/direct-tools.md): each call is a run
//! of its own that carries one tool call and never has a model step. This starts such a run, finds
//! a repeated call again, counts the calls, and waits for the result. Its address is in `webagent-outside-protocols`.
//!
//! The tools, their approvals, the critical-tool guard and every live check are the loop's own;
//! nothing here decides a right. Which call came when is in `outside_calls` of the person's own
//! database; arguments and results are only in the run and the chat.
mod admit;
mod burst;
mod repeat;
mod wait;

pub use admit::{start_call, Call, NotStarted, Reason, Started};
pub use wait::{
    cancel, follow_call, glance, is_call, stop_call, take_back, wait_call, waits_for, Answer,
    Glance, Part, State,
};

use serde_json::Value;
use std::future::Future;
use webagent_app_state::App;
use webagent_host_core::ApiError;
use webagent_outside_agents::Connection;

/// What direct calls need from the app's own runtime, which is no crate of its own.
pub trait ToolPort: Sync {
    /// The chat that holds `from`'s calls of conversation `label`; the empty label has one too.
    /// None before the first call, and once the person deleted, archived or hid it.
    fn chat(
        &self,
        app: &App,
        from: &Connection,
        label: &str,
    ) -> impl Future<Output = Result<Option<String>, ApiError>> + Send;
    /// The same chat, made when there is none. A refusal the outside agent may read is an
    /// [`ApiError`] below 500, or 507 when the account's storage is full.
    fn open_chat(
        &self,
        app: &App,
        from: &Connection,
        label: &str,
    ) -> impl Future<Output = Result<String, ApiError>> + Send;
    /// The tools `from` may call in chat `chat` now, or in a new one, by name: `name`,
    /// `description` and `parameters` as the agent's own model gets them, `effect` (`read` or
    /// `write`), `critical`, `asks_person` and `has_guide`.
    fn offered(
        &self,
        app: &App,
        from: &Connection,
        chat: Option<&str>,
    ) -> impl Future<Output = Result<Vec<Value>, ApiError>> + Send;
    /// Where the person's other chat `target` stands, for a caller that waits for news of it;
    /// None when `read_session` of chat `chat` may not read it now. Equal answers mean that
    /// nothing happened in between.
    fn position(
        &self,
        app: &App,
        from: &Connection,
        chat: &str,
        target: &str,
    ) -> impl Future<Output = Option<String>> + Send;
    /// The message review of `from`'s agent, for what `args` have a tool save or send. An
    /// [`ApiError`] below 500 says why it is not taken. Nothing is asked for a person who is not
    /// reviewed. Called without the app's gate, which the review takes.
    fn review(
        &self,
        app: &App,
        from: &Connection,
        args: &Value,
    ) -> impl Future<Output = Result<(), ApiError>> + Send;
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
