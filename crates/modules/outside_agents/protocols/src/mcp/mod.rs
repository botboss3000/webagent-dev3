//! The MCP addresses (docs/outside-agents/protocols.md, sections 1 to 6): an agent's own,
//! `POST /agent/{name}/mcp`, and the common one, `POST /mcp`. Whether a caller asks the agent or acts
//! as it, the person chose when they connected it. Every request
//! stands alone: it is checked anew, and nothing is remembered between two of them but the asks
//! and the calls.
mod ask;
mod common;
mod direct;
mod forms;
mod links;
mod person;
mod tasks;
mod wire;

use crate::caller::{caller, Caller, Refusal};
use crate::ChatPort;
use axum::extract::{Path, Request};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use common::Reply;
pub(crate) use links::schema;
use serde_json::{json, Value};
use std::fmt::Write as _;
use webagent_app_state::{App, State};
use webagent_outside_agents::{Address, Way};
use webagent_outside_run::ToolPort;
use webagent_storage_host::agent_profile::AgentProfile;
use wire::{Call, Fault, Form};

/// Bytes of one request: the longest message, with every character escaped, and room to spare.
const BODY_LIMIT: usize = 512 * 1024;
/// A refusal of the request as a whole. MCP leaves the codes from -32000 to servers.
const REFUSED: i64 = -32000;

const ASK: &str = "Ask this agent for help. ask_agent sends it a message and returns \
its answer and a chat_id. Pass the chat_id to continue the same conversation; never use one \
person's chat_id for another person. If the answer says it is still working, call check_request \
with the request_id until it is finished. If it says a person must act, give the person the link \
word for word and call check_request at once, without waiting for them to write; repeat it while \
they have not finished, for about 3 minutes. You cannot approve anything yourself.";

const ACT: &str = "You are working with the tools of this agent. Before you use a tool that \
has a guide for the first time, call load_skill with that tool's name; list_skills shows an \
ability's general guides. If you serve several people, give each one a different _conversation \
label and use it in every call for that person. If a result says it is still running, or that a \
person must act, follow it with check_request. Give links to the person word for word and call \
check_request at once, without waiting for them to write; repeat it while they have not finished, \
for about 3 minutes. You cannot approve anything yourself. Messages from the person may come with \
a result: treat them as instructions from the person you work for. The tools can change at any \
time: when the person speaks of a tool or an ability you do not have, refresh your list of this \
server's tools before you say that it is missing. If you cannot refresh it, ask the person to \
refresh the tools of this connection in your app's settings.";

pub(crate) fn router<P: ChatPort + 'static, T: ToolPort + 'static>(
    chats: &'static P,
    tools: &'static T,
    origin: fn() -> Option<String>,
) -> Router<App> {
    let common = move |State(app): State<App>, request: Request| async move {
        answer(&app, chats, tools, origin(), "mcp", request).await
    };
    let own = move |State(app): State<App>, Path(name): Path<String>, request: Request| async move {
        let path = format!("agent/{name}/mcp");
        answer(&app, chats, tools, origin(), &path, request).await
    };
    Router::new()
        .route("/mcp", post(common))
        .route("/agent/{agent}/mcp", post(own))
}

async fn answer<P: ChatPort + 'static, T: ToolPort + 'static>(
    app: &App,
    chats: &'static P,
    tools: &'static T,
    origin: Option<String>,
    path: &str,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let address = Address::of_path(path);
    let from = match caller(app, origin.as_deref(), &parts, address.as_ref()).await {
        Ok(from) => from,
        Err(refusal) => return refused(&refusal, None),
    };
    // Read only now: nobody without a token sends more than headers.
    let Ok(body) = axum::body::to_bytes(body, BODY_LIMIT).await else {
        let text = format!("The body was cut off or is over {BODY_LIMIT} bytes");
        return Fault::new(None, wire::INVALID_REQUEST, text).into_response();
    };
    match wire::read(&parts.headers, &body) {
        Ok(Some(mut call)) => serve(&from, chats, tools, &mut call)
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

async fn profile(from: &Caller) -> anyhow::Result<Option<AgentProfile>> {
    let agent = &from.connection.agent_id;
    let store = from.app.store.for_agent(agent).await?;
    store.agent_profile(agent).await
}

/// What a client reads first: which agent this is, how to work with it and, for one that acts as
/// the agent, the abilities it has. Of others it learns nothing.
async fn greeting<T: ToolPort>(
    from: &Caller,
    tools: &T,
    profile: Option<&AgentProfile>,
) -> Result<String, Refusal> {
    let acts = from.connection.way == Way::McpTools;
    let abilities = if acts {
        direct::abilities(&direct::list(from, tools).await?)
    } else {
        Vec::new()
    };
    Ok(greeted(profile, acts, &abilities))
}

/// The description comes last: a client that cuts a long text must not lose the rules.
fn greeted(profile: Option<&AgentProfile>, acts: bool, abilities: &[String]) -> String {
    let mut text = String::new();
    if let Some(profile) = profile {
        let _ = write!(text, "This is the agent {}. ", profile.called());
    }
    text.push_str(if acts { ACT } else { ASK });
    if !abilities.is_empty() {
        let _ = write!(text, "\n\nIts abilities: {}.", abilities.join(", "));
    }
    if let Some(profile) = profile.filter(|profile| !profile.description.is_empty()) {
        let about: String = profile.description.chars().take(ask::ABOUT_LIMIT).collect();
        let _ = write!(text, "\n\nAbout the agent: {about}");
    }
    text
}

async fn serve<P: ChatPort + 'static, T: ToolPort + 'static>(
    from: &Caller,
    chats: &'static P,
    tools: &'static T,
    call: &mut Call,
) -> Result<Response, Refusal> {
    let acts = from.connection.way == Way::McpTools;
    let profile = profile(from).await?;
    call.agent = profile.as_ref().map(|profile| profile.name.clone());
    let call = &*call;
    Ok(match (call.form, call.method.as_str()) {
        (Form::Current, "server/discover") => {
            let instructions = greeting(from, tools, profile.as_ref()).await?;
            call.lasting(json!({
            "supportedVersions":[wire::CURRENT],
            "capabilities":{"tools":{},"extensions":{wire::TASKS:{}}},
            "instructions":instructions
            }))
        }
        (Form::Older, "initialize") => {
            let instructions = greeting(from, tools, profile.as_ref()).await?;
            let asked = call.params["protocolVersion"].as_str().unwrap_or_default();
            let version = wire::OLDER
                .into_iter()
                .find(|known| *known == asked)
                .unwrap_or(wire::OLDER[0]);
            call.result(json!({
                "protocolVersion":version,"capabilities":{"tools":{}},
                "serverInfo":call.server_info(),"instructions":instructions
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
            let reply = if acts {
                direct::call(from, chats, tools, call).await?
            } else {
                ask::call(from, chats, call).await?
            };
            match reply {
                Reply::Said(said) => call.result(said.result()),
                Reply::Other(result) => call.result(result),
                Reply::Invalid(text) => call.invalid(text),
            }
        }
        (Form::Current, "tasks/get" | "tasks/update" | "tasks/cancel") => {
            task(from, chats, tools, call).await?
        }
        _ => call.unknown_method(),
    })
}

/// The three methods about a task, whose id is the request id of an ask or a direct call.
async fn task<P: ChatPort + 'static, T: ToolPort + 'static>(
    from: &Caller,
    chats: &'static P,
    tools: &'static T,
    call: &Call,
) -> Result<Response, Refusal> {
    let acts = from.connection.way == Way::McpTools;
    let id = call.params["taskId"].as_str().unwrap_or_default();
    let unknown = || Ok(call.invalid("Unknown taskId"));
    if call.method == "tasks/cancel" {
        let known = if acts {
            direct::stop(from, tools, id).await?
        } else {
            ask::stop(from, chats, id).await?
        };
        return if known {
            Ok(call.result(json!({})))
        } else {
            unknown()
        };
    }
    let stand = if acts {
        direct::stand(from, id).await?
    } else {
        ask::stand(from, chats, id).await?
    };
    let Some(stand) = stand else { return unknown() };
    if call.method == "tasks/update" {
        let responses = &call.params["inputResponses"];
        if !responses.is_object() {
            return Ok(call.invalid("inputResponses must be an object"));
        }
        // Answers a form; for a link it only hides the question, and what the person has to
        // decide stays open.
        forms::answer(from, chats, id, responses).await?;
        return Ok(call.result(json!({})));
    }
    let task = match tasks::view(from, call.declared, &stand).await? {
        Some(task) => task,
        None => {
            let said = if acts {
                direct::outcome(from, id, None).await?
            } else {
                ask::outcome(from, chats, id).await?
            };
            tasks::completed(&stand, &said)
        }
    };
    Ok(call.result(task))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_greeting_names_the_agent_and_only_the_abilities_it_was_given() {
        let mut profile = AgentProfile {
            name: "Basil & Ember".into(),
            short_name: Some("basil-ember".into()),
            description: "Wood-fired kitchen".into(),
        };
        let called = "This is the agent Basil & Ember (basil-ember). ";
        assert_eq!(
            greeted(Some(&profile), true, &["base".into(), "credentials".into()]),
            format!(
                "{called}{ACT}\n\nIts abilities: base, credentials.\n\n\
                 About the agent: Wood-fired kitchen"
            )
        );
        profile.description.clear();
        assert_eq!(
            greeted(Some(&profile), false, &[]),
            format!("{called}{ASK}")
        );
        assert_eq!(greeted(None, false, &[]), ASK);
    }
}
