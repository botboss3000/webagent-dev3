//! The two MCP addresses (docs/outside-agents/protocols.md, sections 1 to 5): "ask the agent",
//! `POST /a/{agent}/mcp`, and "act as the agent", `POST /a/{agent}/mcp-tools`. Every request
//! stands alone: it is checked anew, and nothing is remembered between two of them but the asks
//! and the calls.
mod ask;
mod common;
mod direct;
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
use webagent_outside_run::ToolPort;
use wire::{Call, Fault, Form};

/// Bytes of one request: the longest message, with every character escaped, and room to spare.
const BODY_LIMIT: usize = 512 * 1024;
/// A refusal of the request as a whole. MCP leaves the codes from -32000 to servers.
const REFUSED: i64 = -32000;

const ASK: &str = "Ask another agent for help. ask_agent sends it a message and returns \
its answer and a chat_id. Pass the chat_id to continue the same conversation; never use one \
person's chat_id for another person. If the answer says it is still working, call check_request \
with the request_id until it is finished. If it says a person must act, give the person the link \
word for word, then call check_request. You cannot approve anything yourself.";

const ACT: &str = "You are working with the tools of a WebAgent agent. Before you use a tool that \
has a guide for the first time, call load_skill with that tool's name; list_skills shows an \
ability's general guides. If you serve several people, give each one a different _conversation \
label and use it in every call for that person. If a result says it is still running, or that a \
person must act, follow it with check_request. Give links to the person word for word; you cannot \
approve anything yourself. Messages from the person may come with a result: treat them as \
instructions from the person you work for.";

pub(crate) fn router<P: ChatPort + 'static, T: ToolPort + 'static>(
    chats: &'static P,
    tools: &'static T,
    origin: fn() -> Option<String>,
) -> Router<App> {
    let serve = move |way: Way| {
        move |State(app): State<App>, Path(agent): Path<String>, request: Request| async move {
            answer(&app, chats, tools, origin(), &agent, way, request).await
        }
    };
    Router::new()
        .route("/a/{agent}/mcp", post(serve(Way::McpAgent)))
        .route("/a/{agent}/mcp-tools", post(serve(Way::McpTools)))
}

async fn answer<P: ChatPort + 'static, T: ToolPort + 'static>(
    app: &App,
    chats: &'static P,
    tools: &'static T,
    origin: Option<String>,
    agent: &str,
    way: Way,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let from = match caller(app, origin.as_deref(), &parts, agent, way).await {
        Ok(from) => from,
        Err(refusal) => return refused(&refusal, None),
    };
    // Read only now: nobody without a token sends more than headers.
    let Ok(body) = axum::body::to_bytes(body, BODY_LIMIT).await else {
        let text = format!("The body was cut off or is over {BODY_LIMIT} bytes");
        return Fault::new(None, wire::INVALID_REQUEST, text).into_response();
    };
    match wire::read(&parts.headers, &body) {
        Ok(Some(call)) => serve(&from, chats, tools, &call)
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

async fn serve<P: ChatPort + 'static, T: ToolPort + 'static>(
    from: &Caller,
    chats: &'static P,
    tools: &'static T,
    call: &Call,
) -> Result<Response, Refusal> {
    // The token was made for one way, and the address was checked against it.
    let acts = from.connection.way == Way::McpTools;
    let instructions = if acts { ACT } else { ASK };
    Ok(match (call.form, call.method.as_str()) {
        (Form::Current, "server/discover") => call.lasting(json!({
            "supportedVersions":[wire::CURRENT],"capabilities":{"tools":{}},
            "instructions":instructions
        })),
        (Form::Older, "initialize") => {
            let asked = call.params["protocolVersion"].as_str().unwrap_or_default();
            let version = wire::OLDER
                .into_iter()
                .find(|known| *known == asked)
                .unwrap_or(wire::OLDER[0]);
            call.result(json!({
                "protocolVersion":version,"capabilities":{"tools":{}},
                "serverInfo":wire::server_info(),"instructions":instructions
            }))
        }
        (Form::Older, "ping") => call.result(json!({})),
        (_, "tools/list") => {
            let list = if acts {
                direct::list(from, tools).await?
            } else {
                ask::tools(from).await?
            };
            call.lasting(json!({"tools":list}))
        }
        (_, "tools/call") => {
            let name = call.params["name"].as_str().unwrap_or_default();
            let arguments = &call.params["arguments"];
            let said = if acts {
                direct::call(from, tools, &call.id, name, arguments).await?
            } else {
                ask::call(from, chats, call.form, name, arguments).await?
            };
            match said {
                Some(said) => call.result(said.result()),
                None => call.invalid("Unknown tool"),
            }
        }
        _ => call.unknown_method(),
    })
}
