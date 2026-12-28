//! Staff of the agent in somebody else's chat, and the chat's one request for them
//! (docs/shared-conversations.md). Every change is one transaction of the chat owner's database:
//! who is in, the lines that say so, the request, the word to the agent that asked, and the rows
//! the relay moves to the application database. `store` is always the chat owner's.
use super::shared_chat::{locked_session, write_line, Line};
use super::{people_messages, *};
use sqlx::{Sqlite, Transaction};
use webagent_access::chat_people::{self, HistoryFrom, Person};
use webagent_chat::help::{self, HelpRequest, HelpStart, HelpStatus, NewHelp};
use webagent_chat_host_storage::help_alerts;
use webagent_chat_host_storage::shared_chat::settings;
use webagent_notifications::{push::help::end_key, staff_chats};
use webagent_person_requests::{requests, Notice};
use webagent_store_host::participation::ParticipationStoreExt;

/// What a staff member without a name of their own is called; an account id is never shown.
const NAMELESS: &str = "Someone from the team";
const REVIEWABLE: &str = "operator_reviewable";

/// Staff may not come into this chat now, for whatever reason: nothing was written.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NotOpenToStaff;
impl std::fmt::Display for NotOpenToStaff {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("This chat is not open to staff")
    }
}
impl std::error::Error for NotOpenToStaff {}

/// The name `user` gave themselves, if any.
pub(crate) async fn own_name(store: &Store, user: &str) -> Result<Option<String>> {
    let profile = store.user_profile(user).await?.unwrap_or_default();
    let name = profile["display_name"].as_str().unwrap_or("").trim();
    Ok((!name.is_empty()).then(|| name.to_owned()))
}

/// The name the others see of staff member `user`.
pub(crate) async fn staff_name(store: &Store, user: &str) -> Result<String> {
    Ok(own_name(store, user)
        .await?
        .unwrap_or_else(|| NAMELESS.to_owned()))
}

/// `name` came or went, as the lines say it.
fn says(name: &str, what: &str) -> String {
    if name == NAMELESS {
        format!("{NAMELESS} {what}.")
    } else {
        format!("{name} from the team {what}.")
    }
}

/// Who is marked as staff in the chat, whether they still are staff or not.
pub(crate) fn marked(session: &Value) -> Vec<String> {
    session["operator_joined"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, joined)| **joined == true)
        .map(|(user, _)| user.clone())
        .collect()
}

/// Those marked as staff in chat `sid` who are no staff any more: access refuses them already, and
/// the chat's next change records it. Somebody whose right cannot be read stays.
pub(crate) async fn former(store: &Store, sid: &str) -> Result<Vec<String>> {
    let Some(session) = store.get(&format!("session:{sid}")).await? else {
        return Ok(Vec::new());
    };
    let agent = session["agent_id"].as_str().unwrap_or("shared_default");
    let mut gone = Vec::new();
    for user in marked(&session) {
        let staff = crate::shared_chat::staff(store, &user, agent).await;
        if matches!(staff, Ok(false)) {
            gone.push(user);
        }
    }
    Ok(gone)
}

/// The chat's request as the transaction has it.
async fn request_in(
    store: &Store,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
) -> Result<Option<HelpRequest>> {
    let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
        .bind(format!("shared_help:{sid}"))
        .fetch_optional(&mut **tx)
        .await?;
    let document = raw.map(|raw| store.unseal(&raw)).transpose()?;
    Ok(document.as_ref().and_then(HelpRequest::read))
}

/// Stores the request and tells the chat's live readers that it changed.
async fn write_request(
    store: &Store,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    request: &HelpRequest,
) -> Result<()> {
    store
        .write_document(tx, &format!("shared_help:{sid}"), &json!(request))
        .await?;
    sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES(?,'help_changed',?)")
        .bind(sid)
        .bind(store.encode_user_record(&json!({"id":request.id,"status":request.status}))?)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Stages the notification `key` of the request, by `actor` or (`None`) by nobody.
async fn stage_event(
    store: &Store,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    key: &str,
    kind: &str,
    status: HelpStatus,
    actor: Option<&str>,
) -> Result<()> {
    store
        .stage_notification(tx, key, kind, sid, None, Some(status.as_str()))
        .await?;
    sqlx::query("UPDATE notification_stage SET actor=? WHERE event_id=?")
        .bind(actor.unwrap_or("runtime"))
        .bind(format!("{}:{key}", store.current_user_id()))
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Tells the agent that asked how its waiting request went on.
async fn tell_agent(
    store: &Store,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    request: &HelpRequest,
) -> Result<()> {
    let Some(run) = request.asked_by_run.as_deref() else {
        return Ok(());
    };
    let (to, status, reply) = match request.status {
        HelpStatus::Taken => (
            requests::State::Completed,
            "resolved",
            "A team member joined this chat. Let them lead; add something only where it helps.",
        ),
        HelpStatus::Expired => (
            requests::State::Expired,
            "expired",
            "Nobody from the team joined in time, so the request ended. Do not ask again unless the person brings it up.",
        ),
        _ => (
            requests::State::Dismissed,
            "cancelled",
            "The request for a team member was cancelled. Do not ask again unless the person brings it up.",
        ),
    };
    let notice = Notice {
        event: &format!("request:{}", end_key(&request.id, status)),
        run_id: Some(run),
        title: "Request: help from a person",
        status,
        reply,
    };
    let row = requests::help_row(&request.id);
    webagent_person_requests::end_request(tx, store, sid, &row, to, notice).await
}

/// What the chat says of a request nobody took in `open_days`.
pub(crate) fn expired_line(open_days: u32) -> String {
    let days = if open_days == 1 { "day" } else { "days" };
    format!(
        "The request for the team ended after {open_days} {days} without anyone joining this chat."
    )
}

/// Ends the request as `end`, by `by` or (`None`) by itself. One staff were alerted to also leaves
/// a line in the chat and the event that clears the alerts.
async fn finish_in(
    store: &Store,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    request: &mut HelpRequest,
    end: HelpStatus,
    by: Option<&str>,
) -> Result<()> {
    let before = request.status;
    request.finish(end, by, webagent_host_core::now())?;
    write_request(store, tx, sid, request).await?;
    if before != HelpStatus::Asking {
        let kind = if end == HelpStatus::Cancelled {
            "session.help_cancelled"
        } else {
            "session.help_resolved"
        };
        let key = end_key(&request.id, end.as_str());
        stage_event(store, tx, sid, &key, kind, end, by).await?;
        let ran_out;
        let text = match end {
            HelpStatus::Cancelled => "The help request was cancelled.",
            HelpStatus::Expired => {
                ran_out = expired_line(settings().help_open_days);
                ran_out.as_str()
            }
            _ => "The help request was closed.",
        };
        let line = Line {
            kind: "help_closed",
            author: by.unwrap_or(store.current_user_id()),
            name: None,
            text,
            panel: json!({"event":"help_closed","text":text}),
        };
        write_line(store, tx, sid, &line).await?;
    }
    if before != HelpStatus::Taken {
        tell_agent(store, tx, sid, request).await?;
    }
    Ok(())
}

/// A line about staff who came or went; the number of its People row.
async fn staff_line(
    store: &Store,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    kind: &str,
    (user, name): (&str, &str),
    event: &str,
    text: &str,
) -> Result<i64> {
    let line = Line {
        kind,
        author: user,
        name: Some(name),
        text,
        panel: json!({"name":name,"guest":false,"event":event,"text":text}),
    };
    Ok(write_line(store, tx, sid, &line).await?.panel)
}

/// Takes `out`, who leave `state` behind, out of the chat's record: the mark, what they still had
/// waiting in the queue, what they read, and their entry in the list of chats.
async fn take_out(
    store: &Store,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    session: &mut Value,
    owner_name: &str,
    out: &[String],
    state: &str,
) -> Result<()> {
    let agent = session["agent_id"]
        .as_str()
        .unwrap_or("shared_default")
        .to_owned();
    for user in out {
        let user = user.as_str();
        let name = recorded_name(session, user);
        let person = Person {
            id: user,
            name: &name,
            role: chat_people::STAFF,
            guest: false,
        };
        let owner = (store.current_user_id(), owner_name);
        chat_people::set_person(session, owner, &person, state, None);
        if let Some(marks) = session
            .get_mut("operator_joined")
            .and_then(Value::as_object_mut)
        {
            marks.remove(user);
        }
        store
            .drop_queued(tx, sid, session, user, |item| {
                item["message"]["author_id"] != user
            })
            .await?;
        people_messages::forget_reads_in(tx, sid, user).await?;
        let change = staff_chats::Change {
            session_id: sid,
            user_id: user,
            agent_id: &agent,
            owner_id: store.current_user_id(),
            joined: false,
        };
        staff_chats::stage(tx, &change).await?;
    }
    Ok(())
}

/// The name staff member `user` was recorded with when they came in.
fn recorded_name(session: &Value, user: &str) -> String {
    chat_people::speaker(session, user)
        .map(|(name, _)| name)
        .filter(|name| *name != user)
        .unwrap_or(NAMELESS)
        .to_owned()
}

/// Whether taking `out` out of the chat leaves none of the staff in it.
fn nobody_stays(session: &Value, out: &[String]) -> bool {
    marked(session).iter().all(|user| out.contains(user))
}

/// The chat's record as it is now in the transaction, also after the lines written in it.
async fn record_in(store: &Store, tx: &mut Transaction<'_, Sqlite>, sid: &str) -> Result<Value> {
    locked_session(store, tx, &format!("session:{sid}"))
        .await?
        .ok_or_else(|| anyhow!("Session not found"))
}

async fn write_session(
    store: &Store,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    session: &mut Value,
    request: Option<&HelpRequest>,
) -> Result<()> {
    if let Some(request) = request {
        help::show(session, request);
    }
    store
        .write_document(tx, &format!("session:{sid}"), session)
        .await
}

/// Staff member `user` comes in, in the caller's transaction, with `session` as it stands there:
/// their access, the record, the lines and the request they take. Refused with [`NotOpenToStaff`]
/// when the chat is not open to staff at this moment. True when they were not in as staff yet.
pub(super) async fn join_in(
    store: &Store,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    session: &Value,
    (user, name): (&str, &str),
    owner_name: &str,
) -> Result<bool> {
    let now = webagent_host_core::now();
    let open_days = settings().help_open_days;
    let request = request_in(store, tx, sid).await?;
    if session["designer_hidden"] == true
        || !help::staff_may_join(session, request.as_ref(), open_days, now)
    {
        return Err(NotOpenToStaff.into());
    }
    let coming = session["operator_joined"][user] != true;
    let mut waiting = request.filter(|request| request.status == HelpStatus::Pending);
    if !coming && waiting.is_none() {
        return Ok(false);
    }
    if coming {
        let who = (user, name);
        let joined = chat_people::JOINED;
        let text = says(name, "joined");
        let line = staff_line(store, tx, sid, "participant_joined", who, joined, &text).await?;
        people_messages::mark_read_in(tx, sid, user, line).await?;
        let change = staff_chats::Change {
            session_id: sid,
            user_id: user,
            agent_id: session["agent_id"].as_str().unwrap_or("shared_default"),
            owner_id: store.current_user_id(),
            joined: true,
        };
        staff_chats::stage(tx, &change).await?;
    }
    if let Some(request) = waiting.as_mut() {
        if let Some(end) = request.ran_out(session, open_days, now) {
            finish_in(store, tx, sid, request, end, None).await?;
        } else {
            request.take(user, now)?;
            write_request(store, tx, sid, request).await?;
            let taken = HelpStatus::Taken;
            let key = end_key(&request.id, taken.as_str());
            let kind = "session.help_taken";
            stage_event(store, tx, sid, &key, kind, taken, Some(user)).await?;
            tell_agent(store, tx, sid, request).await?;
        }
    }
    let mut session = record_in(store, tx, sid).await?;
    if coming {
        let person = Person {
            id: user,
            name,
            role: chat_people::STAFF,
            guest: false,
        };
        let owner = (store.current_user_id(), owner_name);
        let whole = Some(HistoryFrom::Whole);
        chat_people::set_person(&mut session, owner, &person, chat_people::JOINED, whole);
        if !session["operator_joined"].is_object() {
            session["operator_joined"] = json!({});
        }
        session["operator_joined"][user] = json!(true);
    }
    write_session(store, tx, sid, &mut session, waiting.as_ref()).await?;
    Ok(coming)
}

/// How staff go out of a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Going {
    /// One of them leaves.
    Leaves,
    /// The chat's owner sends all of them away; none comes back before help is asked for again.
    SentAway,
}

/// Staff member `user` leaves, or the owner sends all staff away, in the caller's transaction.
pub(super) async fn go_in(
    store: &Store,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    session: &Value,
    (user, name): (&str, &str),
    owner_name: &str,
    going: Going,
) -> Result<()> {
    let owner = store.current_user_id();
    let request = request_in(store, tx, sid).await?;
    let (out, state, mut ends, by) = if going == Going::SentAway {
        let shown = if owner_name.is_empty() || owner_name == owner {
            "The chat's owner"
        } else {
            owner_name
        };
        let who = (owner, shown);
        let removed = chat_people::REMOVED;
        let text = format!("{shown} removed the team from this chat.");
        staff_line(store, tx, sid, "participant_removed", who, removed, &text).await?;
        let open = request.filter(|request| request.status.is_open());
        (marked(session), removed, open, owner)
    } else {
        let who = (user, name);
        let left = chat_people::LEFT;
        let text = says(name, "left");
        staff_line(store, tx, sid, "participant_left", who, left, &text).await?;
        let out = vec![user.to_owned()];
        let last = nobody_stays(session, &out);
        let taken = request.filter(|request| last && request.status == HelpStatus::Taken);
        (out, left, taken, user)
    };
    if let Some(request) = ends.as_mut() {
        let end = ended_by_hand(request);
        finish_in(store, tx, sid, request, end, Some(by)).await?;
    }
    let mut session = record_in(store, tx, sid).await?;
    take_out(store, tx, sid, &mut session, owner_name, &out, state).await?;
    if going == Going::SentAway {
        chat_people::set_staff_closed(&mut session, true);
    }
    write_session(store, tx, sid, &mut session, ends.as_ref()).await
}

/// Records, without a line, that `former` ([`former`]) are out of the chat, in the caller's
/// transaction; a taken request with nobody left ends.
pub(super) async fn forget_former_in(
    store: &Store,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    owner_name: &str,
    former: &[String],
) -> Result<()> {
    let session = record_in(store, tx, sid).await?;
    let mut out = marked(&session);
    out.retain(|user| former.contains(user));
    if out.is_empty() {
        return Ok(());
    }
    let last = nobody_stays(&session, &out);
    let mut taken = request_in(store, tx, sid)
        .await?
        .filter(|request| last && request.status == HelpStatus::Taken);
    if let Some(request) = taken.as_mut() {
        finish_in(store, tx, sid, request, HelpStatus::Closed, None).await?;
    }
    let mut session = record_in(store, tx, sid).await?;
    let left = chat_people::LEFT;
    take_out(store, tx, sid, &mut session, owner_name, &out, left).await?;
    write_session(store, tx, sid, &mut session, taken.as_ref()).await
}

/// How a person ends an open request: one that staff took is closed, any other cancelled.
fn ended_by_hand(request: &HelpRequest) -> HelpStatus {
    if request.status == HelpStatus::Taken {
        HelpStatus::Closed
    } else {
        HelpStatus::Cancelled
    }
}

/// Who or what ends a request.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Ending<'a> {
    By(&'a str),
    /// Its time ran out, or it was taken and none of the staff in the chat is staff any more.
    ByItself,
}

/// A request that ended, and the staff who went out of the chat with it.
#[derive(Debug)]
pub(crate) struct Ended {
    pub(crate) request: HelpRequest,
    pub(crate) out: Vec<String>,
}

/// Ends open request `request` of the chat. When its owner had opened a private chat for it,
/// every staff member goes out in the same transaction and the chat is private again. `None`:
/// nothing changed, because it is not the open request any more or nothing ends it yet.
pub(crate) async fn end_request(
    store: &Store,
    sid: &str,
    request: &str,
    ending: Ending<'_>,
    owner_name: &str,
) -> Result<Option<Ended>> {
    let former = former(store, sid).await?;
    let _context_guard = store.context_gate.write().await;
    let mut tx = store.pool.begin().await?;
    let Some(session) = locked_session(store, &mut tx, &format!("session:{sid}")).await? else {
        return Ok(None);
    };
    let Some(mut open) = request_in(store, &mut tx, sid)
        .await?
        .filter(|open| open.id == request && open.status.is_open())
    else {
        return Ok(None);
    };
    let (end, by) = match ending {
        Ending::By(user) => (ended_by_hand(&open), Some(user)),
        Ending::ByItself => {
            let now = webagent_host_core::now();
            let abandoned = open.status == HelpStatus::Taken && nobody_stays(&session, &former);
            match open.ran_out(&session, settings().help_open_days, now) {
                Some(end) => (end, None),
                None if abandoned => (HelpStatus::Closed, None),
                None => return Ok(None),
            }
        }
    };
    let private_again = open.opened_private && session["conversation_privacy"] != REVIEWABLE;
    let mut out = marked(&session);
    out.retain(|user| private_again || former.contains(user));
    let left = chat_people::LEFT;
    for user in out.iter().filter(|user| !former.contains(user)) {
        // Somebody without a name when they came in may have one now.
        let name = own_name(store, user)
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| recorded_name(&session, user));
        let who = (user.as_str(), name.as_str());
        let text = says(&name, "left");
        staff_line(store, &mut tx, sid, "participant_left", who, left, &text).await?;
    }
    finish_in(store, &mut tx, sid, &mut open, end, by).await?;
    let mut session = record_in(store, &mut tx, sid).await?;
    take_out(store, &mut tx, sid, &mut session, owner_name, &out, left).await?;
    write_session(store, &mut tx, sid, &mut session, Some(&open)).await?;
    tx.commit().await?;
    store
        .context_cache
        .lock()
        .unwrap()
        .invalidate(&store.context_cache_key(sid));
    Ok(Some(Ended { request: open, out }))
}

/// Somebody asks for a person from the team.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ask<'a> {
    /// The person who asks, or whose run does.
    pub(crate) actor: &'a str,
    /// Names this one request of theirs: the same again gives the first answer.
    pub(crate) request: &'a str,
    /// The agent asks, in this run and for this reason.
    pub(crate) agent: Option<(&'a str, &'a str)>,
    /// The chat's owner lets staff into a chat they could not join otherwise.
    pub(crate) open: bool,
    /// Whom it alerts (`help_alerts::recipients`).
    pub(crate) recipients: &'a [String],
}

/// What became of asking.
#[derive(Debug)]
pub(crate) enum Asked {
    /// The chat's open request: a new one, or the one there was.
    Request(HelpRequest),
    /// The owner has to agree first that staff come into this chat.
    NeedsConsent,
    /// Only the chat's owner can let staff into it.
    OwnerOnly,
    /// Nobody would be alerted.
    NoStaff,
}

/// Asks for staff in chat `sid`. The chat's daily limit refuses with
/// `HelpRefused::TooManyToday`. A request whose time ran out has to be ended first
/// ([`end_request`]).
pub(crate) async fn ask(store: &Store, sid: &str, ask: &Ask<'_>) -> Result<Asked> {
    let owner = store.current_user_id();
    let receipt = format!("receipt:session:{sid}:help:{}:{}", ask.actor, ask.request);
    let mut tx = store.pool.begin().await?;
    let mut session = record_in(store, &mut tx, sid).await?;
    let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
        .bind(&receipt)
        .fetch_optional(&mut *tx)
        .await?;
    if let Some(raw) = raw {
        let first = HelpRequest::read(&store.unseal(&raw)?)
            .ok_or_else(|| anyhow!("Help request receipt cannot be read"))?;
        return Ok(Asked::Request(first));
    }
    if session["designer_hidden"] == true {
        return Ok(Asked::NoStaff);
    }
    let private = session["conversation_privacy"] != REVIEWABLE;
    let shut = private || chat_people::staff_closed(&session);
    let run = ask.agent.map(|(run, _)| run);
    let previous = request_in(store, &mut tx, sid).await?;
    let open = previous.clone().filter(|request| request.status.is_open());
    // A person's yes to what the agent asks for makes it theirs.
    let agreeing = run.is_none()
        && open
            .as_ref()
            .is_some_and(|request| request.status == HelpStatus::Asking);
    if open.is_none() || agreeing {
        let person = run.is_none();
        if person && shut && ask.actor != owner {
            return Ok(Asked::OwnerOnly);
        }
        if ask.recipients.is_empty() {
            return Ok(Asked::NoStaff);
        }
        if person && shut && !ask.open {
            return Ok(Asked::NeedsConsent);
        }
    }
    let now = webagent_host_core::now();
    let who = (ask.actor, ask.recipients);
    let request = if let Some(mut request) = open {
        if agreeing {
            request.allow(private, now)?;
            alert_in(store, &mut tx, sid, &mut session, &request, who).await?;
        } else if run.is_some()
            && request.asked_by_run.is_none()
            && request.status == HelpStatus::Pending
        {
            // The agent joins a request the person made: it is told the outcome as well.
            request.asked_by_run = run.map(str::to_owned);
            write_request(store, &mut tx, sid, &request).await?;
        }
        request
    } else {
        let start = if run.is_some() && shut {
            HelpStart::Asking
        } else {
            HelpStart::Pending {
                opened_private: private,
            }
        };
        let id = uuid::Uuid::new_v4().to_string();
        let new = NewHelp {
            id: &id,
            requested_by: ask.actor,
            asked_by_run: run,
            reason: ask.agent.map(|(_, reason)| reason),
            start,
        };
        let per_day = settings().help_requests_per_chat_per_day;
        let request = HelpRequest::ask(previous.as_ref(), &new, per_day, now)?;
        if start == HelpStart::Asking {
            write_request(store, &mut tx, sid, &request).await?;
            write_session(store, &mut tx, sid, &mut session, Some(&request)).await?;
        } else {
            alert_in(store, &mut tx, sid, &mut session, &request, who).await?;
        }
        request
    };
    if let Some(run) = run.filter(|_| request.status != HelpStatus::Taken) {
        requests::help_asked_in(&mut tx, store, sid, run, ask.request, &request.id).await?;
    }
    store
        .write_document(&mut tx, &receipt, &json!(request))
        .await?;
    tx.commit().await?;
    Ok(Asked::Request(request))
}

/// The chat's owner answers `request`, which the agent made and staff do not know of yet: with
/// `recipients` they are alerted and may come in, without them it ends. `None` when it is not
/// waiting for the answer.
pub(crate) async fn answer(
    store: &Store,
    sid: &str,
    request: &str,
    recipients: Option<&[String]>,
) -> Result<Option<HelpRequest>> {
    let owner = store.current_user_id();
    let mut tx = store.pool.begin().await?;
    let mut session = record_in(store, &mut tx, sid).await?;
    let Some(mut asking) = request_in(store, &mut tx, sid)
        .await?
        .filter(|open| open.id == request && open.status == HelpStatus::Asking)
    else {
        return Ok(None);
    };
    if let Some(recipients) = recipients {
        let private = session["conversation_privacy"] != REVIEWABLE;
        asking.allow(private, webagent_host_core::now())?;
        let who = (owner, recipients);
        alert_in(store, &mut tx, sid, &mut session, &asking, who).await?;
    } else {
        let end = HelpStatus::Cancelled;
        finish_in(store, &mut tx, sid, &mut asking, end, Some(owner)).await?;
        write_session(store, &mut tx, sid, &mut session, Some(&asking)).await?;
    }
    tx.commit().await?;
    Ok(Some(asking))
}

/// Stores a request that staff may answer now, opens the chat to them again when its owner had
/// closed it, and stages their alerts.
async fn alert_in(
    store: &Store,
    tx: &mut Transaction<'_, Sqlite>,
    sid: &str,
    session: &mut Value,
    request: &HelpRequest,
    (actor, recipients): (&str, &[String]),
) -> Result<()> {
    write_request(store, tx, sid, request).await?;
    chat_people::set_staff_closed(session, false);
    write_session(store, tx, sid, session, Some(request)).await?;
    let key = format!("help:{}", request.id);
    let kind = "session.help_requested";
    stage_event(store, tx, sid, &key, kind, request.status, Some(actor)).await?;
    let agent = session["agent_id"].as_str().unwrap_or("shared_default");
    help_alerts::stage(store, tx, sid, agent, request, recipients).await
}
