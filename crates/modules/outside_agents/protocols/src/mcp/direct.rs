//! "Act as the agent": the agent's own tools as MCP tools, each call run by
//! `webagent_outside_run` (docs/outside-agents/protocols.md, section 5). A client that hangs up
//! cancels nothing here: the same call sent again finds the one it began.
use super::common::{
    check_arguments, hints, request_tools, said, too_many_waiting, unknown_request, wrong, Reply,
    Said,
};
use super::forms;
use super::links::{Action, Answered};
use super::person;
use super::tasks::{self, Progress, Stand, NOT_THIS_CALL};
use super::wire::{Call, Declared};
use crate::caller::{Caller, Refusal};
use crate::ChatPort;
use anyhow::anyhow;
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::time::{Duration, Instant};
use webagent_host_core::{digest, ApiError};
use webagent_outside_agents_host::Renew;
use webagent_outside_run::{
    cancel, follow_call, glance, is_call, start_call, stop_call, wait_call, waits_for, Answer,
    Glance, NotStarted, Reason, Started, State, ToolPort,
};
use webagent_person_requests::messages::{take, unread, Message};

/// The argument that keeps the people of one connection apart. Only this address knows it: the
/// tool, its approval and the stored call never see it.
const CONVERSATION: &str = "_conversation";
const LABEL_CHARS: usize = 64;
/// The tool that shows another chat, and the argument of this address that has it wait for news.
const READ_SESSION: &str = "read_session";
const WAIT: &str = "wait";
/// The most seconds it waits. With the read itself it stays inside `answer_wait_seconds`, of
/// which [`READ_ROOM`] is kept for the read.
const MOST_WAIT: u64 = 40;
const READ_ROOM: u64 = 5;
/// How often it looks for news.
const LOOK: Duration = Duration::from_secs(2);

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

/// The abilities `list`, from [`list`], can show skills of.
pub(super) fn abilities(list: &Value) -> Vec<String> {
    list.as_array()
        .into_iter()
        .flatten()
        .find(|tool| tool["name"] == "list_skills")
        .and_then(|tool| tool["inputSchema"]["properties"]["ability_id"]["enum"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|ability| ability.as_str().map(str::to_owned))
        .collect()
}

/// One offered tool as MCP describes tools.
fn entry(mut tool: Value) -> Value {
    let name = tool["name"].as_str().unwrap_or_default();
    let mut title = name.replace('_', " ");
    if let Some(first) = title.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let mut description = tool["description"].as_str().unwrap_or_default().to_owned();
    if !description.is_empty() && !description.ends_with(['.', '!', '?', ')']) {
        description.push('.');
    }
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
    if name == READ_SESSION {
        schema["properties"][WAIT] = json!({"type":"integer","minimum":1,"maximum":MOST_WAIT,
            "description":"With after: when nothing is new yet, wait up to this many seconds for it"});
    }
    json!({"name":name,"title":title,"description":description,"inputSchema":schema,
        "annotations":hints(reads, !reads, false, true)})
}

/// The answer about a tool that is not offered, whatever the reason.
const UNKNOWN_TOOL: Reply = Reply::Invalid(
    "Unknown tool. If it is in your list, the list is old: refresh it, or ask the person to refresh \
     the tools of this connection in your app's settings.",
);

/// Run the tool that `call` names.
pub(super) async fn call<P: ChatPort, T: ToolPort + 'static>(
    from: &Caller,
    chats: &P,
    tools: &'static T,
    call: &Call,
) -> Result<Reply, Refusal> {
    let (id, arguments) = (&call.id, &call.params["arguments"]);
    Ok(match call.params["name"].as_str().unwrap_or_default() {
        "check_request" => check_request(from, chats, call, arguments).await?,
        // Always text, also for a client with tasks.
        "cancel_request" => cancel_request(from, tools, id, arguments).await?.into(),
        name => use_tool(from, chats, tools, call, name, arguments).await?,
    })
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

/// The seconds a call of `name` wants to wait for news, taken out of `arguments`: the tool itself
/// never waits.
fn take_wait(name: &str, arguments: &mut Value) -> Result<Option<u64>, Said> {
    if name != READ_SESSION {
        return Ok(None);
    }
    match arguments.as_object_mut().and_then(|own| own.remove(WAIT)) {
        None | Some(Value::Null) => Ok(None),
        Some(wait) => wait
            .as_u64()
            .filter(|wait| (1..=MOST_WAIT).contains(wait))
            .map(Some)
            .ok_or_else(|| {
                wrong(format!(
                    "{WAIT} must be a whole number from 1 to {MOST_WAIT}."
                ))
            }),
    }
}

/// Wait up to `seconds` until the chat that `arguments` name has left the position they name.
/// `Some` says that nothing happened, and no call starts for it: the chat of this connection is
/// not filled with looks that found nothing. It comes early when the person wrote to the outside
/// agent, and brings that, or when the app stops; `request` is the id of the request, for one sent again. `None` leaves
/// the answer to the call, with every check of its own, also when there was nothing to wait for.
async fn wait_for_news<T: ToolPort>(
    from: &Caller,
    tools: &T,
    label: &str,
    arguments: &Value,
    seconds: u64,
    request: &Value,
) -> Result<Option<Said>, Refusal> {
    let (Some(target), Some(after)) = (
        arguments["session_id"].as_str(),
        arguments["after"].as_str(),
    ) else {
        return Ok(None);
    };
    if ["from", "to", "all"]
        .iter()
        .any(|range| !arguments[range].is_null())
    {
        return Ok(None);
    }
    let (app, connection) = (&from.app, &from.connection);
    let until = Instant::now() + Duration::from_secs(seconds);
    let chat = tools.chat(app, connection, label).await;
    let Some(chat) = chat.map_err(Refusal::Failed)? else {
        return Ok(None);
    };
    if chat == target || !reads_freely(from, tools, &chat).await? {
        return Ok(None);
    }
    while tools
        .position(app, connection, &chat, target)
        .await
        .as_deref()
        == Some(after)
    {
        let left = until.saturating_duration_since(Instant::now());
        let wrote = unread(&from.app.store, &chat).await;
        let wrote = !wrote.map_err(|e| Refusal::Failed(e.into()))?.is_empty();
        // An app that stops waits for its open requests, so this one ends at once.
        let over = left.is_zero() || app.stop.is_cancelled();
        if over || wrote {
            // The tool may have been switched off meanwhile.
            if !reads_freely(from, tools, &chat).await? {
                return Ok(None);
            }
            // In the form of the tool's own answer.
            let nothing = json!({"status":"success",
                "output":{"position":after,"nothing_new":true,"turns":[]}});
            let answer = digest(&json!(["wait", chat, target, after, request]));
            from.still_open().await?;
            let brought = take(&from.app.store, &chat, &answer).await;
            let brought = brought.map_err(|e| Refusal::Failed(e.into()))?;
            // A message that was taken back since brings nothing, and the wait goes on.
            if over || !brought.is_empty() {
                let (notices, messages): (Vec<_>, Vec<_>) =
                    brought.into_iter().partition(|message| message.notice);
                let nothing = said(nothing.to_string());
                return Ok(Some(with_messages(nothing, messages, &notices)));
            }
        }
        tokio::select! {
            () = app.stop.cancelled() => {}
            () = tokio::time::sleep(left.min(LOOK)) => {}
        }
        from.still_open().await?;
    }
    Ok(None)
}

/// Whether [`READ_SESSION`] is offered in `chat` and runs without asking the person.
async fn reads_freely<T: ToolPort>(from: &Caller, tools: &T, chat: &str) -> Result<bool, Refusal> {
    let offered = tools.offered(&from.app, &from.connection, Some(chat)).await;
    let mut offered = offered.map_err(Refusal::Failed)?.into_iter();
    Ok(offered.any(|tool| tool["name"] == READ_SESSION && tool["asks_person"] != true))
}

async fn use_tool<P: ChatPort, T: ToolPort + 'static>(
    from: &Caller,
    chats: &P,
    tools: &'static T,
    call: &Call,
    name: &str,
    arguments: &Value,
) -> Result<Reply, Refusal> {
    let again = match tasks::again(call) {
        Ok(again) => again,
        Err(text) => return Ok(Reply::Invalid(text)),
    };
    let (label, mut arguments) = match split(arguments) {
        Ok(split) => split,
        Err(refused) => return Ok(refused.into()),
    };
    let news = match take_wait(name, &mut arguments) {
        Ok(news) => news,
        Err(refused) => return Ok(refused.into()),
    };
    if let Some((run, responses)) = again {
        let (app, connection) = (&from.app, &from.connection);
        let chat = tools.chat(app, connection, &label).await;
        let own = match chat.map_err(Refusal::Failed)? {
            Some(chat) => is_call(app, connection, run, &chat, name, &arguments)
                .await
                .map_err(Refusal::Failed)?,
            None => false,
        };
        if !own {
            return Ok(Reply::Invalid(NOT_THIS_CALL));
        }
        // Nothing starts here, so it counts only as a request.
        let answered = forms::answer(from, chats, run, responses).await?;
        let Some(_slot) = from.slot() else {
            return Ok(too_many_waiting().into());
        };
        let wait = tasks::wait(call.declared, from.settings.answer_wait_seconds);
        return reply(from, call.declared, run, wait, answered.as_ref(), None).await;
    }
    if let Err(wait) = from.admit_call().await {
        return Ok(wrong(format!("Too many calls. Wait {wait} seconds.")).into());
    }
    let Some(_slot) = from.slot() else {
        return Ok(too_many_waiting().into());
    };
    let begun = Instant::now();
    // Asked again with the call; here it keeps a stopped client from making a chat.
    if let Some(request) = held(from).await? {
        return Ok(stopped(from, &request).await?.into());
    }
    let mut most = tasks::wait(call.declared, from.settings.answer_wait_seconds);
    let mut place = Duration::MAX;
    if let Some(news) = news {
        // One answer with the news, also for a client that would take a task.
        most = from.settings.answer_wait_seconds.into();
        let news = news.min(most.saturating_sub(READ_ROOM));
        if let Some(nothing) =
            wait_for_news(from, tools, &label, &arguments, news, &call.id).await?
        {
            return Ok(nothing.into());
        }
        // What is left of this answer's time also bounds the wait for a place among the runs.
        place = Duration::from_secs(most).saturating_sub(begun.elapsed());
    }
    let started = match start(from, tools, label, name.to_owned(), arguments, place).await? {
        Ok(started) => started,
        Err(ApiError(status, text)) if status.as_u16() < 500 || status.as_u16() == 507 => {
            from.still_open().await?;
            return Ok(wrong(text).into());
        }
        Err(error) => return Err(Refusal::Failed(error)),
    };
    let started = match started {
        None => return Ok(UNKNOWN_TOOL),
        Some(Started::NotStarted(refusal)) => return not_started(from, refusal).await,
        Some(Started::Call(started)) => started,
    };
    // Waiting for a place among the runs counts too: clients give up after a minute.
    let wait = most.saturating_sub(begun.elapsed().as_secs());
    let notice = started.repeated.then(|| {
        let notice = started.notice;
        notice.unwrap_or_else(|| "Not run again; this is the earlier result.".to_owned())
    });
    reply(from, call.declared, &started.run_id, wait, None, notice).await
}

/// Call `run` once there is something to tell, or as it is after `wait` seconds, in the way the
/// client declared. `answered` is what the client said to the question it had; `notice` goes with
/// the result of a call that ran before.
async fn reply(
    from: &Caller,
    declared: Declared,
    run: &str,
    wait: u64,
    answered: Option<&Answered>,
    notice: Option<String>,
) -> Result<Reply, Refusal> {
    let known = answered
        .filter(|answered| answered.action == Action::Accept)
        .map(|answered| answered.asked.as_str());
    // Only a look: the person's messages leave with the text, not with a task or a question.
    let seen = glance(&from.app, &from.connection, run, wait, known)
        .await
        .map_err(Refusal::Failed)?;
    from.still_open().await?;
    let Some(seen) = seen else {
        return Ok(unknown_request().into());
    };
    if let Some(reply) = tasks::instead(from, declared, &standing(seen), answered).await? {
        return Ok(reply);
    }
    Ok(outcome(from, run, notice).await?.into())
}

/// Call `run` as text, as it stands now.
pub(super) async fn outcome(
    from: &Caller,
    run: &str,
    notice: Option<String>,
) -> Result<Said, Refusal> {
    // Read again, it brings the same messages of the person again.
    let name = digest(&json!(["call", run]));
    let answer = wait_call(&from.app, &from.connection, run, 0, 0, &name)
        .await
        .map_err(Refusal::Failed)?;
    let Some(answer) = open_answer(from, answer).await? else {
        return Ok(unknown_request());
    };
    let ended = matches!(answer.state, State::Finished | State::OutcomeUnknown);
    let mut shown = shown(from, answer, 0, Renew::Expired).await?;
    if let Some(notice) = notice.filter(|_| ended) {
        shown.more.insert(0, notice);
    }
    Ok(shown)
}

fn standing(seen: Glance) -> Stand {
    Stand {
        id: seen.request_id,
        progress: match seen.state {
            State::Running | State::WaitingForPerson => Progress::Open,
            State::NotRun if seen.cancelled => Progress::Cancelled,
            _ => Progress::Ended,
        },
        waiting: seen.waiting,
        created_at: seen.created_at.saturating_mul(1000),
        changed_at: seen.changed_at.saturating_mul(1000),
    }
}

/// Where call `run` stands, for its task; `None` for an id this line does not have.
pub(super) async fn stand(from: &Caller, run: &str) -> Result<Option<Stand>, Refusal> {
    let seen = glance(&from.app, &from.connection, run, 0, None).await;
    Ok(seen.map_err(Refusal::Failed)?.map(standing))
}

/// Stop call `run`, if it can be stopped; false for an id this line does not have.
pub(super) async fn stop<T: ToolPort>(
    from: &Caller,
    tools: &T,
    run: &str,
) -> Result<bool, Refusal> {
    let known = stop_call(&from.app, tools, &from.connection, run).await;
    from.wake().await;
    known.map_err(Refusal::Failed)
}

/// Start the call in a task of its own: a client that hangs up meanwhile must not leave half a
/// chat or half a call behind. `Ok(None)` when the tool is not offered.
async fn start<T: ToolPort + 'static>(
    from: &Caller,
    tools: &'static T,
    label: String,
    name: String,
    arguments: Value,
    place: Duration,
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
        start_call(app, tools, connection, &chat, &name, &arguments, place)
            .await
            .map(Some)
    })
    .await
    .map_err(|_| anyhow!("The task that starts a direct call ended early"))
}

async fn not_started(from: &Caller, refusal: NotStarted) -> Result<Reply, Refusal> {
    match refusal.reason {
        Reason::UnknownTool => return Ok(UNKNOWN_TOOL),
        Reason::AccessEnded => from.still_open().await?,
        Reason::StoppedByPerson => {
            if let Some(request) = held(from).await? {
                return Ok(stopped(from, &request).await?.into());
            }
        }
        _ => {}
    }
    let mut text = refusal.text;
    if let Some(wait) = refusal.retry_after {
        let _ = write!(text, " Try again in {wait} seconds.");
    }
    Ok(wrong(text).into())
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

/// Text, or a form the call came to after its first answer, for a client that shows forms.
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
    let Some(run) = arguments["request_id"].as_str() else {
        return Ok(unknown_request().into());
    };
    let answered = match tasks::again(call) {
        Ok(Some((id, responses))) if id == run => {
            forms::answer(from, chats, run, responses).await?
        }
        Ok(Some(_)) => return Ok(Reply::Invalid(NOT_THIS_CALL)),
        Ok(None) => None,
        Err(text) => return Ok(Reply::Invalid(text)),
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
        return Ok(too_many_waiting().into());
    };
    let _following = match known {
        Some(known) => person::follow(from, known).await?,
        None => None,
    };
    let wait = from.settings.answer_wait_seconds.into();
    if !asked {
        // Only a look: the person's messages leave with the text, not with a form.
        let seen = glance(app, connection, run, wait, known).await;
        if let Some(seen) = seen.map_err(Refusal::Failed)? {
            from.still_open().await?;
            let stand = standing(seen);
            if let Some(reply) = tasks::form(from, call.declared, &stand, answered.as_ref()).await?
            {
                return Ok(reply);
            }
        }
    }
    let name = answer_name(&call.id, "check_request", arguments);
    let answer = follow_call(app, connection, run, 0, offset, &name, known)
        .await
        .map_err(Refusal::Failed)?;
    let renew = if asked { Renew::Asked } else { Renew::Expired };
    Ok(match open_answer(from, answer).await? {
        Some(answer) => shown(from, answer, offset, renew).await?.into(),
        None => unknown_request().into(),
    })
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
    let shown = match (answer.state, answer.result) {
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
    Ok(with_messages(shown, answer.messages, &answer.notices))
}

/// `shown` with what the person wrote and the app's own notices, each in a block of its own.
fn with_messages(mut shown: Said, messages: Vec<Message>, notices: &[Message]) -> Said {
    let (filled, typed): (Vec<_>, Vec<_>) =
        messages.into_iter().partition(|message| message.through);
    shown.more.extend(listed(
        "What the person filled in in the form you showed them:",
        &filled,
    ));
    shown.more.extend(listed(
        "Messages from the person since your last step:",
        &typed,
    ));
    shown.more.extend(listed("Notices from the app:", notices));
    shown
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
