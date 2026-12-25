//! What the direct tool calls of outside agents need from the app's own runtime
//! (docs/outside-agents/direct-tools.md): the tools one may call, and the Stop of one run.
use super::chat::command;
use super::{json, ApiError, App, Json, Path, State, Value};
use crate::engine_runtime::EngineAppExt;
use webagent_outside_agents::Connection;
use webagent_outside_run::ToolPort;

/// The app's own tools, for `webagent_outside_run`.
pub(crate) struct Tools;

impl ToolPort for Tools {
    async fn offered(
        &self,
        app: &App,
        from: &Connection,
        chat: &str,
    ) -> Result<Vec<Value>, ApiError> {
        let mut tools = app
            .engine()
            .outside_tools(chat, &from.user_id, &from.agent_id)
            .await?;
        for tool in &mut tools {
            let name = tool["name"].as_str().unwrap_or_default();
            tool["has_guide"] = json!(app.abilities.has_tool_skill(name));
        }
        Ok(tools)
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
