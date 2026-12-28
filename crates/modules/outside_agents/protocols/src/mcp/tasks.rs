//! A call that is not over yet, told in the way this one request declared: as ordinary text, as a
//! question that is the form itself or carries the link (elicitation), or as a task
//! (docs/outside-agents/protocols.md, section 6). Text is the fallback everywhere.
use super::common::{said, wrong, Reply, Said};
use super::forms;
use super::links::{self, Action, Answered};
use super::person;
use super::wire::{Call, Declared, Form};
use crate::caller::Caller;
use anyhow::Result;
use chrono::{DateTime, SecondsFormat};
use serde_json::{json, Value};
use webagent_host_core::digest;
use webagent_outside_agents_host::{Handed, Renew};
use webagent_person_requests::requests::Waiting;

/// Seconds after which a call becomes a task: a quick answer still arrives directly.
const WAIT: u32 = 10;
/// How often a client should look at a task, in milliseconds.
const POLL_MS: u32 = 5000;
const WORKING: &str = "Still working.";
const PERSON: &str = "Waiting for the person in the app.";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Progress {
    Open,
    /// It has a result, which may be an error.
    Ended,
    Cancelled,
}

/// Where a request stands, the same for an ask and a direct call. Times are Unix milliseconds.
#[derive(Clone, Debug)]
pub(super) struct Stand {
    pub id: String,
    pub progress: Progress,
    /// What the person has to do first.
    pub waiting: Option<Waiting>,
    pub created_at: i64,
    pub changed_at: i64,
}

/// How a client hears that its person has to act.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Told {
    Text,
    Question,
}

/// A visitor's link gives access by itself, and such an address must never go into a question.
/// A `form` that the client can show carries no link, so anyone may have it.
fn told(declared: Declared, has_account: bool, form: bool) -> Told {
    if form || (declared.url && has_account) {
        Told::Question
    } else {
        Told::Text
    }
}

/// Seconds a call that starts work waits for its answer, of the `most` the settings allow.
pub(super) fn wait(declared: Declared, most: u32) -> u64 {
    u64::from(if declared.tasks { most.min(WAIT) } else { most })
}

/// The request that `call` goes on with, and the client's answers to what it was shown. `None`
/// for a call of its own.
pub(super) fn again(call: &Call) -> Result<Option<(&str, &Value)>, &'static str> {
    if call.form == Form::Older {
        return Ok(None);
    }
    match (&call.params["requestState"], &call.params["inputResponses"]) {
        (Value::Null, Value::Null) => Ok(None),
        (Value::String(id), responses @ (Value::Null | Value::Object(_))) => {
            Ok(Some((id.as_str(), responses)))
        }
        // An answer without its state would start the work a second time.
        _ => Err("inputResponses must be an object and come with the requestState"),
    }
}

/// What a client gets that sends a `requestState` with a call it does not belong to. The same
/// for a state of somebody else and one never made.
pub(super) const NOT_THIS_CALL: &str = "requestState does not belong to this call";

/// The form to show for `waiting`, when this client can.
async fn form_for(
    from: &Caller,
    declared: Declared,
    id: &str,
    waiting: &Waiting,
) -> Result<Option<Value>> {
    if !declared.form {
        return Ok(None);
    }
    forms::askable(from, id, waiting).await
}

/// The answer to a call that stands at `stand`, when it is not ordinary text. `answered` is what
/// the client said to the question it had. The call itself asks, also for a client with tasks: a
/// question in a task reaches the person only when the model brings it up again.
pub(super) async fn instead(
    from: &Caller,
    declared: Declared,
    stand: &Stand,
    answered: Option<&Answered>,
) -> Result<Option<Reply>> {
    if stand.progress != Progress::Open {
        return Ok(None);
    }
    let Some(waiting) = &stand.waiting else {
        return Ok(declared.tasks.then(|| made(stand, WORKING)));
    };
    let form = form_for(from, declared, &stand.id, waiting).await?;
    let told = told(declared, person::has_account(from), form.is_some());
    if let Some(answered) = answered.filter(|answered| answered.asked == waiting.id) {
        // They have the page open. A task brings the result by itself once they are done.
        if answered.action == Action::Accept && declared.tasks {
            return Ok(Some(made(stand, PERSON)));
        }
        return unfinished(from, stand, waiting, answered).await;
    }
    match (told, form) {
        (Told::Text, _) => Ok(None),
        (_, Some(form)) => Ok(match show_form(from, stand, waiting, &form).await? {
            None => with_link(from, stand, waiting).await?,
            shown => shown,
        }),
        (_, None) => question(from, stand, waiting).await,
    }
}

/// The form for a caller that only asks how its work stands: the work may come to it after the
/// call that began it was answered. Everything else stays text there. `answered` is what the
/// client said to the form it had.
pub(super) async fn form(
    from: &Caller,
    declared: Declared,
    stand: &Stand,
    answered: Option<&Answered>,
) -> Result<Option<Reply>> {
    let Some(waiting) = &stand.waiting else {
        return Ok(None);
    };
    if let Some(answered) = answered
        .filter(|answered| answered.asked == waiting.id && answered.action != Action::Accept)
    {
        return unfinished(from, stand, waiting, answered).await;
    }
    match form_for(from, declared, &stand.id, waiting).await? {
        Some(form) => show_form(from, stand, waiting, &form).await,
        None => Ok(None),
    }
}

/// `form` as a question: once, and once more when nobody answered it.
async fn show_form(
    from: &Caller,
    stand: &Stand,
    waiting: &Waiting,
    form: &Value,
) -> Result<Option<Reply>> {
    let name = forms::named(&waiting.id);
    let shown = links::show_form(from, &stand.id, (&waiting.id, &name), true).await?;
    Ok(shown
        .fresh
        .then(|| required(stand, asked(shown.number, form))))
}

/// The person is still needed after the client's answer `answered` to the question about it.
async fn unfinished(
    from: &Caller,
    stand: &Stand,
    waiting: &Waiting,
    answered: &Answered,
) -> Result<Option<Reply>> {
    let id = &stand.id;
    if answered.action == Action::Accept {
        return Ok(Some(
            wrong(format!(
                "The person has not finished yet. Call check_request with request_id \"{id}\" \
                 to get the result. Do not repeat the original call."
            ))
            .into(),
        ));
    }
    let why = match &answered.refused {
        Some(text) => format!("The app did not take this answer: {text} It stays open."),
        None => "Nobody answered yet, so this stays open.".to_owned(),
    };
    let text = person::waiting(from, id, waiting, Renew::Expired).await?;
    Ok(text.map(|text| {
        wrong(format!(
            "{why}\n{text}\nCall cancel_request with request_id \"{id}\" to end it."
        ))
        .into()
    }))
}

async fn with_link(from: &Caller, stand: &Stand, waiting: &Waiting) -> Result<Option<Reply>> {
    let text = person::waiting(from, &stand.id, waiting, Renew::Expired).await?;
    Ok(text.map(|text| wrong(text).into()))
}

/// The answer that has the client put `requests` to its person and call again.
fn required(stand: &Stand, requests: Value) -> Reply {
    Reply::Other(
        json!({"resultType":"input_required","inputRequests":requests,
        "requestState":stand.id}),
    )
}

/// The link as a question, once. Afterwards the client gets text: it must not be asked to open
/// the same link again and again.
async fn question(from: &Caller, stand: &Stand, waiting: &Waiting) -> Result<Option<Reply>> {
    if let Handed::Link { token, .. } = person::handed(from, &waiting.id, Renew::Expired).await? {
        let shown = links::show(from, &stand.id, &waiting.id, &named(&token)).await?;
        if shown.fresh {
            let question = url_question(from, waiting, &token);
            return Ok(Some(required(stand, asked(shown.number, &question))));
        }
    }
    with_link(from, stand, waiting).await
}

/// The name under which a link is remembered.
fn named(token: &str) -> String {
    digest(&json!(["outside-link", token]))
}

fn url_question(from: &Caller, waiting: &Waiting, token: &str) -> Value {
    json!({"mode":"url","message":waiting.need,"url":person::address(from, token)})
}

/// Question `number` for the client's person.
fn asked(number: i64, question: &Value) -> Value {
    json!({links::name(number):{"method":"elicitation/create","params":question}})
}

/// Task `stand` for `tasks/get`; `None` when it ended and its result belongs into it
/// ([`completed`]).
pub(super) async fn view(
    from: &Caller,
    declared: Declared,
    stand: &Stand,
) -> Result<Option<Value>> {
    let id = &stand.id;
    let ended = links::ended_as_text(from, id).await?;
    let mut form = None;
    let mut text = None;
    if let Some(waiting) = &stand.waiting {
        let last = links::last(from, id, &waiting.id).await?;
        if !ended {
            form = form_for(from, declared, id, waiting).await?;
        }
        let shows = told(declared, person::has_account(from), form.is_some()) == Told::Question;
        let as_text = match last {
            _ if ended => true,
            // They closed it: the model gets the link and can say so.
            Some(Some(Action::Cancel | Action::Decline)) => true,
            // Open, or answered. One look that declares less must not take the question away.
            Some(_) if !shows => {
                return Ok(Some(fields(stand, "working", Some(PERSON))));
            }
            _ => !shows,
        };
        if as_text {
            text = person::waiting(from, id, waiting, Renew::Expired).await?;
        } else {
            // The client looks at the task by itself, so the page of the person may say so.
            drop(person::follow(from, &waiting.id).await?);
        }
    }
    if let Some(text) = text {
        // Not `input_required`: clients cancel a task whose question they cannot show. Nor
        // `working`: its message need not reach the model, and the link would be lost.
        if !ended {
            links::end_as_text(from, id).await?;
        }
        return Ok(Some(completed(stand, &said(text))));
    }
    if ended {
        // An ended task never changes; the same request goes on under `check_request`.
        return Ok(Some(completed(
            stand,
            &said(format!(
                "The person was asked. Call check_request with request_id \"{id}\" to get the \
                 result. Do not repeat the original call."
            )),
        )));
    }
    let working = |message| Ok(Some(fields(stand, "working", Some(message))));
    match (stand.progress, &stand.waiting) {
        (Progress::Ended, _) => Ok(None),
        (Progress::Cancelled, _) => Ok(Some(fields(stand, "cancelled", None))),
        (Progress::Open, None) => working(WORKING),
        (Progress::Open, Some(waiting)) => {
            let (shown, question) = if let Some(form) = form {
                // The same question on every look, so it keeps its key.
                let name = forms::named(&waiting.id);
                let shown = links::show_form(from, id, (&waiting.id, &name), false).await?;
                (shown, form)
            } else {
                let link = person::handed(from, &waiting.id, Renew::Expired).await?;
                let Handed::Link { token, .. } = link else {
                    return working(PERSON);
                };
                let shown = links::show(from, id, &waiting.id, &named(&token)).await?;
                (shown, url_question(from, waiting, &token))
            };
            if shown.answered {
                return working(PERSON);
            }
            let mut task = fields(stand, "input_required", Some(PERSON));
            task["inputRequests"] = asked(shown.number, &question);
            Ok(Some(task))
        }
    }
}

/// The task a call became. It is stored already: its id is that of the ask or the call.
fn made(stand: &Stand, message: &str) -> Reply {
    let mut task = fields(stand, "working", Some(message));
    task["resultType"] = json!("task");
    Reply::Other(task)
}

pub(super) fn completed(stand: &Stand, result: &Said) -> Value {
    let mut task = fields(stand, "completed", None);
    task["result"] = result.result();
    task
}

/// What every task says of itself. It lives as long as its chat, so it has no time limit.
fn fields(stand: &Stand, status: &str, message: Option<&str>) -> Value {
    let mut task = json!({"taskId":stand.id,"status":status,"createdAt":time(stand.created_at),
        "lastUpdatedAt":time(stand.changed_at),"ttlMs":null,"pollIntervalMs":POLL_MS});
    if let Some(message) = message {
        task["statusMessage"] = json!(message);
    }
    task
}

fn time(millis: i64) -> String {
    DateTime::from_timestamp_millis(millis)
        .unwrap_or_default()
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}

#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
