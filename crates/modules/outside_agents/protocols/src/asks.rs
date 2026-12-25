//! One message of an outside agent, from its admission to its answer. An ask belongs to the
//! line of its connection: another line gets the answer for an id that never was.
//!
//! The caller has checked the connection of this request and hands over the app as that
//! connection's person sees it.
use crate::store::{self, millis, Row, State};
use crate::{Admitted, ChatPort, OutsideMessage};
use anyhow::{anyhow, Result};
use axum::http::StatusCode;
use serde_json::{json, Value};
use webagent_app_state::App;
use webagent_engine::runtime::failure::public_error;
use webagent_host_core::{digest, key, now, uuid, ApiError};
use webagent_outside_agents::{Connection, Standing, Way};
use webagent_outside_agents_host_storage::still_open;
use webagent_person_requests::requests::{cancel_waiting, followed, TaskView, Waiting};
use webagent_storage::revisions::unlisted;

/// Bytes of one message.
const TEXT_LIMIT: usize = 65_536;
/// An ask that nobody admitted by then, in milliseconds, never started (the app restarted).
pub(crate) const NOT_STARTED: i64 = 60_000;
/// How often the same question is tried again when its earlier ask ends or goes meanwhile.
const TRIES: usize = 3;

/// One message to the agent.
#[derive(Clone, Copy, Debug)]
pub struct Message<'a> {
    pub text: &'a str,
    /// The chat to go on in; a new one when none.
    pub chat: Option<&'a str>,
    /// The caller's own id of the message (A2A): it names the same ask for good.
    pub message_id: Option<&'a str>,
}

/// How an ask stands.
#[derive(Clone, Debug)]
pub struct Ask {
    pub id: String,
    /// `None` until the chat of a first message is made.
    pub chat: Option<String>,
    pub state: State,
    /// Why it failed or was rejected, as a fixed word.
    pub reason: Option<String>,
    /// The agent's answer, or what went wrong, once it ended.
    pub text: Option<String>,
    /// What the person has to do first.
    pub waiting: Option<Waiting>,
    pub created_at: i64,
    pub state_at: i64,
}

/// What became of a message.
#[derive(Clone, Debug)]
pub enum Asked {
    /// The ask it made, or the one it repeats.
    Ask(Ask),
    /// The chat has other work; the ask of this line there, if it is one.
    Busy(Option<Ask>),
    /// The message id already names another message.
    Reused,
    /// Not a chat of this line; also for a hidden, archived or deleted one.
    UnknownChat,
    /// The connection may not ask now.
    Closed(Standing),
    /// The person stopped this outside agent; this request waits for them to let it go on.
    Held(String),
    /// Not accepted, with a text for the caller.
    Refused(String),
}

/// A person's database answers only for that person.
fn own(app: &App, from: &Connection) -> Result<()> {
    if app.store.current_user_id() == from.user_id {
        Ok(())
    } else {
        Err(anyhow!("An ask reached another account's app"))
    }
}

/// Whether `session` is a chat `from` may go on in.
fn own_chat(session: &Value, from: &Connection) -> bool {
    let label = &session["outside_agent"];
    session["status"] == "active"
        && !unlisted(session)
        && session["agent_id"] == from.agent_id.as_str()
        && label["line_id"] == from.line_id.as_str()
        && label["way"] == from.way.as_str()
}

/// Send `message` of `from`'s outside agent to the agent, once.
pub async fn ask<P: ChatPort>(
    app: &App,
    chats: &P,
    from: &Connection,
    message: Message<'_>,
) -> Result<Asked, ApiError> {
    own(app, from)?;
    if from.way == Way::McpTools {
        return Err(anyhow!("This way in uses tools; it asks nothing").into());
    }
    let at = i64::try_from(now()).unwrap_or(i64::MAX);
    match still_open(&app.store, &from.id, at).await? {
        Standing::Open(_) => {}
        closed => return Ok(Asked::Closed(closed)),
    }
    if message.text.trim().is_empty() || message.text.len() > TEXT_LIMIT {
        return Ok(Asked::Refused(format!(
            "The message must hold 1 to {TEXT_LIMIT} bytes of text."
        )));
    }
    if let Some(chat) = message.chat {
        let session = app.store.get(&key("session", chat)).await?;
        if !session.is_some_and(|session| own_chat(&session, from)) {
            return Ok(Asked::UnknownChat);
        }
    }
    let body_digest = digest(&json!([message.chat, message.text]));
    let dedupe_key = match (message.message_id, message.chat) {
        (Some(id), _) => Some(format!("m:{}", digest(&json!(id)))),
        (None, Some(_)) => Some(format!("t:{body_digest}")),
        // Without a chat every message is a question of its own.
        (None, None) => None,
    };
    let pool = &app.store.app_pool;
    for _ in 0..TRIES {
        let at = millis();
        let row = Row {
            id: uuid(),
            chat: message.chat.map(str::to_owned),
            run: None,
            body_digest: body_digest.clone(),
            state: State::Submitted,
            reason: None,
            created_at: at,
            state_at: at,
        };
        let owner = (from.line_id.as_str(), from.user_id.as_str());
        if store::insert(pool, owner, dedupe_key.as_deref(), &row).await? {
            return admit(app, chats, from, row, message.text).await;
        }
        let Some(dedupe_key) = &dedupe_key else {
            continue;
        };
        let Some(found) = store::find_repeat(pool, &from.line_id, dedupe_key).await? else {
            continue;
        };
        if found.body_digest != body_digest {
            return Ok(Asked::Reused);
        }
        let id = found.id.clone();
        let Some(ask) = refresh(app, chats, &from.line_id, found).await? else {
            continue;
        };
        if message.message_id.is_some() || !ask.state.ended() {
            return Ok(Asked::Ask(ask));
        }
        store::forget_repeat(pool, &id).await?;
    }
    Ok(Asked::Busy(None))
}

/// Bring the stored ask `row` into its chat, or remove it again when it is not taken.
async fn admit<P: ChatPort>(
    app: &App,
    chats: &P,
    from: &Connection,
    mut row: Row,
    text: &str,
) -> Result<Asked, ApiError> {
    let pool = &app.store.app_pool;
    let mut opened = false;
    let chat = match row.chat.clone() {
        Some(chat) => chat,
        None => match chats.open_chat(app, from).await {
            Ok(chat) => {
                opened = true;
                // Kept first: after a restart this is where to look for the message.
                store::set_chat(pool, &row.id, &chat).await?;
                row.chat = Some(chat.clone());
                chat
            }
            Err(error) => {
                store::delete(pool, &row.id).await?;
                return refused(error);
            }
        },
    };
    let message = OutsideMessage {
        ask_id: &row.id,
        text,
    };
    let sent = match chats.send(app, from, &chat, message).await {
        Ok(sent) => Ok(sent),
        // An error after the commit still leaves the message admitted.
        Err(error) => match chats.admitted(app, &chat, &row.id).await? {
            Some(run) => Ok(Admitted::Run(run)),
            None => Err(error),
        },
    };
    match sent {
        Ok(Admitted::Run(run)) => {
            store::set_run(pool, &row.id, &run).await?;
            row.run = Some(run);
        }
        Ok(Admitted::AgentOff) => {
            store::set_state(pool, &row, State::Rejected, Some("agent_off")).await?;
        }
        Ok(Admitted::Held(request)) => {
            discard(app, chats, &row.id, &chat, opened).await?;
            return Ok(Asked::Held(request));
        }
        Ok(Admitted::Busy) => {
            discard(app, chats, &row.id, &chat, opened).await?;
            for live in store::live_in(pool, &from.line_id, &chat).await? {
                if let Some(ask) = refresh(app, chats, &from.line_id, live).await? {
                    if !ask.state.ended() {
                        return Ok(Asked::Busy(Some(ask)));
                    }
                }
            }
            return Ok(Asked::Busy(None));
        }
        Err(error) => {
            discard(app, chats, &row.id, &chat, opened).await?;
            return refused(error);
        }
    }
    let id = row.id;
    let Some(row) = store::find(pool, &from.line_id, &id).await? else {
        return Ok(Asked::UnknownChat);
    };
    Ok(refresh(app, chats, &from.line_id, row)
        .await?
        .map_or(Asked::UnknownChat, Asked::Ask))
}

/// Forget ask `id`, whose message was not taken, and the chat opened for it.
async fn discard<P: ChatPort>(
    app: &App,
    chats: &P,
    id: &str,
    chat: &str,
    opened: bool,
) -> Result<(), ApiError> {
    store::delete(&app.store.app_pool, id).await?;
    if opened {
        chats.close_unused_chat(app, chat).await?;
    }
    Ok(())
}

/// What the caller may read of a refusal; the app's own faults stay errors.
fn refused(error: ApiError) -> Result<Asked, ApiError> {
    match error.0 {
        StatusCode::NOT_FOUND => Ok(Asked::UnknownChat),
        status if status.is_client_error() || status == StatusCode::INSUFFICIENT_STORAGE => {
            Ok(Asked::Refused(error.1))
        }
        _ => Err(error),
    }
}

/// Ask `id` of `from`'s line as it stands now; `None` when the line has no such ask.
pub async fn read<P: ChatPort>(
    app: &App,
    chats: &P,
    from: &Connection,
    id: &str,
) -> Result<Option<Ask>, ApiError> {
    own(app, from)?;
    let Some(row) = store::find(&app.store.app_pool, &from.line_id, id).await? else {
        return Ok(None);
    };
    refresh(app, chats, &from.line_id, row).await
}

/// Stop the work of ask `id` and give its state then. It goes on when it cannot be stopped now:
/// a message still in review, or a write whose outcome the person has to settle.
pub async fn cancel<P: ChatPort>(
    app: &App,
    chats: &P,
    from: &Connection,
    id: &str,
) -> Result<Option<Ask>, ApiError> {
    let Some(ask) = read(app, chats, from, id).await? else {
        return Ok(None);
    };
    if ask.state.ended() {
        return Ok(Some(ask));
    }
    let pool = &app.store.app_pool;
    let Some(row) = store::find(pool, &from.line_id, id).await? else {
        return Ok(None);
    };
    let (Some(chat), Some(first)) = (&row.chat, &row.run) else {
        return Ok(Some(ask));
    };
    let (run, view) = followed(&app.store, first).await?;
    if view.is_none() {
        return Ok(Some(ask));
    }
    if !has_ended(app, &run).await? {
        chats
            .stop_run(app, chat, &run, &format!("outside-cancel-{id}"))
            .await?;
    }
    // A run that ended may still wait for the person's answer, which would start the next one.
    if has_ended(app, &run).await? && cancel_waiting(&app.store, &run).await? {
        store::set_state(pool, &row, State::Cancelled, None).await?;
    }
    read(app, chats, from, id).await
}

async fn has_ended(app: &App, run: &str) -> Result<bool> {
    let run = app.store.run_fields(&key("run", run)).await?;
    Ok(run.is_none_or(|run| {
        matches!(
            run["status"].as_str(),
            Some("completed" | "cancelled" | "failed")
        )
    }))
}

/// What the runs of an ask say about it.
struct Look {
    state: State,
    reason: Option<&'static str>,
    waiting: Option<Waiting>,
    /// The run that ended the work.
    run: Option<Value>,
}

impl Look {
    fn at(state: State) -> Self {
        Self {
            state,
            reason: None,
            waiting: None,
            run: None,
        }
    }

    fn because(state: State, reason: &'static str) -> Self {
        Self {
            reason: Some(reason),
            ..Self::at(state)
        }
    }
}

/// The present state of `row`, saved when it changed; the only place that follows the work.
/// `None`, and the row goes, when its chat was deleted; `None` also for a hidden chat.
async fn refresh<P: ChatPort>(
    app: &App,
    chats: &P,
    line: &str,
    mut row: Row,
) -> Result<Option<Ask>, ApiError> {
    let pool = &app.store.app_pool;
    if let Some(chat) = &row.chat {
        match app.store.get(&key("session", chat)).await? {
            Some(session) if session["status"] != "deleted" => {
                if unlisted(&session) {
                    return Ok(None);
                }
            }
            _ => {
                store::delete(pool, &row.id).await?;
                return Ok(None);
            }
        }
    }
    if row.run.is_none() && !row.state.ended() {
        let run = match &row.chat {
            Some(chat) => chats.admitted(app, chat, &row.id).await?,
            None => None,
        };
        if let Some(run) = run {
            store::set_run(pool, &row.id, &run).await?;
            row.run = Some(run);
        }
    }
    let look = match &row.run {
        Some(run) => look(app, &row, run).await?,
        None if !row.state.ended() && millis() - row.created_at > NOT_STARTED => {
            Look::because(State::Failed, "not_started")
        }
        None => Look::at(row.state),
    };
    if !row.state.ended() && look.state != row.state {
        store::set_state(pool, &row, look.state, look.reason).await?;
        // Another read may have been first: what is stored counts.
        match store::find(pool, line, &row.id).await? {
            Some(stored) => row = stored,
            None => return Ok(None),
        }
    }
    let text = match (row.state, &row.chat, &look.run) {
        (State::Completed, Some(chat), Some(run)) => reply(app, chat, run).await?,
        (State::Failed, _, Some(run)) => run["error"]
            .as_str()
            .map(|error| public_error(error).to_owned()),
        _ => None,
    };
    Ok(Some(Ask {
        id: row.id,
        chat: row.chat,
        state: row.state,
        reason: row.reason,
        text,
        waiting: look.waiting.filter(|_| row.state == State::Waiting),
        created_at: row.created_at,
        state_at: row.state_at,
    }))
}

async fn look(app: &App, row: &Row, first: &str) -> Result<Look> {
    let (last, view) = followed(&app.store, first).await?;
    Ok(match view {
        None => in_review(app, &last, last == first).await?,
        Some(TaskView::NeedsPerson(waiting)) => Look {
            waiting: Some(waiting),
            ..Look::at(State::Waiting)
        },
        Some(TaskView::Working) => {
            // Once it worked it never goes back to waiting for a free place.
            let fresh = row.state == State::Submitted && last == first;
            let run = app.store.run_fields(&key("run", first)).await?;
            let queued = run.is_some_and(|run| run["status"] == "queued");
            Look::at(if fresh && queued {
                State::Submitted
            } else {
                State::Working
            })
        }
        Some(TaskView::Stopped { run } | TaskView::Finished { run, .. }) => ended(run),
    })
}

fn ended(run: Value) -> Look {
    let look = match run["status"].as_str() {
        Some("completed") => Look::at(State::Completed),
        Some("cancelled") => Look::at(State::Cancelled),
        Some("stopped" | "paused") if run["stopped_by"] == "user" => Look::at(State::Cancelled),
        Some("stopped" | "paused") => Look::because(State::Failed, "stopped"),
        _ => Look::because(State::Failed, "failed"),
    };
    Look {
        run: Some(run),
        ..look
    }
}

/// A run that is not stored: its message is reviewed first, or waits for its turn after the
/// person answered, or the run was removed.
async fn in_review(app: &App, run: &str, first: bool) -> Result<Look> {
    let review = app.store.get(&key("manager_review", run)).await?;
    let status = review.as_ref().and_then(|review| review["status"].as_str());
    // Before the first run the message never reached the agent.
    let refused = if first {
        State::Rejected
    } else {
        State::Failed
    };
    Ok(match status {
        Some("pending_review" | "reviewing" | "acceptable") if first => Look::at(State::Submitted),
        Some("pending_review" | "reviewing" | "acceptable") => Look::at(State::Working),
        Some("cancelled") => Look::at(State::Cancelled),
        Some("unacceptable") => Look::because(refused, "review"),
        Some(_) => Look::because(refused, "review_error"),
        None if first => Look::because(State::Failed, "removed"),
        None => Look::at(State::Working),
    })
}

/// The last thing the agent said in `run`.
async fn reply(app: &App, chat: &str, run: &Value) -> Result<Option<String>> {
    let raw: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT content FROM chat WHERE session_id=? AND run_id=? AND role='assistant' \
         ORDER BY seq DESC LIMIT 1",
    )
    .bind(chat)
    .bind(run["id"].as_str())
    .fetch_optional(&app.store.pool)
    .await?;
    let Some(raw) = raw else { return Ok(None) };
    Ok(app.store.unseal(&raw)?.as_str().map(str::to_owned))
}

#[cfg(test)]
#[path = "asks_tests.rs"]
mod tests;
