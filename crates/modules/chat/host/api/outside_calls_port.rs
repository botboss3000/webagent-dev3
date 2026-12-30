//! What the direct tool calls of outside agents need from the app's own runtime
//! (docs/outside-agents/direct-tools.md): the chats that hold them, the tools one may call, and the
//! Stop of one run.
use super::chat::command;
use super::chat_sessions::default_mode;
use super::outside_port::open_labelled;
use super::{digest, json, key, ApiError, App, Json, Path, State, Value};
use crate::engine_runtime::EngineAppExt;
use crate::tools::native::orchestration;
use crate::tools::native_host::Host;
use webagent_engine::runtime::outside::ListFor;
use webagent_outside_agents::Connection;
use webagent_outside_run::ToolPort;

/// The app's own tools, for `webagent_outside_run`.
pub(crate) struct Tools;

/// The record that names the chat of conversation `label`. It belongs to the line, so a renewed
/// connection finds the same chat, and it holds no word of the label.
fn named(from: &Connection, label: &str) -> String {
    format!("outside_chat:{}", digest(&json!([from.line_id, label])))
}

impl ToolPort for Tools {
    async fn chat(
        &self,
        app: &App,
        from: &Connection,
        label: &str,
    ) -> Result<Option<String>, ApiError> {
        let store = &app.store;
        let named = store.get(&named(from, label)).await?.unwrap_or_default();
        let Some(chat) = named["session_id"].as_str() else {
            return Ok(None);
        };
        let session = store.get(&key("session", chat)).await?.unwrap_or_default();
        let holds = &session["outside_agent"];
        let own = session["status"] == "active"
            && !webagent_storage::revisions::unlisted(&session)
            && session["agent_id"] == from.agent_id.as_str()
            && holds["way"] == from.way.as_str()
            && holds["line_id"] == from.line_id.as_str();
        Ok(own.then(|| chat.to_owned()))
    }

    async fn open_chat(
        &self,
        app: &App,
        from: &Connection,
        label: &str,
    ) -> Result<String, ApiError> {
        let _guard = app.gate.lock().await;
        // Another call of the same conversation may have made it in between.
        match self.chat(app, from, label).await? {
            Some(chat) => Ok(chat),
            None => open_labelled(app, from, Some(named(from, label))).await,
        }
    }

    async fn offered(
        &self,
        app: &App,
        from: &Connection,
        chat: Option<&str>,
    ) -> Result<Vec<Value>, ApiError> {
        let mode;
        let list = match chat {
            Some(chat) => ListFor::Chat(chat),
            None => {
                mode = default_mode(app, &from.agent_id).await?;
                ListFor::New {
                    mode: mode["id"].as_str().unwrap_or_default(),
                }
            }
        };
        let mut tools = app
            .engine()
            .outside_tools(list, &from.user_id, &from.agent_id)
            .await?;
        for tool in &mut tools {
            let name = tool["name"].as_str().unwrap_or_default();
            tool["has_guide"] = json!(app.abilities.has_tool_skill(name));
        }
        Ok(tools)
    }

    async fn position(
        &self,
        app: &App,
        _from: &Connection,
        chat: &str,
        target: &str,
    ) -> Option<String> {
        let host = Host(app);
        // Whatever stands in the way, the call itself says it.
        orchestration::in_scope(&host, chat, target).await.ok()?;
        orchestration::position(&host, target).await.ok()
    }

    async fn review(&self, app: &App, from: &Connection, args: &Value) -> Result<(), ApiError> {
        let words = crate::manager::written::words(args);
        crate::manager::admit_agent_text(app, &from.agent_id, &from.user_id, &words).await
    }

    async fn stop_run(
        &self,
        app: &App,
        chat: &str,
        run: &str,
        request: &str,
    ) -> Result<(), ApiError> {
        let app = crate::shared_chat::scope(app.clone(), chat).await?;
        let stopped = command(
            State(app),
            Path((run.to_owned(), "cancel".to_owned())),
            Json(json!({"client_request_id":request})),
        )
        .await;
        match stopped {
            // It ended by itself in between.
            Err(error) if error.1 == "Run already finished" => Ok(()),
            stopped => stopped.map(|_| ()),
        }
    }
}
