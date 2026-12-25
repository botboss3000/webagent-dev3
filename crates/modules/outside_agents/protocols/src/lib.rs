//! Outside agents use this app's agent (docs/outside-agents/protocols.md). So far this is the
//! shared core of an ask: one message an outside agent sends to the agent, followed until its
//! answer. It has no route yet.
mod asks;
mod store;

pub use asks::{ask, cancel, read, Ask, Asked, Message};
pub use store::{schema, State};

use std::future::Future;
use std::time::Duration;
use webagent_app_state::App;
use webagent_host_core::ApiError;
use webagent_outside_agents::Connection;

/// How long to wait before the tables are tried again.
const RETRY: Duration = Duration::from_secs(60);

/// What asks need from the chat code, which is no crate of its own. A refusal the outside agent
/// may read is an [`ApiError`] below 500, or 507 when the account's storage is full.
pub trait ChatPort: Sync {
    /// A new chat of `from`'s person with its agent, labelled with the outside agent.
    fn open_chat(
        &self,
        app: &App,
        from: &Connection,
    ) -> impl Future<Output = Result<String, ApiError>> + Send;
    /// Delete a chat just opened whose first message was not admitted, unless it is in use.
    fn close_unused_chat(
        &self,
        app: &App,
        chat: &str,
    ) -> impl Future<Output = Result<(), ApiError>> + Send;
    /// Put the message through the ordinary admission of `chat`.
    fn send(
        &self,
        app: &App,
        from: &Connection,
        chat: &str,
        message: OutsideMessage<'_>,
    ) -> impl Future<Output = Result<Admitted, ApiError>> + Send;
    /// The run of ask `ask_id`, when `chat` admitted it.
    fn admitted(
        &self,
        app: &App,
        chat: &str,
        ask_id: &str,
    ) -> impl Future<Output = Result<Option<String>, ApiError>> + Send;
    /// Stop this one run; one that has ended is no error. `request` makes a repeat harmless.
    fn stop_run(
        &self,
        app: &App,
        chat: &str,
        run: &str,
        request: &str,
    ) -> impl Future<Output = Result<(), ApiError>> + Send;
}

/// A message on its way to the admission.
pub struct OutsideMessage<'a> {
    pub ask_id: &'a str,
    pub text: &'a str,
}

/// What the admission did with a message.
#[derive(Debug)]
pub enum Admitted {
    /// It starts this run, at once or after its review.
    Run(String),
    /// The chat has live work or messages that wait; nothing was stored.
    Busy,
    /// The person switched the agent off in this chat; nothing was stored.
    AgentOff,
    /// The person stopped this outside agent, and this request lets it go on; nothing was stored.
    Held(String),
}

/// Make the tables once. Until they are there every ask fails, and nothing else does.
pub async fn service(app: App) {
    while let Err(error) = schema(&app.store.app_pool).await {
        tracing::warn!(%error, "Tables for outside asks not made");
        tokio::select! {
            () = app.stop.cancelled() => return,
            () = tokio::time::sleep(RETRY) => {}
        }
    }
}
