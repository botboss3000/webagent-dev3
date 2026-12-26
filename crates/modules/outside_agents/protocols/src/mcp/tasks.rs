//! A call that is not over yet, told in the way this one request declared: as ordinary text, as a
//! question that carries the link (URL elicitation), or as a task
//! (docs/outside-agents/protocols.md, section 6). Text is the fallback everywhere.
use super::common::{said, wrong, Reply, Said};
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
    /// A question in place of the result.
    Question,
    /// A question in a task.
    Task,
}

/// A visitor's link gives access by itself, and such an address must never go into a question.
fn told(declared: Declared, has_account: bool) -> Told {
    match (declared.url && has_account, declared.tasks) {
        (false, _) => Told::Text,
        (true, false) => Told::Question,
        (true, true) => Told::Task,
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

/// The answer to a call that stands at `stand`, when it is not ordinary text. `answered` is what
/// the client said to the link it had.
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
    match told(declared, person::has_account(from)) {
        Told::Text => Ok(None),
        Told::Task => Ok(Some(made(stand, PERSON))),
        Told::Question => question(from, stand, waiting, answered).await,
    }
}

/// The link as a question, once. Afterwards the client gets text: it must not be asked to open
/// the same link again and again.
async fn question(
    from: &Caller,
    stand: &Stand,
    waiting: &Waiting,
    answered: Option<&Answered>,
) -> Result<Option<Reply>> {
    let id = &stand.id;
    let text = || person::waiting(from, id, waiting, Renew::Expired);
    if let Some(answered) = answered.filter(|answered| answered.asked == waiting.id) {
        if answered.action == Action::Accept {
            return Ok(Some(
                wrong(format!(
                    "The person has not finished yet. Call check_request with request_id \"{id}\" \
                     to get the result. Do not repeat the original call."
                ))
                .into(),
            ));
        }
        return Ok(text().await?.map(|text| {
            wrong(format!(
                "Nobody answered yet, so this stays open.\n{text}\nCall cancel_request with \
                 request_id \"{id}\" to end it."
            ))
            .into()
        }));
    }
    if let Handed::Link { token, .. } = person::handed(from, &waiting.id, Renew::Expired).await? {
        let shown = links::show(from, id, &waiting.id, &named(&token)).await?;
        if shown.fresh {
            return Ok(Some(Reply::Other(json!({"resultType":"input_required",
                "inputRequests":requests(from, shown.number, waiting, &token),
                "requestState":id}))));
        }
    }
    Ok(text().await?.map(|text| wrong(text).into()))
}

/// The name under which a link is remembered.
fn named(token: &str) -> String {
    digest(&json!(["outside-link", token]))
}

fn requests(from: &Caller, number: i64, waiting: &Waiting, token: &str) -> Value {
    json!({links::name(number):{"method":"elicitation/create","params":{"mode":"url",
        "message":waiting.need,"url":person::address(from, token)}}})
}

/// Task `stand` for `tasks/get`; `None` when it ended and its result belongs into it
/// ([`completed`]).
pub(super) async fn view(
    from: &Caller,
    declared: Declared,
    stand: &Stand,
) -> Result<Option<Value>> {
    let id = &stand.id;
    let text = match &stand.waiting {
        Some(waiting) if told(declared, person::has_account(from)) == Told::Text => {
            person::waiting(from, id, waiting, Renew::Expired).await?
        }
        _ => None,
    };
    let ended = links::ended_as_text(from, id).await?;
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
            let link = person::handed(from, &waiting.id, Renew::Expired).await?;
            let Handed::Link { token, .. } = link else {
                return working(PERSON);
            };
            let shown = links::show(from, id, &waiting.id, &named(&token)).await?;
            if shown.answered {
                return working(PERSON);
            }
            let mut task = fields(stand, "input_required", Some(PERSON));
            task["inputRequests"] = requests(from, shown.number, waiting, &token);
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
