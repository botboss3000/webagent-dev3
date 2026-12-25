//! "Ask the agent" over MCP: `POST /a/{agent}/mcp` (docs/outside-agents/protocols.md,
//! sections 1 to 4). Every request stands alone: it is checked anew, and nothing is remembered
//! between two of them but the asks.
mod ask;
mod person;
mod wire;

use crate::caller::{caller, Caller, Refusal};
use crate::ChatPort;
use axum::extract::{Path, Request};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use serde_json::{json, Value};
use webagent_app_state::{App, State};
use webagent_outside_agents::Way;
use wire::{Call, Fault, Form};

/// Bytes of one request: the longest message, with every character escaped, and room to spare.
const BODY_LIMIT: usize = 512 * 1024;
/// A refusal of the request as a whole. MCP leaves the codes from -32000 to servers.
const REFUSED: i64 = -32000;

const INSTRUCTIONS: &str = "Ask another agent for help. ask_agent sends it a message and returns \
its answer and a chat_id. Pass the chat_id to continue the same conversation; never use one \
person's chat_id for another person. If the answer says it is still working, call check_request \
with the request_id until it is finished. If it says a person must act, give the person the link \
word for word, then call check_request. You cannot approve anything yourself.";

pub(crate) fn router<P: ChatPort + 'static>(
    chats: &'static P,
    origin: fn() -> Option<String>,
) -> Router<App> {
    let serve = move |State(app): State<App>, Path(agent): Path<String>, request: Request| async move {
        answer(&app, chats, origin(), &agent, request).await
    };
    Router::new().route("/a/{agent}/mcp", post(serve))
}

async fn answer<P: ChatPort + 'static>(
    app: &App,
    chats: &'static P,
    origin: Option<String>,
    agent: &str,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let from = match caller(app, origin.as_deref(), &parts, agent, Way::McpAgent).await {
        Ok(from) => from,
        Err(refusal) => return refused(&refusal, None),
    };
    // Read only now: nobody without a token sends more than headers.
    let Ok(body) = axum::body::to_bytes(body, BODY_LIMIT).await else {
        let text = format!("The body was cut off or is over {BODY_LIMIT} bytes");
        return Fault::new(None, wire::INVALID_REQUEST, text).into_response();
    };
    match wire::read(&parts.headers, &body) {
        Ok(Some(call)) => serve(&from, chats, &call)
            .await
            .unwrap_or_else(|refusal| refused(&refusal, Some(&call.id))),
        Ok(None) => StatusCode::ACCEPTED.into_response(),
        Err(fault) => fault.into_response(),
    }
}

fn refused(refusal: &Refusal, id: Option<&Value>) -> Response {
    let code = match refusal {
        Refusal::Failed(_) => wire::INTERNAL,
        _ => REFUSED,
    };
    refusal.answer(wire::error(id, code, &refusal.text(), None))
}

async fn serve<P: ChatPort + 'static>(
    from: &Caller,
    chats: &'static P,
    call: &Call,
) -> Result<Response, Refusal> {
    Ok(match (call.form, call.method.as_str()) {
        (Form::Current, "server/discover") => call.lasting(json!({
            "supportedVersions":[wire::CURRENT],"capabilities":{"tools":{}},
            "instructions":INSTRUCTIONS
        })),
        (Form::Older, "initialize") => {
            let asked = call.params["protocolVersion"].as_str().unwrap_or_default();
            let version = wire::OLDER
                .into_iter()
                .find(|known| *known == asked)
                .unwrap_or(wire::OLDER[0]);
            call.result(json!({
                "protocolVersion":version,"capabilities":{"tools":{}},
                "serverInfo":wire::server_info(),"instructions":INSTRUCTIONS
            }))
        }
        (Form::Older, "ping") => call.result(json!({})),
        (_, "tools/list") => call.lasting(json!({"tools":ask::tools(from).await?})),
        (_, "tools/call") => {
            let name = call.params["name"].as_str().unwrap_or_default();
            match ask::call(from, chats, call.form, name, &call.params["arguments"]).await? {
                Some(said) => call.result(json!({
                    "content":[{"type":"text","text":said.text}],"isError":said.error
                })),
                None => call.invalid("Unknown tool"),
            }
        }
        _ => call.unknown_method(),
    })
}
