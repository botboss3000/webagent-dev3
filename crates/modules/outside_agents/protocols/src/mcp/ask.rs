//! The tools `ask_agent`, `check_request` and `cancel_request`
//! (docs/outside-agents/protocols.md, section 4).
use super::common::{
    check_arguments, hints, request_tools, said, too_many_waiting, unknown_request, wrong, Reply,
    Said,
};
use super::forms;
use super::links::{Action, Answered};
use super::person;
use super::tasks::{self, Progress, Stand, NOT_THIS_CALL};
use super::wire::{Call, Declared, Form};
use crate::asks::{ask, cancel, is_question, read, Ask, Asked, Message};
use crate::caller::{Caller, Refusal};
use crate::store::State;
use crate::ChatPort;
use anyhow::anyhow;
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::time::{Duration, Instant};
use webagent_outside_agents_host::Renew;

/// How often an ask is read while a call waits for it.
const PROBE: Duration = Duration::from_secs(1);
/// After this many of them the connection is checked again.
const CHECK_EVERY: u32 = 3;
/// Characters of the agent's own description in the tool list.
pub(super) const ABOUT_LIMIT: usize = 1000;

/// The tool list, by name; the same for every connection of this person and agent.
pub(super) async fn tools(from: &Caller) -> anyhow::Result<Value> {
    let agent = &from.connection.agent_id;
    let store = from.app.store.for_agent(agent).await?;
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT name,description FROM agents WHERE id=?")
            .bind(agent)
            .fetch_optional(&store.agent_pool)
            .await?;
    let (name, about) = row.unwrap_or_default();
    let name = Some(name.trim()).filter(|name| !name.is_empty());
    let about: String = about.trim().chars().take(ABOUT_LIMIT).collect();
    let mut description =
        "Send a message to the agent and get its answer and a chat_id.".to_owned();
    if !about.is_empty() {
        let _ = write!(description, " About the agent: {about}");
    }
    let [cancel, check] = request_tools();
    Ok(json!([
        {"name":"ask_agent","title":format!("Ask {}", name.unwrap_or("the agent")),
         "description":description,
         "inputSchema":{"type":"object","additionalProperties":false,"required":["message"],
            "properties":{
                "message":{"type":"string","minLength":1,
                    "description":"What to tell or ask the agent, at most 65,536 bytes"},
                "chat_id":{"type":"string","description":
                    "Continue this conversation; leave it out to start a new one"}}},
         "annotations":hints(false, true, false, true)},
        cancel,
        check
    ]))
}

/// Run the tool that `call` names.
pub(super) async fn call<P: ChatPort + 'static>(
    from: &Caller,
    chats: &'static P,
    call: &Call,
) -> Result<Reply, Refusal> {
    let arguments = &call.params["arguments"];
    Ok(match call.params["name"].as_str().unwrap_or_default() {
        "ask_agent" => ask_agent(from, chats, call, arguments).await?,
        "check_request" => check_request(from, chats, call, arguments).await?,
        // Always text, also for a client with tasks.
        "cancel_request" => cancel_request(from, chats, arguments).await?.into(),
        _ => Reply::Invalid("Unknown tool"),
    })
}

async fn ask_agent<P: ChatPort + 'static>(
    from: &Caller,
    chats: &'static P,
    call: &Call,
    arguments: &Value,
) -> Result<Reply, Refusal> {
    let again = match tasks::again(call) {
        Ok(again) => again,
        Err(text) => return Ok(Reply::Invalid(text)),
    };
    let Some(text) = arguments["message"].as_str() else {
        return Ok(wrong("message is missing or no text.").into());
    };
    let chat = match &arguments["chat_id"] {
        Value::Null => None,
        Value::String(chat) => Some(chat.clone()),
        _ => return Ok(wrong("chat_id must be a text.").into()),
    };
    if let Some((id, responses)) = again {
        let (app, connection) = (&from.app, &from.connection);
        if !is_question(app, connection, id, chat.as_deref(), text).await? {
            return Ok(Reply::Invalid(NOT_THIS_CALL));
        }
        return go_on(from, chats, call.declared, id, responses).await;
    }
    if let Err(wait) = from.admit_call().await {
        return Ok(wrong(format!("Too many calls. Wait {wait} seconds.")).into());
    }
    let Some(_slot) = from.slot() else {
        return Ok(too_many_waiting().into());
    };
    let (asked, hang_up) = start(from, chats, call.form, text.to_owned(), chat).await?;
    let answer = match asked {
        Asked::Ask(ask) => {
            let wait = tasks::wait(call.declared, from.settings.answer_wait_seconds);
            let ask = settled(from, chats, ask, None, wait).await?;
            reply(from, call.declared, ask, None).await?
        }
        Asked::Busy(Some(live)) => wrong(format!(
            "This chat is still working on an earlier request (request_id \"{}\"). Check or \
             cancel that one, or leave out chat_id to start a new chat.",
            live.id
        ))
        .into(),
        Asked::Busy(None) => {
            wrong("The person is using this chat right now. Try again later, or leave out chat_id.")
                .into()
        }
        // Only a message id can be used twice, and MCP has none.
        Asked::Reused => return Err(anyhow!("A message without an id named another").into()),
        Asked::UnknownChat => wrong("Unknown chat_id").into(),
        Asked::Closed(_) => {
            from.still_open().await?;
            wrong("Access was just changed. Try again.").into()
        }
        Asked::Held(request) => said(person::held(from, &request, "ask_agent").await?).into(),
        Asked::Refused(text) => wrong(text).into(),
    };
    if let Some(hang_up) = hang_up {
        hang_up.answered();
    }
    Ok(answer)
}

/// The call that made ask `id`, sent again with the client's answer to its question. Nothing starts
/// here, so it counts only as a request.
async fn go_on<P: ChatPort>(
    from: &Caller,
    chats: &P,
    declared: Declared,
    id: &str,
    responses: &Value,
) -> Result<Reply, Refusal> {
    let ask = read(&from.app, chats, &from.connection, id).await;
    let Some(ask) = ask.map_err(Refusal::Failed)? else {
        return Ok(Reply::Invalid(NOT_THIS_CALL));
    };
    let answered = forms::answer(from, chats, id, responses).await?;
    let Some(_slot) = from.slot() else {
        return Ok(too_many_waiting().into());
    };
    let known = answered
        .as_ref()
        .filter(|answered| answered.action == Action::Accept)
        .map(|answered| answered.asked.as_str());
    let wait = tasks::wait(declared, from.settings.answer_wait_seconds);
    let ask = settled(from, chats, ask, known, wait).await?;
    reply(from, declared, ask, answered.as_ref()).await
}

/// `ask` in the way the client declared; `None` is one whose chat is gone.
async fn reply(
    from: &Caller,
    declared: Declared,
    ask: Option<Ask>,
    answered: Option<&Answered>,
) -> Result<Reply, Refusal> {
    let Some(ask) = ask else {
        return Ok(unknown_request().into());
    };
    if let Some(reply) = tasks::instead(from, declared, &standing(&ask), answered).await? {
        return Ok(reply);
    }
    Ok(shown(from, &ask, 0, Renew::Expired).await?.into())
}

fn standing(ask: &Ask) -> Stand {
    Stand {
        id: ask.id.clone(),
        progress: match ask.state {
            State::Cancelled => Progress::Cancelled,
            state if state.ended() => Progress::Ended,
            _ => Progress::Open,
        },
        waiting: ask.waiting.clone(),
        created_at: ask.created_at,
        changed_at: ask.state_at,
    }
}

/// Where ask `id` stands, for its task; `None` for an id this line does not have.
pub(super) async fn stand<P: ChatPort>(
    from: &Caller,
    chats: &P,
    id: &str,
) -> Result<Option<Stand>, Refusal> {
    let ask = read(&from.app, chats, &from.connection, id).await;
    Ok(ask.map_err(Refusal::Failed)?.as_ref().map(standing))
}

/// What ask `id` ended with, for its task.
pub(super) async fn outcome<P: ChatPort>(
    from: &Caller,
    chats: &P,
    id: &str,
) -> Result<Said, Refusal> {
    let ask = read(&from.app, chats, &from.connection, id).await;
    match ask.map_err(Refusal::Failed)? {
        Some(ask) => shown(from, &ask, 0, Renew::Expired).await,
        None => Ok(unknown_request()),
    }
}

/// Stop ask `id`, if it can be stopped; false for an id this line does not have.
pub(super) async fn stop<P: ChatPort>(from: &Caller, chats: &P, id: &str) -> Result<bool, Refusal> {
    let left = cancel(&from.app, chats, &from.connection, id).await;
    from.wake().await;
    Ok(left.map_err(Refusal::Failed)?.is_some())
}

/// Send the message in a task of its own: a client that hangs up meanwhile must not leave half
/// an admission behind.
async fn start<P: ChatPort + 'static>(
    from: &Caller,
    chats: &'static P,
    form: Form,
    text: String,
    chat: Option<String>,
) -> Result<(Asked, Option<HangUp<P>>), Refusal> {
    let (done, asked) = tokio::sync::oneshot::channel();
    let from = from.clone();
    tokio::spawn(async move {
        let message = Message {
            text: &text,
            chat: chat.as_deref(),
            message_id: None,
        };
        let asked = ask(&from.app, chats, &from.connection, message).await;
        from.wake().await;
        let hang_up = match &asked {
            Ok(Asked::Ask(ask)) if form == Form::Current && !ask.joined => Some(HangUp {
                from,
                chats,
                ask: Some(ask.id.clone()),
            }),
            _ => None,
        };
        // Nobody there any more: what comes back is dropped, and the ask is cancelled.
        drop(done.send((asked, hang_up)));
    });
    let (asked, hang_up) = asked
        .await
        .map_err(|_| anyhow!("The task that sends an outside message ended early"))?;
    Ok((asked.map_err(Refusal::Failed)?, hang_up))
}

/// Cancels the ask a call made when the call ends without an answer: in the current form a
/// client that hangs up takes its request back, and it holds no id to do so itself.
struct HangUp<P: ChatPort + 'static> {
    from: Caller,
    chats: &'static P,
    ask: Option<String>,
}

impl<P: ChatPort + 'static> HangUp<P> {
    fn answered(mut self) {
        self.ask = None;
    }
}

impl<P: ChatPort + 'static> Drop for HangUp<P> {
    fn drop(&mut self) {
        let Some(id) = self.ask.take() else { return };
        // None while the app shuts down; the ask then simply goes on.
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (from, chats) = (self.from.clone(), self.chats);
        runtime.spawn(async move {
            if let Err(error) = cancel(&from.app, chats, &from.connection, &id).await {
                tracing::warn!(status = %error.0, "An abandoned outside ask was not cancelled");
            }
            from.wake().await;
        });
    }
}

/// Whether there is something to tell the caller: the ask ended, or waits for an answer of the
/// person other than request `known`.
fn rests(ask: &Ask, known: Option<&str>) -> bool {
    ask.state.ended()
        || ask
            .waiting
            .as_ref()
            .is_some_and(|waiting| Some(waiting.id.as_str()) != known)
}

/// Follow `ask` until it [`rests`] or `wait` seconds are over. `None` when its chat went meanwhile.
async fn settled<P: ChatPort>(
    from: &Caller,
    chats: &P,
    mut ask: Ask,
    known: Option<&str>,
    wait: u64,
) -> Result<Option<Ask>, Refusal> {
    let started = Instant::now();
    let wait = Duration::from_secs(wait);
    let mut probes = 0;
    while !rests(&ask, known) && started.elapsed() < wait {
        tokio::select! {
            () = from.app.stop.cancelled() => break,
            () = tokio::time::sleep(PROBE) => {}
        }
        probes += 1;
        if probes % CHECK_EVERY == 0 {
            from.still_open().await?;
        }
        match read(&from.app, chats, &from.connection, &ask.id).await {
            Ok(Some(now)) => ask = now,
            Ok(None) => return Ok(None),
            Err(error) => return Err(Refusal::Failed(error)),
        }
    }
    if probes > 0 {
        // Nothing the agent said leaves after the connection ended.
        from.still_open().await?;
    }
    Ok(Some(ask))
}

/// Text, or a form the agent came to after the first answer, for a client that shows forms.
async fn check_request<P: ChatPort>(
    from: &Caller,
    chats: &P,
    call: &Call,
    arguments: &Value,
) -> Result<Reply, Refusal> {
    let (offset, new_link) = match check_arguments(arguments) {
        Ok(read) => read,
        Err(refused) => return Ok(refused.into()),
    };
    let again = match tasks::again(call) {
        Ok(again) => again,
        Err(text) => return Ok(Reply::Invalid(text)),
    };
    let Some(mut ask) = find(from, chats, arguments).await? else {
        return Ok(unknown_request().into());
    };
    let mut answered = None;
    if let Some((id, responses)) = again {
        if id != ask.id {
            return Ok(Reply::Invalid(NOT_THIS_CALL));
        }
        answered = forms::answer(from, chats, id, responses).await?;
        // What was filled in changed where it stands.
        ask = match find(from, chats, arguments).await? {
            Some(ask) => ask,
            None => return Ok(unknown_request().into()),
        };
    }
    if new_link && ask.waiting.is_some() {
        return Ok(shown(from, &ask, offset, Renew::Asked).await?.into());
    }
    let Some(_slot) = from.slot() else {
        return Ok(too_many_waiting().into());
    };
    // A link the client never got is told at once; for one it has, only news end the wait.
    let known = match &ask.waiting {
        Some(waiting) if person::given(from, &waiting.id).await? => Some(waiting.id.clone()),
        _ => None,
    };
    let _following = match &known {
        Some(known) => person::follow(from, known).await?,
        None => None,
    };
    let wait = from.settings.answer_wait_seconds.into();
    let Some(ask) = settled(from, chats, ask, known.as_deref(), wait).await? else {
        return Ok(unknown_request().into());
    };
    let stand = standing(&ask);
    if let Some(reply) = tasks::form(from, call.declared, &stand, answered.as_ref()).await? {
        return Ok(reply);
    }
    Ok(shown(from, &ask, offset, Renew::Expired).await?.into())
}

async fn cancel_request<P: ChatPort>(
    from: &Caller,
    chats: &P,
    arguments: &Value,
) -> Result<Said, Refusal> {
    let Some(ask) = find(from, chats, arguments).await? else {
        return Ok(unknown_request());
    };
    if ask.state.ended() {
        return finished(from, &ask).await;
    }
    let left = cancel(&from.app, chats, &from.connection, &ask.id)
        .await
        .map_err(Refusal::Failed)?;
    from.wake().await;
    match left {
        Some(ask) if ask.state == State::Cancelled => Ok(said(with_chat("Cancelled.", &ask))),
        Some(ask) if ask.state.ended() => finished(from, &ask).await,
        Some(ask) => Ok(wrong(format!(
            "It could not be stopped now. Call check_request with request_id \"{}\" to see how it \
             goes on.",
            ask.id
        ))),
        None => Ok(unknown_request()),
    }
}

/// The answer to cancelling an ask that had ended.
async fn finished(from: &Caller, ask: &Ask) -> Result<Said, Refusal> {
    let answer = shown(from, ask, 0, Renew::Expired).await?;
    Ok(said(format!("Already finished.\n\n{}", answer.text)))
}

/// The ask `request_id` names. An id of somebody else is found no more than one never made.
async fn find<P: ChatPort>(
    from: &Caller,
    chats: &P,
    arguments: &Value,
) -> Result<Option<Ask>, Refusal> {
    let Some(id) = arguments["request_id"].as_str() else {
        return Ok(None);
    };
    read(&from.app, chats, &from.connection, id)
        .await
        .map_err(Refusal::Failed)
}

fn with_chat(text: &str, ask: &Ask) -> String {
    match &ask.chat {
        Some(chat) => format!("{text}\n\nchat_id: {chat}"),
        None => text.to_owned(),
    }
}

/// `ask` as the caller reads it.
async fn shown(from: &Caller, ask: &Ask, offset: usize, renew: Renew) -> Result<Said, Refusal> {
    let asks_person = match &ask.waiting {
        Some(waiting) => person::waiting(from, &ask.id, waiting, renew).await?,
        None => None,
    };
    if let Some(text) = asks_person {
        return Ok(said(text));
    }
    let max = usize::try_from(from.settings.result_max_chars).unwrap_or(usize::MAX);
    let long = |text: &str| part(text, &ask.id, offset, max);
    Ok(match ask.state {
        State::Submitted | State::Working | State::Waiting => {
            let mut text = format!(
                "Still working. Call check_request with request_id \"{}\" to get the answer.",
                ask.id
            );
            if let Some(chat) = &ask.chat {
                let _ = write!(text, " chat_id: {chat}");
            }
            said(text)
        }
        State::Completed => {
            let answer = ask.text.as_deref().unwrap_or_default();
            let answer = if answer.trim().is_empty() {
                "The agent finished without a text."
            } else {
                answer
            };
            match long(answer) {
                Ok((mut text, last)) => {
                    if last {
                        text.push_str(&files(ask));
                    }
                    said(with_chat(&text, ask))
                }
                Err(text) => wrong(text),
            }
        }
        State::Failed => {
            let text = ask.text.as_deref().unwrap_or(match ask.reason.as_deref() {
                Some("not_started") => "The message was not sent. Call ask_agent again.",
                Some("review" | "review_error") => "The app's message check did not let it go on.",
                _ => "The agent could not finish this.",
            });
            match long(text) {
                Ok((text, _)) => wrong(with_chat(&text, ask)),
                Err(text) => wrong(text),
            }
        }
        State::Cancelled => wrong(with_chat("This request was cancelled.", ask)),
        State::Rejected => {
            let text = match ask.reason.as_deref() {
                Some("review") => "The app's message check refused this message.",
                _ => "The app could not check this message. Try again later.",
            };
            wrong(with_chat(text, ask))
        }
    })
}

/// The part of `text` that begins at character `offset`, with a first line that says so when it
/// is not the whole, and whether it is the last one.
fn part(text: &str, id: &str, offset: usize, max: usize) -> Result<(String, bool), String> {
    let length = text.chars().count();
    if offset > 0 && offset >= length {
        return Err(format!(
            "offset is past the end: the answer has {length} characters."
        ));
    }
    if length <= max && offset == 0 {
        return Ok((text.to_owned(), true));
    }
    let end = offset.saturating_add(max);
    let line = format!("Part {} of {}.", offset / max + 1, length.div_ceil(max));
    let piece: String = text.chars().skip(offset).take(max).collect();
    if end >= length {
        return Ok((format!("{line}\n\n{piece}"), true));
    }
    let next = format!(
        "{line} Call check_request with request_id \"{id}\" and offset {end} for the next part."
    );
    Ok((format!("{next}\n\n{piece}"), false))
}

/// The files the agent added to its answer, by name; they stay in the app.
fn files(ask: &Ask) -> String {
    let mut text = String::new();
    for file in &ask.files {
        if text.is_empty() {
            text.push_str("\n\nFiles, which the person finds in the chat in the app:");
        }
        let _ = write!(
            text,
            "\n- {} ({}, {} bytes)",
            file["name"].as_str().unwrap_or("file"),
            file["media_type"].as_str().unwrap_or("unknown type"),
            file["bytes"].as_u64().unwrap_or_default()
        );
    }
    text
}

#[cfg(test)]
#[path = "ask_tests.rs"]
mod tests;
