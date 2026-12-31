//! The A2A 1.0 address of an agent: JSON-RPC over one POST route, and its public card
//! (docs/outside-agents/protocols.md, section 7).
use crate::a2a_stream::{settled, slot, Watch};
use crate::a2a_task::{room, task, tasks, Shown};
use crate::a2a_wire::{
    history, id, result, Fault, Sent, INVALID_REQUEST, PARSE_ERROR, UNKNOWN_METHOD,
};
use crate::asks::{ask_with_files, cancel, read, Ask, Asked, Message};
use crate::callbacks::{self, Checked, Post};
use crate::caller::{caller, Caller, Refusal};
use crate::person::held;
use crate::{a2a_card, ChatPort};
use axum::body::{to_bytes, Body};
use axum::extract::{Path, Request};
use axum::http::request::Parts;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use webagent_app_state::{App, State};
use webagent_host_core::ApiError;
use webagent_outside_agents::Address;

/// The app's own limit for a request body.
const MAX_BODY: usize = 2 * 1024 * 1024;
const VERSION: &str = "a2a-version";

/// The A2A addresses. `origin` gives this installation's public address, and `net` reaches the
/// addresses that callers want to be told at.
pub fn a2a_router<P: ChatPort + 'static, N: Post + 'static>(
    chats: &'static P,
    net: &'static N,
    origin: fn() -> Option<String>,
) -> Router<App> {
    let card = move |State(app): State<App>, Path(agent): Path<String>| async move {
        match a2a_card::public(&app, origin().as_deref(), &agent).await {
            Ok(Some(card)) => Json(card).into_response(),
            Ok(None) => ApiError(StatusCode::NOT_FOUND, "Not found".into()).into_response(),
            Err(error) => ApiError::from(error).into_response(),
        }
    };
    let call = move |State(app): State<App>, Path(agent): Path<String>, request: Request| async move {
        serve(&app, chats, net, origin().as_deref(), &agent, request).await
    };
    // The card takes no token: from it an app learns how to sign in.
    Router::new()
        .route("/agent/{agent}/a2a", post(call))
        .route("/agent/{agent}/a2a/.well-known/agent-card.json", get(card))
}

async fn serve<P: ChatPort + 'static, N: Post>(
    app: &App,
    chats: &'static P,
    net: &N,
    origin: Option<&str>,
    name: &str,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let address = Address::of_path(&format!("agent/{name}/a2a"));
    let caller = match caller(app, origin, &parts, address.as_ref()).await {
        Ok(caller) => caller,
        Err(refusal) => return Fault::from(refusal).answer(&Value::Null),
    };
    let call = match Call::read(&parts, body).await {
        Ok(call) => call,
        Err((status, fault)) => return fault.answer_with(status),
    };
    let answer = if version_ok(&parts) {
        call.run(caller, chats, net).await
    } else {
        Err(Fault::version())
    };
    answer.unwrap_or_else(|fault| fault.answer(&call.id))
}

/// One JSON-RPC request.
#[derive(Debug)]
struct Call {
    id: Value,
    method: String,
    params: Value,
}

/// Whether the caller speaks A2A 1.0; one that names no version speaks 0.3.
fn version_ok(parts: &Parts) -> bool {
    match parts.headers.get(VERSION) {
        Some(version) => version.as_bytes().trim_ascii() == b"1.0",
        None => parts.uri.query().is_some_and(|query| {
            query.split('&').any(|pair| {
                pair.split_once('=').is_some_and(|(name, value)| {
                    name.eq_ignore_ascii_case(VERSION) && value == "1.0"
                })
            })
        }),
    }
}

impl Call {
    async fn read(parts: &Parts, body: Body) -> Result<Self, (StatusCode, Fault)> {
        let json = parts
            .headers
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .map(|value| value.trim().to_ascii_lowercase());
        if !matches!(
            json.as_deref(),
            Some("application/json" | "application/a2a+json")
        ) {
            let fault = Fault::content("Send Content-Type: application/json");
            return Err((StatusCode::UNSUPPORTED_MEDIA_TYPE, fault));
        }
        let body = to_bytes(body, MAX_BODY).await.map_err(|_| {
            let text = "The request is larger than 2 MB or did not arrive whole";
            let fault = Fault::plain(INVALID_REQUEST, text);
            (StatusCode::PAYLOAD_TOO_LARGE, fault)
        })?;
        let sent: Value = serde_json::from_slice(&body).map_err(|_| {
            let fault = Fault::plain(PARSE_ERROR, "The body is not JSON");
            (StatusCode::BAD_REQUEST, fault)
        })?;
        Self::of(sent).ok_or_else(|| {
            let text = "Send one JSON-RPC 2.0 request with an id and a method";
            let fault = Fault::plain(INVALID_REQUEST, text);
            (StatusCode::BAD_REQUEST, fault)
        })
    }

    /// `None` for a batch, a notification and anything else that is not one request.
    fn of(mut sent: Value) -> Option<Self> {
        let sent = sent.as_object_mut()?;
        let id = sent.remove("id")?;
        let usable = id.is_string() || id.is_number() || id.is_null();
        if !usable || sent.get("jsonrpc")? != "2.0" {
            return None;
        }
        let method = sent.get("method")?.as_str()?.to_owned();
        let params = sent.remove("params").unwrap_or_else(|| json!({}));
        Some(Self { id, method, params })
    }

    async fn run<P: ChatPort + 'static, N: Post>(
        &self,
        caller: Caller,
        chats: &'static P,
        net: &N,
    ) -> Result<Response, Fault> {
        let (app, from) = (&caller.app, &caller.connection);
        if !self.params.is_object() {
            return Err(Fault::field("params", "An object is expected"));
        }
        let answer = match self.method.as_str() {
            "SendMessage" => return self.send(caller, chats, net, false).await,
            "SendStreamingMessage" => return self.send(caller, chats, net, true).await,
            "SubscribeToTask" => {
                let ask = self.task(&caller, chats).await?;
                if ask.state.ended() {
                    return Err(Fault::unsupported(
                        "This task has ended. Read it with GetTask.",
                    ));
                }
                let slot = slot(&caller)?;
                let watch = Watch::new(caller, chats, self.id.clone(), WHOLE, slot);
                return watch.events(ask).await;
            }
            "GetTask" => {
                let shown = Shown {
                    history: history(&self.params, "historyLength")?,
                    ..WHOLE
                };
                let ask = self.task(&caller, chats).await?;
                task(&caller, &ask, shown, &mut room()).await?
            }
            "CancelTask" => {
                if self.task(&caller, chats).await?.state.ended() {
                    return Err(Fault::not_cancelable());
                }
                let id = self.task_id()?;
                let ask = cancel(app, chats, from, id).await?;
                caller.wake().await;
                let ask = ask.ok_or_else(Fault::unknown_task)?;
                task(&caller, &ask, WHOLE, &mut room()).await?
            }
            "ListTasks" => tasks(&caller, chats, &self.params).await?,
            "GetExtendedAgentCard" => {
                a2a_card::full(app, &caller.origin, &from.resource, &from.agent_id).await?
            }
            "CreateTaskPushNotificationConfig" => {
                let ask = self.named(&caller, chats, "taskId").await?;
                if ask.state.ended() {
                    return Err(callbacks::ended());
                }
                callbacks::create(&caller, net, &ask.id, &self.params).await?
            }
            "GetTaskPushNotificationConfig" => {
                let ask = self.named(&caller, chats, "taskId").await?;
                callbacks::get(&caller, &ask.id, &self.params).await?
            }
            "ListTaskPushNotificationConfigs" => {
                let ask = self.named(&caller, chats, "taskId").await?;
                callbacks::list(&caller, &ask.id).await?
            }
            "DeleteTaskPushNotificationConfig" => {
                let ask = self.named(&caller, chats, "taskId").await?;
                callbacks::delete(&caller, &ask.id, &self.params).await?
            }
            _ => return Err(Fault::plain(UNKNOWN_METHOD, "Unknown method")),
        };
        Ok(Json(result(&self.id, &answer)).into_response())
    }

    fn task_id(&self) -> Result<&str, Fault> {
        self.id_in("id")
    }

    fn id_in(&self, field: &str) -> Result<&str, Fault> {
        id(&self.params, field, field)?.ok_or_else(|| Fault::field(field, "An id is required"))
    }

    /// The task the request names, which must belong to the caller's line.
    async fn task<P: ChatPort>(&self, caller: &Caller, chats: &P) -> Result<Ask, Fault> {
        self.named(caller, chats, "id").await
    }

    /// The task whose id stands in `field`.
    async fn named<P: ChatPort>(
        &self,
        caller: &Caller,
        chats: &P,
        field: &str,
    ) -> Result<Ask, Fault> {
        read(&caller.app, chats, &caller.connection, self.id_in(field)?)
            .await?
            .ok_or_else(Fault::unknown_task)
    }

    async fn send<P: ChatPort + 'static, N: Post>(
        &self,
        caller: Caller,
        chats: &'static P,
        net: &N,
        stream: bool,
    ) -> Result<Response, Fault> {
        let sent = Sent::read(&self.params)?;
        if let Some(id) = &sent.task {
            let named = read(&caller.app, chats, &caller.connection, id).await?;
            return Err(no_more(named.as_ref(), sent.context.as_deref()));
        }
        caller.admit_call().await.map_err(Refusal::TooMany)?;
        let shown = Shown {
            history: sent.history,
            ..WHOLE
        };
        let waits = stream || !sent.immediately;
        // Taken first: without a place nothing is started.
        let slot = waits.then(|| slot(&caller)).transpose()?;
        // Checked first, too: a message with an address that is not taken starts nothing.
        let wanted = &self.params["configuration"]["taskPushNotificationConfig"];
        let callback = if wanted.is_null() {
            None
        } else {
            let at = "configuration.taskPushNotificationConfig";
            Some(Checked::new(&caller, net, wanted, at, None).await?)
        };

        // On its own, so that a caller who hangs up does not cut an admission in the middle.
        let sender = caller.clone();
        let asked = tokio::spawn(async move {
            let message = Message {
                text: &sent.text,
                chat: sent.context.as_deref(),
                message_id: Some(&sent.message_id),
            };
            let from = &sender.connection;
            let asked = ask_with_files(&sender.app, chats, from, message, &sent.files).await;
            sender.wake().await;
            match (asked, callback) {
                (Ok(Asked::Ask(ask)), Some(callback)) => {
                    // Not kept for a task that has ended: this answer tells its end.
                    callback.save(&sender, &ask.id).await?;
                    // Read after that, so that a change before it is in the answer.
                    let ask = read(&sender.app, chats, from, &ask.id).await?;
                    Ok(ask.map_or(Asked::UnknownChat, Asked::Ask))
                }
                (asked, _) => asked,
            }
        });
        let ask = match asked.await.map_err(anyhow::Error::from)?? {
            Asked::Ask(ask) => ask,
            other => return Err(not_taken(&caller, other).await),
        };
        if let Some(slot) = slot.filter(|_| stream || !settled(&ask)) {
            let watch = Watch::new(caller, chats, self.id.clone(), shown, slot);
            return if stream {
                watch.events(ask).await
            } else {
                Ok(watch.answer(ask))
            };
        }
        let task = task(&caller, &ask, shown, &mut room()).await?;
        Ok(Json(result(&self.id, &json!({"task":task}))).into_response())
    }
}

/// A task with its answer and without the caller's message.
const WHOLE: Shown = Shown {
    history: false,
    artifacts: true,
};

/// Why the task a message names takes no message: every task is one question.
fn no_more(task: Option<&Ask>, context: Option<&str>) -> Fault {
    let Some(task) = task else {
        return Fault::unknown_task();
    };
    if context.is_some() && context != task.chat.as_deref() {
        return Fault::field("message.contextId", "The task is in another context");
    }
    if task.state.ended() {
        let text = "This task has ended. Send the message without taskId and with the same \
                    contextId.";
        return Fault::unsupported(text);
    }
    let text = "This task takes no further messages. Wait for it, cancel it, or start a new task.";
    Fault::own(-32004, "TASK_BUSY", text, json!({}))
}

/// Why the app did not take a message.
async fn not_taken(caller: &Caller, asked: Asked) -> Fault {
    match asked {
        Asked::Busy(live) => {
            let metadata = live.map_or(json!({}), |ask| json!({"taskId":ask.id}));
            let text = "This context has unfinished work. Wait until it has ended.";
            Fault::own(-32004, "CONTEXT_BUSY", text, metadata)
        }
        Asked::Reused => {
            let text = "This messageId was used for another message";
            Fault::field("message.messageId", text)
        }
        Asked::UnknownChat => Fault::unknown_context(),
        Asked::Held(request) => match held(caller, &request, "SendMessage").await {
            Ok(text) => Fault::own(-32004, "STOPPED_BY_PERSON", &text, json!({})),
            Err(error) => error.into(),
        },
        Asked::Closed(_) => match caller.still_open().await {
            Err(refusal) => refusal.into(),
            Ok(()) => Fault::refused("Access changed. Try again.".into()),
        },
        Asked::Refused(text) => Fault::refused(text),
        // Taken: the caller handles it.
        Asked::Ask(_) => Fault::refused("Try again".into()),
    }
}

#[cfg(test)]
#[path = "a2a_tests.rs"]
mod tests;
