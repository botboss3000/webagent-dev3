//! Outside agents use this app's agent (docs/outside-agents/protocols.md). So far this is the
//! shared core of an ask (one message an outside agent sends to the agent, followed until its
//! answer), the check every request passes first, the two MCP addresses (one asks the agent, the
//! other runs its tools directly) and the A2A address, which asks, with its call-backs.
mod a2a;
mod a2a_card;
mod a2a_stream;
mod a2a_task;
mod a2a_wire;
mod asks;
mod callbacks;
mod callbacks_sender;
mod callbacks_store;
mod caller;
mod mcp;
mod person;
mod store;

pub use a2a::a2a_router;
pub use asks::{ask, cancel, read, Ask, Asked, Message};
pub use callbacks::{Network, Post};
pub use store::{schema, State};

use axum::Router;
use serde_json::Value;
use std::future::Future;
use std::time::Duration;
use webagent_app_state::App;
use webagent_host_core::ApiError;
use webagent_outside_agents::Connection;
use webagent_outside_run::ToolPort;

/// The addresses of outside agents, outside every sign-in of the app: each request brings its own
/// token. `origin` gives this installation's public address; without one all of them are off.
pub fn router<P: ChatPort + 'static, T: ToolPort + 'static>(
    chats: &'static P,
    tools: &'static T,
    origin: fn() -> Option<String>,
) -> Router<App> {
    mcp::router(chats, tools, origin)
}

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
    /// Store `file` in `chat` through the ordinary upload, for the next message there; its id.
    fn store_file(
        &self,
        app: &App,
        chat: &str,
        file: &OutsideFile,
    ) -> impl Future<Output = Result<String, ApiError>> + Send;
    /// Answer an open form of `chat` with what the person filled in inside `from`'s outside
    /// agent, through the checks of an answer given in the chat. It is stored as given through
    /// that agent, never as the person's own request. No error when it was answered meanwhile.
    fn answer_form(
        &self,
        app: &App,
        from: &Connection,
        chat: &str,
        form: OutsideForm<'_>,
    ) -> impl Future<Output = Result<(), ApiError>> + Send;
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
    /// Ids of the files stored for it.
    pub files: &'a [String],
}

/// A form or choice of the chat, as it was shown, and its answer in the chat's own form.
pub struct OutsideForm<'a> {
    pub id: &'a str,
    pub revision: u64,
    pub answer: &'a Value,
}

/// A file that came with a message.
pub struct OutsideFile {
    pub name: String,
    pub media_type: String,
    /// The bytes as Base64, the form the upload takes.
    pub data: String,
}

/// What the admission did with a message.
#[derive(Debug)]
pub enum Admitted {
    /// It starts this run, at once or after its review.
    Run(String),
    /// The chat has live work or messages that wait; nothing was stored.
    Busy,
    /// The person stopped this outside agent, and this request lets it go on; nothing was stored.
    Held(String),
}

/// Make the tables once, then send call-backs until the app stops. Until the tables are there
/// every ask fails, and nothing else does.
pub async fn service<P: ChatPort + 'static, N: Post + 'static>(
    app: App,
    chats: &'static P,
    net: &'static N,
    origin: fn() -> Option<String>,
) {
    while let Err(error) = schema(&app.store.app_pool).await {
        tracing::warn!(%error, "Tables for outside asks not made");
        tokio::select! {
            () = app.stop.cancelled() => return,
            () = tokio::time::sleep(RETRY) => {}
        }
    }
    callbacks_sender::run(app, chats, net, origin).await;
}
