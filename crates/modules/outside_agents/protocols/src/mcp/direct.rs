//! "Act as the agent": the agent's own tools as MCP tools, each call run by
//! `webagent_outside_run` (docs/outside-agents/protocols.md, section 5). A client that hangs up
//! cancels nothing here: the same call sent again finds the one it began.
use super::common::{
    check_arguments, hints, request_tools, said, too_many_waiting, unknown_request, wrong, Said,
};
use super::person;
use crate::caller::{Caller, Refusal};
use anyhow::anyhow;
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::time::{Duration, Instant};
use webagent_host_core::{digest, ApiError};
use webagent_outside_agents_host::Renew;
use webagent_outside_run::{
    cancel, follow_call, start_call, wait_call, waits_for, Answer, NotStarted, Reason, Started,
    State, ToolPort,
};
use webagent_person_requests::messages::Message;

/// The argument that keeps the people of one connection apart. Only this address knows it: the
/// tool, its approval and the stored call never see it.
const CONVERSATION: &str = "_conversation";
const LABEL_CHARS: usize = 64;

/// The tools of this person's level with the agent, by name.
pub(super) async fn list<T: ToolPort>(from: &Caller, tools: &T) -> Result<Value, Refusal> {
    let connection = &from.connection;
    // Without a chat yet, a new one is described; none is made for a mere look at the list.
    let chat = tools
        .chat(&from.app, connection, "")
        .await
        .map_err(Refusal::Failed)?;
    let offered = tools
        .offered(&from.app, connection, chat.as_deref())
        .await
        .map_err(Refusal::Failed)?;
    let mut list: Vec<Value> = offered.into_iter().map(entry).collect();
    list.extend(request_tools());
    list.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(Value::Array(list))
}

/// One offered tool as MCP describes tools.
fn entry(mut tool: Value) -> Value {
    let name = tool["name"].as_str().unwrap_or_default();
    let mut title = name.replace('_', " ");
    if let Some(first) = title.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let mut description = tool["description"].as_str().unwrap_or_default().to_owned();
    for (field, text) in [
        ("has_guide", " Has a guide."),
        ("asks_person", " A person is asked first."),
    ] {
        if tool[field] == true {
            description.push_str(text);
        }
    }
    let reads = tool["effect"] == "read";
    let name = name.to_owned();
    let mut schema = tool["parameters"].take();
    if !schema.is_object() {
        schema = json!({"type":"object"});
    }
    if !schema["properties"].is_object() {
        schema["properties"] = json!({});
    }
    schema["properties"][CONVERSATION] = json!({"type":"string","minLength":1,
        "maxLength":LABEL_CHARS,
        "description":"Same label for every call made for one person or conversation"});
    json!({"name":name,"title":title,"description":description,"inputSchema":schema,
        "annotations":hints(reads, !reads, false, true)})
}

/// Run tool `name` for request `id`; `None` for one that is not offered, whatever the reason.
pub(super) async fn call<T: ToolPort + 'static>(
    from: &Caller,
    tools: &'static T,
    id: &Value,
    name: &str,
    arguments: &Value,
) -> Result<Option<Said>, Refusal> {
    match name {
        "check_request" => check_request(from, id, arguments).await.map(Some),
        "cancel_request" => cancel_request(from, tools, id, arguments).await.map(Some),
        _ => use_tool(from, tools, name, arguments).await,
    }
}

/// The conversation label and the tool's own arguments, or what is wrong with them.
fn split(arguments: &Value) -> Result<(String, Value), Said> {
    let mut own = match arguments {
        Value::Null => return Ok((String::new(), json!({}))),
        Value::Object(own) => own.clone(),
        _ => return Err(wrong("The arguments must be an object.")),
    };
    let label = match own.remove(CONVERSATION) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(label)) if (1..=LABEL_CHARS).contains(&label.chars().count()) => label,
        Some(_) => {
            return Err(wrong(format!(
                "{CONVERSATION} must be a text of 1 to {LABEL_CHARS} characters."
            )))
        }
    };
    Ok((label, Value::Object(own)))
}

async fn use_tool<T: ToolPort + 'static>(
    from: &Caller,
    tools: &'static T,
    name: &str,
    arguments: &Value,
) -> Result<Option<Said>, Refusal> {
    let (label, arguments) = match split(arguments) {
        Ok(split) => split,
        Err(refused) => return Ok(Some(refused)),
    };
    if let Err(wait) = from.admit_call().await {
        return Ok(Some(wrong(format!("Too many calls. Wait {wait} seconds."))));
    }
    let Some(_slot) = from.slot() else {
        return Ok(Some(too_many_waiting()));
    };
    let begun = Instant::now();
    // Asked again with the call; here it keeps a stopped client from making a chat.
    if let Some(request) = held(from).await? {
        return Ok(Some(stopped(from, &request).await?));
    }
    let started = match start(from, tools, label, name.to_owned(), arguments).await? {
        Ok(started) => started,
        Err(ApiError(status, text)) if status.as_u16() < 500 || status.as_u16() == 507 => {
            from.still_open().await?;
            return Ok(Some(wrong(text)));
        }
        Err(error) => return Err(Refusal::Failed(error)),
    };
    let call = match started {
        None => return Ok(None),
        Some(Started::NotStarted(refusal)) => return not_started(from, refusal).await,
        Some(Started::Call(call)) => call,
    };
    // Waiting for a place among the runs counts too: clients give up after a minute.
    let wait = Duration::from_secs(from.settings.answer_wait_seconds.into())
        .saturating_sub(begun.elapsed())
        .as_secs();
    // The same call sent again brings the same messages of the person again.
    let answer = digest(&json!(["call", call.run_id]));
    let answer = wait_call(&from.app, &from.connection, &call.run_id, wait, 0, &answer)
        .await
        .map_err(Refusal::Failed)?;
    let Some(answer) = open_answer(from, answer).await? else {
        return Ok(Some(unknown_request()));
    };
    let ended = matches!(answer.state, State::Finished | State::OutcomeUnknown);
    let mut shown = shown(from, answer, 0, Renew::Expired).await?;
    if call.repeated && ended {
        let notice = call.notice;
        shown.more.insert(
            0,
            notice.unwrap_or_else(|| "Not run again; this is the earlier result.".to_owned()),
        );
    }
    Ok(Some(shown))
}

/// Start the call in a task of its own: a client that hangs up meanwhile must not leave half a
/// chat or half a call behind. `Ok(None)` when the tool is not offered.
async fn start<T: ToolPort + 'static>(
    from: &Caller,
    tools: &'static T,
    label: String,
    name: String,
    arguments: Value,
) -> anyhow::Result<Result<Option<Started>, ApiError>> {
    let from = from.clone();
    tokio::spawn(async move {
        let (app, connection) = (&from.app, &from.connection);
        let chat = match tools.chat(app, connection, &label).await? {
            Some(chat) => chat,
            None => {
                // A name that is no tool makes no chat.
                let offered = tools.offered(app, connection, None).await?;
                if !offered.iter().any(|tool| tool["name"] == name.as_str()) {
                    return Ok(None);
                }
                tools.open_chat(app, connection, &label).await?
            }
        };
        start_call(app, tools, connection, &chat, &name, &arguments)
            .await
            .map(Some)
    })
    .await
    .map_err(|_| anyhow!("The task that starts a direct call ended early"))
}

async fn not_started(from: &Caller, refusal: NotStarted) -> Result<Option<Said>, Refusal> {
    match refusal.reason {
        Reason::UnknownTool => return Ok(None),
        Reason::AccessEnded => from.still_open().await?,
        Reason::StoppedByPerson => {
            if let Some(request) = held(from).await? {
                return Ok(Some(stopped(from, &request).await?));
            }
        }
        _ => {}
    }
    let mut text = refusal.text;
    if let Some(wait) = refusal.retry_after {
        let _ = write!(text, " Try again in {wait} seconds.");
    }
    Ok(Some(wrong(text)))
}

/// The request that holds this client since its person pressed Stop.
async fn held(from: &Caller) -> anyhow::Result<Option<String>> {
    let store = &from.app.store;
    let mut connection = store.pool.acquire().await?;
    webagent_outside_agents_host::held(store, &mut connection, &from.connection).await
}

async fn stopped(from: &Caller, request: &str) -> anyhow::Result<Said> {
    Ok(said(person::held(from, request, "the tool").await?))
}

async fn check_request(from: &Caller, id: &Value, arguments: &Value) -> Result<Said, Refusal> {
    let (offset, new_link) = match check_arguments(arguments) {
        Ok(read) => read,
        Err(refused) => return Ok(refused),
    };
    let Some(run) = arguments["request_id"].as_str() else {
        return Ok(unknown_request());
    };
    let (app, connection) = (&from.app, &from.connection);
    let waiting = waits_for(app, connection, run)
        .await
        .map_err(Refusal::Failed)?;
    let asked = new_link && waiting.is_some();
    // A link the client never got is told at once; for one it has, only news end the wait.
    let known = match &waiting {
        Some(waiting) if !asked && person::given(from, &waiting.id).await? => {
            Some(waiting.id.as_str())
        }
        _ => None,
    };
    let Some(_slot) = from.slot() else {
        return Ok(too_many_waiting());
    };
    let wait = from.settings.answer_wait_seconds.into();
    let name = answer_name(id, "check_request", arguments);
    let answer = follow_call(app, connection, run, wait, offset, &name, known)
        .await
        .map_err(Refusal::Failed)?;
    let renew = if asked { Renew::Asked } else { Renew::Expired };
    match open_answer(from, answer).await? {
        Some(answer) => shown(from, answer, offset, renew).await,
        None => Ok(unknown_request()),
    }
}

async fn cancel_request<T: ToolPort>(
    from: &Caller,
    tools: &T,
    id: &Value,
    arguments: &Value,
) -> Result<Said, Refusal> {
    let Some(run) = arguments["request_id"].as_str() else {
        return Ok(unknown_request());
    };
    let name = answer_name(id, "cancel_request", arguments);
    let answer = cancel(&from.app, tools, &from.connection, run, &name)
        .await
        .map_err(Refusal::Failed)?;
    from.wake().await;
    let Some(answer) = open_answer(from, answer).await? else {
        return Ok(unknown_request());
    };
    let (state, noted) = (answer.state, answer.text.is_some());
    let run = answer.request_id.clone();
    let mut shown = shown(from, answer, 0, Renew::Expired).await?;
    match state {
        // What was asked for, so no error.
        State::NotRun => shown.error = false,
        State::Finished if !noted => shown.more.insert(0, "Already finished.".to_owned()),
        State::Running | State::WaitingForPerson => {
            shown.error = true;
            shown.text = format!(
                "It could not be stopped now. Call check_request with request_id \"{run}\" to see \
                 how it goes on."
            );
        }
        _ => {}
    }
    Ok(shown)
}

/// The name of the answer to one request about a call. A request sent again after a lost answer
/// has the same one.
fn answer_name(id: &Value, tool: &str, arguments: &Value) -> String {
    digest(&json!([tool, id, arguments]))
}

/// `answer`, unless the connection ended while it was made: then the refusal says why.
async fn open_answer(from: &Caller, answer: Option<Answer>) -> Result<Option<Answer>, Refusal> {
    from.still_open().await?;
    Ok(answer)
}

/// `answer` as the caller reads it. The tool's output stands alone in the first block: it may
/// hold text of strangers, which must not pass for words of the person or of this app.
async fn shown(
    from: &Caller,
    answer: Answer,
    offset: usize,
    renew: Renew,
) -> Result<Said, Refusal> {
    let id = &answer.request_id;
    let mut shown = match (answer.state, answer.result) {
        (State::Running, _) => said(running(id)),
        (State::WaitingForPerson, _) => match &answer.waiting {
            // No link any more: they just answered, and it goes on.
            Some(waiting) => said(
                person::waiting(from, id, waiting, renew)
                    .await?
                    .unwrap_or_else(|| running(id)),
            ),
            None => said(format!(
                "{} When they have, call check_request with request_id \"{id}\".",
                answer.text.unwrap_or_default()
            )),
        },
        (_, Some(part)) if offset > 0 && offset >= part.total => wrong(format!(
            "offset is past the end: the answer has {} characters.",
            part.total
        )),
        (state, Some(part)) => Said {
            text: part.text,
            error: part.is_error || state == State::OutcomeUnknown,
            more: answer.text.into_iter().collect(),
        },
        (_, None) => wrong(answer.text.unwrap_or_default()),
    };
    shown.more.extend(listed(
        "Messages from the person since your last step:",
        &answer.messages,
    ));
    shown
        .more
        .extend(listed("Notices from the app:", &answer.notices));
    Ok(shown)
}

fn running(id: &str) -> String {
    format!("Still running. Call check_request with request_id \"{id}\" to get the result.")
}

/// `messages` as one block under `heading`; none when there are none.
fn listed(heading: &str, messages: &[Message]) -> Option<String> {
    if messages.is_empty() {
        return None;
    }
    let mut text = heading.to_owned();
    for message in messages {
        let _ = write!(text, "\n\n{}", message.text);
        if !message.files.is_empty() {
            let _ = write!(
                text,
                "\n(With files, which stay in the chat in the app: {})",
                message.files.join(", ")
            );
        }
    }
    Some(text)
}

#[cfg(test)]
#[path = "direct_tests.rs"]
mod tests;
