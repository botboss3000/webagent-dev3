//! Where a direct call stands, its result in parts, and its end on request.
use crate::repeat::call_key;
use crate::{seconds, ToolPort};
use serde_json::Value;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;
use webagent_access::outside_access::Settings;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_app_state::App;
use webagent_engine::runtime::failure::public_error;
use webagent_host_core::{key, ApiError, StoreCore};
use webagent_outside_agents::{Connection, Standing};
use webagent_outside_agents_host_storage::still_open;
use webagent_person_requests::messages::{take, Message};
use webagent_person_requests::requests::{cancel_waiting, form_row, task_view, TaskView, Waiting};
use webagent_person_requests::{close_panel, Outcome};

/// How often a waiting call looks, at first and once most calls would be over.
const LOOK: Duration = Duration::from_millis(200);
const LOOK_LATER: Duration = Duration::from_millis(500);
const LATER: Duration = Duration::from_secs(5);
/// How often one that waits for the person looks whether they answered.
const LOOK_PERSON: Duration = Duration::from_secs(1);
/// How often a waiting call asks whether its connection is still open.
const CHECK: Duration = Duration::from_secs(3);
/// How long a cancel waits for the end it asked for.
const CANCEL_WAIT: u64 = 5;

/// Where a direct call stands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Running,
    /// The person has to do something in the app first.
    WaitingForPerson,
    /// It has a result, which may be an error of the tool.
    Finished,
    /// It ended before its tool ran.
    NotRun,
    /// It stopped while its tool ran, or the tool could not tell.
    OutcomeUnknown,
}

impl State {
    /// The name in the interface for outside agents.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::WaitingForPerson => "waiting_for_person",
            Self::Finished => "finished",
            Self::NotRun => "not_run",
            Self::OutcomeUnknown => "outcome_unknown",
        }
    }
}

/// The answer to one request about a direct call.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// The id for `check_request` and `cancel_request`.
    pub request_id: String,
    pub tool: String,
    pub state: State,
    /// What this app says about the state; none next to an ordinary result.
    pub text: Option<String>,
    pub result: Option<Part>,
    /// What the person has to do.
    pub waiting: Option<Waiting>,
    /// What the person wrote in the chat since the last answer.
    pub messages: Vec<Message>,
    /// Notices of this app, which are never the person's words.
    pub notices: Vec<Message>,
}

/// Where a call stands, without its result and without the person's messages, which stay unread.
#[derive(Clone, Debug, PartialEq)]
pub struct Glance {
    pub request_id: String,
    pub state: State,
    /// It ended before its tool ran, or before the person answered, because somebody cancelled it.
    pub cancelled: bool,
    pub waiting: Option<Waiting>,
    /// In Unix seconds, like `changed_at`.
    pub created_at: i64,
    pub changed_at: i64,
}

/// One part of a result. Positions count characters.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Part {
    pub text: String,
    pub is_error: bool,
    pub offset: usize,
    /// Where the next part begins; none after the last one.
    pub next_offset: Option<usize>,
    pub total: usize,
}

/// A run as an outside agent may see it.
pub(crate) struct Seen {
    pub run: Value,
    pub state: State,
    text: Option<String>,
    /// Somebody cancelled it before it was done.
    cancelled: bool,
    /// The whole result, and whether it is an error.
    result: Option<(String, bool)>,
    waiting: Option<Waiting>,
}

/// The time now, in milliseconds.
pub(crate) fn millis() -> u64 {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH);
    elapsed.map_or(0, |elapsed| {
        u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
    })
}

/// Wait at most `seconds` for call `run_id` of `from` and say where it stands, with its result
/// from character `offset` on. `answer` names the request answered here: asked again under the
/// same name, the person's messages come with it again. None for an id that is not a call of
/// this outside agent, whatever it is, and once the connection closed during the wait: nothing,
/// not even a message of the person, is handed out then.
pub async fn wait_call(
    app: &App,
    from: &Connection,
    run_id: &str,
    seconds: u64,
    offset: usize,
    answer: &str,
) -> Result<Option<Answer>, ApiError> {
    follow_call(app, from, run_id, seconds, offset, answer, None).await
}

/// What the person has to do before call `run_id` of `from` can go on.
pub async fn waits_for(
    app: &App,
    from: &Connection,
    run_id: &str,
) -> Result<Option<Waiting>, ApiError> {
    if !own_call(app, from, run_id).await? {
        return Ok(None);
    }
    let seen = look(&app.store, run_id).await?;
    Ok(seen.and_then(|seen| seen.waiting))
}

/// Wait like [`follow_call`], but hand nothing over.
pub async fn glance(
    app: &App,
    from: &Connection,
    run_id: &str,
    seconds: u64,
    known: Option<&str>,
) -> Result<Option<Glance>, ApiError> {
    if !own_call(app, from, run_id).await? {
        return Ok(None);
    }
    let seen = settled(app, from, run_id, seconds, known).await?;
    Ok(seen.map(|seen| Glance {
        request_id: run_id.to_owned(),
        state: seen.state,
        cancelled: seen.cancelled,
        waiting: seen.waiting,
        created_at: seen.run["created_at"].as_i64().unwrap_or_default(),
        changed_at: seen.run["updated_at"].as_i64().unwrap_or_default(),
    }))
}

/// Whether call `run_id` of `from` is the one that `tool` with `args` made in chat `chat`.
pub async fn is_call(
    app: &App,
    from: &Connection,
    run_id: &str,
    chat: &str,
    tool: &str,
    args: &Value,
) -> Result<bool, ApiError> {
    if !own_call(app, from, run_id).await? {
        return Ok(false);
    }
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT connection_id,call_key FROM outside_calls WHERE run_id=? AND session_id=?",
    )
    .bind(run_id)
    .bind(chat)
    .fetch_optional(&app.store.pool)
    .await
    .map_err(anyhow::Error::from)?;
    // The connection may have been renewed since; the key names the one that called.
    Ok(row.is_some_and(|(connection, key)| call_key(&connection, chat, tool, args) == key))
}

/// [`wait_call`] for a caller that knows of request `known` to the person: it goes on waiting
/// while only that one stands in the way.
pub async fn follow_call(
    app: &App,
    from: &Connection,
    run_id: &str,
    seconds: u64,
    offset: usize,
    answer: &str,
    known: Option<&str>,
) -> Result<Option<Answer>, ApiError> {
    if !own_call(app, from, run_id).await? {
        return Ok(None);
    }
    let store = &app.store;
    let settings = Settings::live(&store.read_access_policy()?);
    let Some(seen) = settled(app, from, run_id, seconds, known).await? else {
        return Ok(None);
    };
    let chat = seen.run["session_id"].as_str().unwrap_or_default();
    let (notices, messages) = take(store, chat, answer)
        .await?
        .into_iter()
        .partition(|message| message.notice);
    if !matches!(seen.state, State::Running | State::WaitingForPerson) {
        handed_over(store, run_id, &seen).await?;
    }
    let most = settings.result_max_chars as usize;
    Ok(Some(Answer {
        request_id: run_id.to_owned(),
        tool: tool(&seen.run).to_owned(),
        state: seen.state,
        text: seen.text,
        result: seen
            .result
            .map(|(text, is_error)| part(&text, is_error, run_id, offset, most)),
        waiting: seen.waiting,
        messages,
        notices,
    }))
}

/// Stop call `run_id` of `from`, unless it has ended, and say how it stands then. None as in
/// [`wait_call`].
pub async fn cancel<P: ToolPort>(
    app: &App,
    tools: &P,
    from: &Connection,
    run_id: &str,
    answer: &str,
) -> Result<Option<Answer>, ApiError> {
    if !stop_call(app, tools, from, run_id).await? {
        return Ok(None);
    }
    wait_call(app, from, run_id, CANCEL_WAIT, 0, answer).await
}

/// Ask for the end of call `run_id` of `from`, unless it has ended. False for an id that is not
/// a call of this outside agent.
pub async fn stop_call<P: ToolPort>(
    app: &App,
    tools: &P,
    from: &Connection,
    run_id: &str,
) -> Result<bool, ApiError> {
    if !own_call(app, from, run_id).await? {
        return Ok(false);
    }
    let Some(seen) = look(&app.store, run_id).await? else {
        return Ok(false);
    };
    if matches!(seen.state, State::Running | State::WaitingForPerson) {
        let chat = seen.run["session_id"].as_str().unwrap_or_default();
        if !has_ended(&seen.run) {
            let request = format!("outside-cancel-{run_id}");
            tools.stop_run(app, chat, run_id, &request).await?;
        }
        // A tool that asked the person has ended by then; its request must not stay open.
        let run = app.store.run_fields(&key("run", run_id)).await?;
        if run.is_some_and(|run| has_ended(&run)) {
            take_back(app, chat, run_id).await?;
        }
    }
    Ok(true)
}

/// Take back what run `run_id` of chat `chat` still asks the person for, and close it on their
/// screen. True when something waited.
pub async fn take_back(app: &App, chat: &str, run_id: &str) -> anyhow::Result<bool> {
    let store = &app.store;
    let asked = cancel_waiting(store, run_id).await?;
    if asked.is_empty() {
        return Ok(false);
    }
    for id in &asked {
        close_panel(store, chat, id, &Outcome::Closed).await?;
    }
    for card in store.base_chat_components(chat).await? {
        let id = card["component"]["id"].as_str().unwrap_or_default();
        let revision = card["revision"].as_u64().unwrap_or_default();
        if asked.contains(&form_row(chat, id, revision)) {
            let note = "The outside agent took this question back.";
            store
                .base_component_settle(chat, id, &Value::Null, note)
                .await?;
        }
    }
    Ok(true)
}

fn has_ended(run: &Value) -> bool {
    matches!(
        run["status"].as_str(),
        Some("completed" | "cancelled" | "failed")
    )
}

/// Whether run `run_id` is a direct call of `from`'s line in a chat that is shown. A renewed
/// connection has the same line and finds the calls of the one before.
async fn own_call(app: &App, from: &Connection, run_id: &str) -> anyhow::Result<bool> {
    let store = &app.store;
    let Some(run) = store.get(&key("run", run_id)).await? else {
        return Ok(false);
    };
    let outside = &run["outside"];
    let own = store.current_user_id() == from.user_id
        && run["requester_user_id"] == from.user_id.as_str()
        && outside["kind"] == "call"
        && outside["line_id"] == from.line_id.as_str();
    if !own {
        return Ok(false);
    }
    let chat = run["session_id"].as_str().unwrap_or_default();
    let session = store.get(&key("session", chat)).await?;
    Ok(session.is_some_and(|session| {
        session["status"] != "deleted" && !webagent_storage::revisions::unlisted(&session)
    }))
}

/// The call once there is something to tell, or as it is after `seconds` and when the app stops.
/// None when it, or the connection, went meanwhile.
async fn settled(
    app: &App,
    from: &Connection,
    run_id: &str,
    seconds: u64,
    known: Option<&str>,
) -> anyhow::Result<Option<Seen>> {
    let store = &app.store;
    let begun = Instant::now();
    let deadline = begun + Duration::from_secs(seconds);
    let mut checked = begun;
    let mut waited = false;
    loop {
        let status: Option<String> = sqlx::query_scalar("SELECT status FROM run_index WHERE id=?")
            .bind(run_id)
            .fetch_optional(&store.pool)
            .await?;
        let runs = matches!(
            status.as_deref(),
            Some("queued" | "running" | "waiting_external" | "waiting_gate")
        );
        let over = Instant::now() >= deadline || app.stop.is_cancelled();
        let mut on_person = false;
        // Nothing is decrypted while the index says that it still runs.
        if !runs || over {
            let Some(seen) = look(store, run_id).await? else {
                return Ok(None);
            };
            on_person = known.is_some()
                && seen.waiting.as_ref().map(|waiting| waiting.id.as_str()) == known;
            if over || !(on_person || seen.state == State::Running) {
                // What it did meanwhile leaves only through an open connection.
                return Ok(if !waited || open(app, from).await? {
                    Some(seen)
                } else {
                    None
                });
            }
        }
        if checked.elapsed() >= CHECK {
            if !open(app, from).await? {
                return Ok(None);
            }
            checked = Instant::now();
        }
        let pause = if on_person {
            LOOK_PERSON
        } else if begun.elapsed() < LATER {
            LOOK
        } else {
            LOOK_LATER
        };
        waited = true;
        tokio::select! {
            () = app.stop.cancelled() => {}
            () = tokio::time::sleep(pause) => {}
        }
    }
}

async fn open(app: &App, from: &Connection) -> anyhow::Result<bool> {
    let standing = still_open(&app.store, &from.id, seconds()).await?;
    Ok(matches!(standing, Standing::Open(_)))
}

/// Where direct run `run_id` stands now; none when there is no such run.
pub(crate) async fn look(store: &StoreCore, run_id: &str) -> anyhow::Result<Option<Seen>> {
    let Some(view) = task_view(store, run_id).await? else {
        return Ok(None);
    };
    let (run, outcome) = match view {
        TaskView::Finished { run, outcome } => (run, outcome),
        // Nobody can resume a direct call, so a stopped one is over.
        TaskView::Stopped { run } => (run, None),
        TaskView::NeedsPerson(waiting) => {
            let Some(run) = store.get(&key("run", run_id)).await? else {
                return Ok(None);
            };
            return Ok(Some(Seen {
                run,
                state: State::WaitingForPerson,
                text: None,
                cancelled: false,
                result: None,
                waiting: Some(waiting),
            }));
        }
        TaskView::Working => {
            let Some(run) = store.get(&key("run", run_id)).await? else {
                return Ok(None);
            };
            match run["status"].as_str() {
                // Its outcome is not known, and nobody will go on with it.
                Some("recovery") => (run, None),
                Some("waiting_approval") => return Ok(Some(unfinished(run, true))),
                _ => return Ok(Some(unfinished(run, false))),
            }
        }
    };
    let call_id = run["calls"][0]["call_id"].as_str().unwrap_or_default();
    let output = output(store, run_id, call_id).await?;
    Ok(Some(ended(run, output, outcome.as_ref())))
}

fn unfinished(run: Value, waits: bool) -> Seen {
    Seen {
        run,
        state: if waits {
            State::WaitingForPerson
        } else {
            State::Running
        },
        text: Some(
            if waits {
                "The person has to decide this in the app first."
            } else {
                "Still running. Call check_request with this id."
            }
            .to_owned(),
        ),
        cancelled: false,
        result: None,
        waiting: None,
    }
}

/// The stored result of the call, as the agent's own model would read it.
async fn output(store: &StoreCore, run_id: &str, call_id: &str) -> anyhow::Result<Option<String>> {
    let row: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT item FROM interactions WHERE run_id=? AND step=?")
            .bind(run_id)
            .bind(format!("tool:{call_id}"))
            .fetch_optional(&store.pool)
            .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let item = store.unseal(&row)?;
    Ok(Some(match &item["output"] {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }))
}

/// A run that is over. A stored result counts before everything else: the tool ran, however
/// the run ended afterwards. `outcome` is how the person settled what the call had asked for.
fn ended(run: Value, output: Option<String>, outcome: Option<&Value>) -> Seen {
    // It asked the person, and that question was taken back: its result only says that it asked.
    if let Some(outcome) = outcome.filter(|outcome| outcome["cancelled"] == true) {
        return Seen {
            text: outcome["text"].as_str().map(str::to_owned),
            run,
            state: State::NotRun,
            cancelled: true,
            result: None,
            waiting: None,
        };
    }
    let (state, text, result) = match output {
        Some(output) => {
            let value: Value = serde_json::from_str(&output).unwrap_or_default();
            let state = if value["uncertain"] == true {
                State::OutcomeUnknown
            } else {
                State::Finished
            };
            let text = if state == State::OutcomeUnknown {
                Some(UNKNOWN.to_owned())
            } else {
                (run["status"] == "cancelled")
                    .then(|| "It had already finished when the cancel arrived.".to_owned())
            };
            let settled = outcome.and_then(|outcome| outcome["text"].as_str());
            let is_error = settled.is_none()
                && matches!(
                    value["status"].as_str(),
                    Some(
                        "denied"
                            | "rejected"
                            | "error"
                            | "failed"
                            | "held"
                            | "timeout"
                            | "cancelled"
                    )
                );
            let shown = settled.map_or(output, str::to_owned);
            (state, text, Some((shown, is_error)))
        }
        None if effect_unknown(&run) => (State::OutcomeUnknown, Some(UNKNOWN.to_owned()), None),
        None => (State::NotRun, Some(why_not_run(&run)), None),
    };
    Seen {
        cancelled: state == State::NotRun && run["status"] == "cancelled",
        run,
        state,
        text,
        result,
        waiting: None,
    }
}

const UNKNOWN: &str = "It may have taken effect. Check before sending it again.";

/// Whether the tool may have done something although no result is stored.
fn effect_unknown(run: &Value) -> bool {
    let begun = |state: &Value, pending: &Value| {
        matches!(state.as_str(), Some("executing" | "uncertain"))
            && !webagent_native_catalog::is_read(pending["name"].as_str().unwrap_or_default())
    };
    let mut batch = run["batch"].as_array().into_iter().flatten();
    run["status"] == "recovery"
        || run["uncertain"] == true
        // A build goes on without the run that waited for it.
        || run["pending"]["external_job"].is_object()
        || begun(&run["pending"]["state"], &run["pending"])
        || batch.any(|item| begun(&item["state"], &item["pending"]))
}

fn why_not_run(run: &Value) -> String {
    let reason = run["error"].as_str().map(public_error);
    match (run["status"].as_str(), reason) {
        // An earlier version of the app, which knows no such calls, ended it.
        (Some("completed"), _) => "The app was changed before this ran. Send it again.".to_owned(),
        (_, Some(reason)) if !reason.is_empty() => format!("It did not run: {reason}"),
        _ => "It was cancelled before it ran.".to_owned(),
    }
}

/// Characters `offset` and after of `text`, at most `most` of them.
fn part(text: &str, is_error: bool, id: &str, offset: usize, most: usize) -> Part {
    let total = text.chars().count();
    let offset = offset.min(total);
    let end = total.min(offset + most.max(1));
    let next_offset = (end < total).then_some(end);
    let mut shown: String = text.chars().skip(offset).take(end - offset).collect();
    if let Some(next) = next_offset {
        let most = most.max(1);
        let number = offset / most + 1;
        let count = number + (total - end).div_ceil(most);
        shown = format!(
            "Part {number} of {count}. Call check_request with request_id \"{id}\" and offset \
             {next} for the next part.\n{shown}"
        );
    }
    Part {
        text: shown,
        is_error,
        offset,
        next_offset,
        total,
    }
}

fn tool(run: &Value) -> &str {
    run["calls"][0]["name"].as_str().unwrap_or_default()
}

/// Note that the outside agent gets the end of the call now, and the first time how long the
/// call took.
async fn handed_over(store: &StoreCore, run_id: &str, seen: &Seen) -> anyhow::Result<()> {
    let noted = sqlx::query(
        "UPDATE outside_calls SET handed_over_at=? WHERE run_id=? AND handed_over_at IS NULL",
    )
    .bind(seconds())
    .bind(run_id)
    .execute(&store.pool)
    .await?;
    if noted.rows_affected() == 1 {
        let started = seen.run["outside"]["started_ms"].as_u64();
        let elapsed_ms = started.map_or(0, |started| millis().saturating_sub(started));
        tracing::info!(
            tool = tool(&seen.run),
            state = seen.state.as_str(),
            elapsed_ms,
            "direct call of an outside agent"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(status: &str) -> Value {
        json!({"status":status,"error":null,"uncertain":false,"pending":null,"batch":null,
            "calls":[{"name":"file_write","call_id":"oa_1"}]})
    }

    #[test]
    fn a_long_result_comes_in_parts_that_add_up() {
        let text: String = ('a'..='z').collect::<String>() + "\u{e4}\u{f6}\u{fc}";
        let (mut offset, mut whole, mut numbers) = (0, String::new(), Vec::new());
        loop {
            let part = part(&text, false, "id", offset, 10);
            assert_eq!((part.offset, part.total), (offset, 29));
            let Some(next) = part.next_offset else {
                whole.push_str(&part.text);
                break;
            };
            let (head, body) = part.text.split_once('\n').unwrap();
            numbers.push(head[..11].to_owned());
            assert!(head.contains(&format!("request_id \"id\" and offset {next} ")));
            whole.push_str(body);
            offset = next;
        }
        assert_eq!(whole, text);
        assert_eq!(numbers, ["Part 1 of 3", "Part 2 of 3"]);
        let past = part("abc", true, "id", 99, 10);
        assert_eq!((past.text.as_str(), past.next_offset), ("", None));
        assert!(past.is_error);
    }

    #[test]
    fn a_stored_result_counts_however_the_run_ended() {
        for status in ["completed", "cancelled", "stopped", "failed", "recovery"] {
            let output = json!({"status":"success","output":"x"}).to_string();
            let seen = ended(run(status), Some(output.clone()), None);
            assert_eq!(seen.state, State::Finished, "{status}");
            assert_eq!(seen.result, Some((output, false)));
            assert_eq!(seen.text.is_some(), status == "cancelled");
        }
        for status in ["denied", "rejected", "error", "failed", "held"] {
            let output = json!({"status":status}).to_string();
            let seen = ended(run("completed"), Some(output), None);
            assert!(seen.result.unwrap().1, "{status}");
        }
        let unsure = json!({"status":"error","uncertain":true}).to_string();
        let seen = ended(run("completed"), Some(unsure), None);
        assert_eq!(seen.state, State::OutcomeUnknown);
        assert!(seen.result.is_some());
    }

    #[test]
    fn what_the_person_answered_replaces_the_result_that_asked() {
        let asked = json!({"status":"success","output":"opened"}).to_string();
        let outcome = json!({"text":"The person connected the account."});
        let seen = ended(run("completed"), Some(asked), Some(&outcome));
        assert_eq!(
            seen.result,
            Some(("The person connected the account.".to_owned(), false))
        );
        let asked = json!({"status":"success","output":"opened"}).to_string();
        let outcome = json!({"text":"It was cancelled.","cancelled":true});
        let seen = ended(run("completed"), Some(asked), Some(&outcome));
        assert_eq!((seen.state, seen.cancelled), (State::NotRun, true));
        assert_eq!(
            (seen.text.as_deref(), seen.result),
            (Some("It was cancelled."), None)
        );
    }

    #[test]
    fn a_write_cut_off_is_unknown_and_a_call_before_its_tool_did_not_run() {
        let mut cut = run("cancelled");
        cut["pending"] = json!({"name":"file_write","state":"executing"});
        assert_eq!(ended(cut, None, None).state, State::OutcomeUnknown);
        let mut batch = run("cancelled");
        batch["batch"] = json!([{"state":"executing","pending":{"name":"file_write"}}]);
        assert_eq!(ended(batch, None, None).state, State::OutcomeUnknown);
        let mut build = run("cancelled");
        build["pending"] = json!({"name":"build_work","external_job":{"kind":"v3_build"}});
        assert_eq!(ended(build, None, None).state, State::OutcomeUnknown);
        assert_eq!(
            ended(run("recovery"), None, None).state,
            State::OutcomeUnknown
        );
        let mut asked = run("cancelled");
        asked["pending"] = json!({"name":"file_write","state":"requested"});
        let seen = ended(asked, None, None);
        assert_eq!(seen.state, State::NotRun);
        assert_eq!(seen.text.unwrap(), "It was cancelled before it ran.");
        // What a version of the app without direct calls leaves behind.
        let seen = ended(run("completed"), None, None);
        assert_eq!(seen.state, State::NotRun);
        assert!(seen.text.unwrap().contains("The app was changed"));
    }
}
