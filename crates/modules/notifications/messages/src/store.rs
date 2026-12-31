//! The one reader and writer of `app_conversation` and `app_message` (docs/app-messages.md).
//!
//! Every message carries a `reference` its sender chose. The same reference with the same content
//! answers with the message already there, so a sender may repeat itself after a crash or a lost
//! answer; with other content it is refused. Message numbers always rise over the whole app, so
//! "after number N" finds every later answer once ([`user_messages_after`]).
use crate::Settings;
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, Sqlite, SqlitePool, Transaction};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use webagent_access::{Principal, Role};
use webagent_accounts_host::AccountsStore;
use webagent_host_core::StoreCore;
use webagent_notifications::push;

/// Longest text and subject, in characters.
pub(crate) const MAX_TEXT: usize = 4_000;
pub(crate) const MAX_SUBJECT: usize = 120;
pub(crate) const MAX_REFERENCE: usize = 200;
/// Most conversations one list shows, newest first.
const LISTED: i64 = 200;
pub(crate) const DAY: u64 = 86_400;
/// The source of a conversation that answers an announcement; its source id is the number.
pub(crate) const ANNOUNCEMENT: &str = "announcement";

/// Who wrote a message. A user sees `administrators` and `app` alike as the team.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    User,
    Administrators,
    App,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Administrators => "administrators",
            Self::App => "app",
        }
    }
}

/// Why nothing was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No such conversation, or not this person's.
    NotFound,
    /// The reference was used for something else.
    ReferenceUsed,
    /// The team closed the conversation for further answers.
    RepliesOff,
    MessagesPerDay,
    ConversationsPerDay,
    /// Empty or too long a text, subject or reference.
    Invalid,
}

/// The new message.
#[derive(Clone, Copy, Debug)]
pub struct Post<'a> {
    pub side: Side,
    /// The account that wrote it; `None` for the app itself.
    pub author: Option<&'a str>,
    pub text: &'a str,
    /// Asks the user for an answer; ignored for what a user writes.
    pub answer_needed: bool,
    pub reference: &'a str,
}

/// The new conversation, opened by its first message.
#[derive(Clone, Copy, Debug)]
pub struct Opening<'a> {
    pub user: &'a str,
    /// What it is about: `contact` (a user wrote first), `administrators`, or another part of
    /// the app, with that part's own id.
    pub source_type: &'a str,
    pub source_id: &'a str,
    pub subject: &'a str,
}

/// A message that is stored now, by this call or an earlier one with the same reference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Posted {
    pub conversation: String,
    pub number: i64,
    /// False when it was already there.
    pub new: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conversation {
    pub id: String,
    pub user: String,
    pub source_type: String,
    pub source_id: String,
    pub state: String,
    pub replies: bool,
    pub subject: String,
    pub updated_at: i64,
    /// Whether the other side wrote something the reader has not opened.
    pub unread: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub number: i64,
    pub side: String,
    pub author: Option<String>,
    pub text: String,
    pub answer_needed: bool,
    pub created_at: i64,
}

/// What a user wrote, as another part of the app reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserMessage {
    pub number: i64,
    pub conversation: String,
    pub source_id: String,
    pub text: String,
    pub created_at: i64,
}

/// The newest unread message, for the pop-up in the open app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Newest {
    pub conversation: String,
    pub number: i64,
    pub subject: String,
}

/// An unread message a notification is about, see [`unread_message`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnreadMessage {
    /// The user the conversation is with.
    pub user: String,
    /// The user wrote it, so it is for the administrators.
    pub to_team: bool,
    pub subject: String,
    pub answer_needed: bool,
}

pub(crate) type Written<T> = Result<std::result::Result<T, Refusal>>;

pub(crate) fn seconds(at: u64) -> i64 {
    i64::try_from(at).unwrap_or(i64::MAX)
}

/// The trimmed text when it has 1 to `most` characters.
pub(crate) fn within(text: &str, most: usize) -> std::result::Result<&str, Refusal> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > most {
        return Err(Refusal::Invalid);
    }
    Ok(text)
}

/// Opens a conversation with its first message. Repeated with the same reference and content, it
/// answers with the conversation opened then.
pub async fn open(
    store: &StoreCore,
    opening: &Opening<'_>,
    first: &Post<'_>,
    limits: &Settings,
    now: u64,
) -> Written<Posted> {
    let subject = match within(opening.subject, MAX_SUBJECT) {
        Ok(subject) => subject,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let body = match body(first) {
        Ok(body) => body,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let team = listening_team(store, first, now).await?;
    let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
    if let Some((posted, stored)) = by_reference(store, &mut tx, first.reference).await? {
        let same = stored == body
            && conversation_in(store, &mut tx, &posted.conversation)
                .await?
                .is_some_and(|there| {
                    there.user == opening.user
                        && there.source_type == opening.source_type
                        && there.source_id == opening.source_id
                        && there.subject == subject
                });
        return Ok(if same {
            Ok(posted)
        } else {
            Err(Refusal::ReferenceUsed)
        });
    }
    if first.side == Side::User {
        let started: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM app_conversation
            WHERE user_id=? AND started_by='user' AND source_type<>'announcement'
                AND created_at>?",
        )
        .bind(opening.user)
        .bind(seconds(now.saturating_sub(DAY)))
        .fetch_one(&mut *tx)
        .await?;
        // Answering an announcement starts no topic of the user's own.
        if opening.source_type != ANNOUNCEMENT
            && started >= i64::from(limits.user_conversations_per_day)
        {
            return Ok(Err(Refusal::ConversationsPerDay));
        }
        if written_today(&mut tx, opening.user, now).await?
            >= i64::from(limits.user_messages_per_day)
        {
            return Ok(Err(Refusal::MessagesPerDay));
        }
    }
    let id = webagent_host_core::uuid();
    sqlx::query(
        "INSERT INTO app_conversation(id,user_id,source_type,source_id,state,started_by,\
         created_at,updated_at,subject) VALUES(?,?,?,?,?,?,?,?,?)",
    )
    .bind(&id)
    .bind(opening.user)
    .bind(opening.source_type)
    .bind(opening.source_id)
    .bind(state_after(first))
    .bind(first.side.name())
    .bind(seconds(now))
    .bind(seconds(now))
    .bind(store.seal(&json!({ "subject": subject }))?)
    .execute(&mut *tx)
    .await?;
    let number = insert(store, &mut tx, &id, first, &body, now).await?;
    let queued = notify(&mut tx, first, opening.user, &team, (&id, number), now).await?;
    tx.commit().await?;
    if queued {
        push::jobs::wake();
    }
    Ok(Ok(Posted {
        conversation: id,
        number,
        new: true,
    }))
}

/// Adds a message. `user` is the person writing when a user writes: only their own conversation is
/// found. An answer opens a closed conversation again, unless the team turned answers off; a
/// message from the team does too, and turns answers on again.
pub async fn post(
    store: &StoreCore,
    id: &str,
    message: &Post<'_>,
    limits: &Settings,
    now: u64,
) -> Written<Posted> {
    let body = match body(message) {
        Ok(body) => body,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let team = listening_team(store, message, now).await?;
    let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
    let by_user = message.side == Side::User;
    let found: Option<(String, bool)> =
        sqlx::query_as("SELECT user_id,replies FROM app_conversation WHERE id=?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((user, replies)) =
        found.filter(|(user, _)| !by_user || Some(&**user) == message.author)
    else {
        return Ok(Err(Refusal::NotFound));
    };
    if let Some((posted, stored)) = by_reference(store, &mut tx, message.reference).await? {
        return Ok(if posted.conversation == id && stored == body {
            Ok(posted)
        } else {
            Err(Refusal::ReferenceUsed)
        });
    }
    if by_user && !replies {
        return Ok(Err(Refusal::RepliesOff));
    }
    if by_user
        && written_today(&mut tx, &user, now).await? >= i64::from(limits.user_messages_per_day)
    {
        return Ok(Err(Refusal::MessagesPerDay));
    }
    let number = insert(store, &mut tx, id, message, &body, now).await?;
    sqlx::query(
        "UPDATE app_conversation SET state=?,replies=1,updated_at=?,closed_at=NULL WHERE id=?",
    )
    .bind(state_after(message))
    .bind(seconds(now))
    .bind(id)
    .execute(&mut *tx)
    .await?;
    let queued = notify(&mut tx, message, &user, &team, (id, number), now).await?;
    tx.commit().await?;
    if queued {
        push::jobs::wake();
    }
    Ok(Ok(Posted {
        conversation: id.into(),
        number,
        new: true,
    }))
}

/// How long the administrators to notify are remembered, in seconds.
const TEAM_KEPT: u64 = 60;

/// The administrators to notify and when they were read, by the store's folder.
type Teams = HashMap<PathBuf, (u64, Vec<String>)>;
static TEAMS: LazyLock<Mutex<Teams>> = LazyLock::new(Mutex::default);

/// Whether `account` is an app user: active, no guest and no test account.
pub(crate) fn app_user(account: &Principal) -> bool {
    account.active() && account.role != Role::Guest && !account.test_account
}

/// Whether account `id` exists and can get messages.
pub async fn is_app_user(store: &StoreCore, id: &str) -> Result<bool> {
    let account = store.account_by_id(id).await?;
    Ok(account
        .and_then(|account| Principal::from_account(&account).ok())
        .is_some_and(|account| app_user(&account)))
}

/// The administrators whose devices take message notifications, for a message a user writes. Read
/// before the write begins.
async fn listening_team(store: &StoreCore, message: &Post<'_>, now: u64) -> Result<Vec<String>> {
    if message.side != Side::User {
        return Ok(Vec::new());
    }
    let mut team = administrators_listening(store, now).await?;
    team.retain(|person| message.author != Some(person.as_str()));
    Ok(team)
}

/// Every administrator with such a device. Everybody may have one, and each account is a read of
/// its own, so the answer is kept for [`TEAM_KEPT`]; the sender checks the role again before each
/// send. An account that cannot be read is left out, never the message, and is tried again with
/// the next one.
async fn administrators_listening(store: &StoreCore, now: u64) -> Result<Vec<String>> {
    if let Some((_, team)) = teams()
        .get(&store.root)
        .filter(|(read, _)| now.abs_diff(*read) < TEAM_KEPT)
    {
        return Ok(team.clone());
    }
    let mut team = Vec::new();
    let mut complete = true;
    for person in push::message::listeners(&store.app_pool).await? {
        match store.account_by_id(&person).await {
            Ok(account) => {
                let administrator = account
                    .and_then(|account| Principal::from_account(&account).ok())
                    .is_some_and(|principal| principal.active() && principal.administrator());
                if administrator {
                    team.push(person);
                }
            }
            Err(error) => {
                complete = false;
                tracing::warn!(%error, "messages: an account could not be read; not notified");
            }
        }
    }
    if complete {
        teams().insert(store.root.clone(), (now, team.clone()));
    }
    Ok(team)
}

fn teams() -> MutexGuard<'static, Teams> {
    TEAMS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Queues the notifications about a new message with it: for the user, or for `team`. Whether any
/// was queued.
async fn notify(
    tx: &mut Transaction<'_, Sqlite>,
    message: &Post<'_>,
    user: &str,
    team: &[String],
    (conversation, number): (&str, i64),
    now: u64,
) -> Result<bool> {
    let mut queued = 0;
    if message.side == Side::User {
        for person in team {
            queued +=
                push::message::enqueue(tx, person, conversation, number, seconds(now)).await?;
        }
    } else if message.author != Some(user) {
        queued = push::message::enqueue(tx, user, conversation, number, seconds(now)).await?;
    }
    Ok(queued > 0)
}

/// Whose turn it is once `message` is there.
fn state_after(message: &Post<'_>) -> &'static str {
    match message.side {
        Side::User => "waiting_for_us",
        _ if message.answer_needed => "waiting_for_user",
        _ => "open",
    }
}

/// What is stored sealed for a message, and compared when its reference comes again.
fn body(message: &Post<'_>) -> std::result::Result<Value, Refusal> {
    if message.reference.is_empty() || message.reference.len() > MAX_REFERENCE {
        return Err(Refusal::Invalid);
    }
    Ok(json!({
        "text": within(message.text, MAX_TEXT)?,
        "answer_needed": message.answer_needed && message.side != Side::User,
    }))
}

async fn insert(
    store: &StoreCore,
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    message: &Post<'_>,
    body: &Value,
    now: u64,
) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO app_message(conversation_id,side,author,reference,created_at,body) \
         VALUES(?,?,?,?,?,?) RETURNING number",
    )
    .bind(id)
    .bind(message.side.name())
    .bind(message.author)
    .bind(message.reference)
    .bind(seconds(now))
    .bind(store.seal(body)?)
    .fetch_one(&mut **tx)
    .await?)
}

async fn by_reference(
    store: &StoreCore,
    tx: &mut Transaction<'_, Sqlite>,
    reference: &str,
) -> Result<Option<(Posted, Value)>> {
    let row = sqlx::query("SELECT conversation_id,number,body FROM app_message WHERE reference=?")
        .bind(reference)
        .fetch_optional(&mut **tx)
        .await?;
    row.map(|row| {
        let posted = Posted {
            conversation: row.get("conversation_id"),
            number: row.get("number"),
            new: false,
        };
        Ok((posted, store.unseal(row.get("body"))?))
    })
    .transpose()
}

/// Messages `user` wrote in the last 24 hours.
async fn written_today(tx: &mut Transaction<'_, Sqlite>, user: &str, now: u64) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM app_message m JOIN app_conversation c ON c.id=m.conversation_id
        WHERE c.user_id=? AND m.side='user' AND m.created_at>?",
    )
    .bind(user)
    .bind(seconds(now.saturating_sub(DAY)))
    .fetch_one(&mut **tx)
    .await?)
}

/// `c` has a message the user has not opened, and one the team has not.
const USER_UNREAD: &str = "EXISTS(SELECT 1 FROM app_message m WHERE m.conversation_id=c.id \
    AND m.side<>'user' AND m.number>c.user_read)";
const TEAM_UNREAD: &str = "EXISTS(SELECT 1 FROM app_message m WHERE m.conversation_id=c.id \
    AND m.side='user' AND m.number>c.team_read)";

fn conversation(store: &StoreCore, row: &SqliteRow) -> Result<Conversation> {
    let subject = store.unseal(row.get("subject"))?;
    Ok(Conversation {
        id: row.get("id"),
        user: row.get("user_id"),
        source_type: row.get("source_type"),
        source_id: row.get("source_id"),
        state: row.get("state"),
        replies: row.get("replies"),
        subject: subject["subject"].as_str().unwrap_or_default().into(),
        updated_at: row.get("updated_at"),
        unread: row.get("unread"),
    })
}

async fn conversation_in(
    store: &StoreCore,
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
) -> Result<Option<Conversation>> {
    sqlx::query("SELECT *,0 AS unread FROM app_conversation WHERE id=?")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .map(|row| conversation(store, &row))
        .transpose()
}

/// A user's conversations, newest first.
pub async fn of_user(store: &StoreCore, user: &str) -> Result<Vec<Conversation>> {
    let rows = sqlx::query(&format!(
        "SELECT c.*,{USER_UNREAD} AS unread FROM app_conversation c WHERE c.user_id=? \
         ORDER BY c.updated_at DESC,c.id LIMIT ?"
    ))
    .bind(user)
    .bind(LISTED)
    .fetch_all(&store.app_pool)
    .await?;
    rows.iter().map(|row| conversation(store, row)).collect()
}

/// Everybody's conversations in one state for the administrators: those waiting for the team with
/// the longest wait first, the others newest first.
pub async fn in_state(store: &StoreCore, state: &str) -> Result<Vec<Conversation>> {
    let order = if state == "waiting_for_us" {
        "ASC"
    } else {
        "DESC"
    };
    let rows = sqlx::query(&format!(
        "SELECT c.*,{TEAM_UNREAD} AS unread FROM app_conversation c WHERE c.state=? \
         ORDER BY c.updated_at {order},c.id LIMIT ?"
    ))
    .bind(state)
    .bind(LISTED)
    .fetch_all(&store.app_pool)
    .await?;
    rows.iter().map(|row| conversation(store, row)).collect()
}

/// How many conversations are in each state.
pub async fn state_counts(pool: &SqlitePool) -> Result<Value> {
    let rows: Vec<(String, i64)> =
        sqlx::query_as("SELECT state,count(*) FROM app_conversation GROUP BY state")
            .fetch_all(pool)
            .await?;
    let mut counts = json!({"waiting_for_us":0,"waiting_for_user":0,"open":0,"closed":0});
    for (state, count) in rows {
        counts[state] = json!(count);
    }
    Ok(counts)
}

/// One conversation with its messages, oldest first; with `user`, only that person's own.
pub async fn read(
    store: &StoreCore,
    id: &str,
    user: Option<&str>,
) -> Result<Option<(Conversation, Vec<Message>)>> {
    let unread = if user.is_some() {
        USER_UNREAD
    } else {
        TEAM_UNREAD
    };
    let row = sqlx::query(&format!(
        "SELECT c.*,{unread} AS unread FROM app_conversation c WHERE c.id=?"
    ))
    .bind(id)
    .fetch_optional(&store.app_pool)
    .await?;
    let Some(row) = row else { return Ok(None) };
    let found = conversation(store, &row)?;
    if user.is_some_and(|user| user != found.user) {
        return Ok(None);
    }
    let rows = sqlx::query(
        "SELECT number,side,author,created_at,body FROM app_message WHERE conversation_id=? \
         ORDER BY number",
    )
    .bind(id)
    .fetch_all(&store.app_pool)
    .await?;
    let messages = rows
        .iter()
        .map(|row| {
            let body = store.unseal(row.get("body"))?;
            Ok(Message {
                number: row.get("number"),
                side: row.get("side"),
                author: row.get("author"),
                text: body["text"].as_str().unwrap_or_default().into(),
                answer_needed: body["answer_needed"] == true,
                created_at: row.get("created_at"),
            })
        })
        .collect::<Result<_>>()?;
    Ok(Some((found, messages)))
}

/// Remembers that a side read up to message `number`: the user (`user`, their own conversation
/// only) or, without one, the administrators together. Never goes back, nor past what is there.
pub async fn mark_read(
    pool: &SqlitePool,
    id: &str,
    user: Option<&str>,
    number: i64,
) -> Result<bool> {
    let last = "min(?,(SELECT coalesce(max(number),0) FROM app_message WHERE conversation_id=id))";
    let done = match user {
        Some(user) => {
            sqlx::query(&format!(
                "UPDATE app_conversation SET user_read=max(user_read,{last}) \
                 WHERE id=? AND user_id=?"
            ))
            .bind(number)
            .bind(id)
            .bind(user)
            .execute(pool)
            .await?
        }
        None => {
            sqlx::query(&format!(
                "UPDATE app_conversation SET team_read=max(team_read,{last}) WHERE id=?"
            ))
            .bind(number)
            .bind(id)
            .execute(pool)
            .await?
        }
    };
    Ok(done.rows_affected() == 1)
}

/// Closes a conversation; without `replies` the user cannot open it again by answering. False
/// when there is none.
pub async fn close(pool: &SqlitePool, id: &str, replies: bool, now: u64) -> Result<bool> {
    let done = sqlx::query(
        "UPDATE app_conversation SET state='closed',replies=?,closed_at=?,updated_at=? WHERE id=?",
    )
    .bind(replies)
    .bind(seconds(now))
    .bind(seconds(now))
    .bind(id)
    .execute(pool)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// What users wrote in conversations of one source after message `number`, oldest first. A part of
/// the app that keeps the last number it handled misses no answer, also after a restart.
pub async fn user_messages_after(
    store: &StoreCore,
    source_type: &str,
    number: i64,
) -> Result<Vec<UserMessage>> {
    let rows = sqlx::query(
        "SELECT m.number,m.conversation_id,c.source_id,m.created_at,m.body FROM app_message m
        JOIN app_conversation c ON c.id=m.conversation_id
        WHERE m.number>? AND m.side='user' AND c.source_type=? ORDER BY m.number LIMIT ?",
    )
    .bind(number)
    .bind(source_type)
    .bind(LISTED)
    .fetch_all(&store.app_pool)
    .await?;
    rows.iter()
        .map(|row| {
            let body = store.unseal(row.get("body"))?;
            Ok(UserMessage {
                number: row.get("number"),
                conversation: row.get("conversation_id"),
                source_id: row.get("source_id"),
                text: body["text"].as_str().unwrap_or_default().into(),
                created_at: row.get("created_at"),
            })
        })
        .collect()
}

/// How many of `user`'s conversations hold something unread, and the newest such message.
pub async fn unread(store: &StoreCore, user: &str) -> Result<(i64, Option<Newest>)> {
    let count = sqlx::query_scalar(&format!(
        "SELECT count(*) FROM app_conversation c WHERE c.user_id=? AND {USER_UNREAD}"
    ))
    .bind(user)
    .fetch_one(&store.app_pool)
    .await?;
    let row = sqlx::query(
        "SELECT m.number,m.conversation_id,c.subject FROM app_message m
        JOIN app_conversation c ON c.id=m.conversation_id
        WHERE c.user_id=? AND m.side<>'user' AND m.number>c.user_read
        ORDER BY m.number DESC LIMIT 1",
    )
    .bind(user)
    .fetch_optional(&store.app_pool)
    .await?;
    Ok((count, newest(store, row)?))
}

/// How many conversations wait for the administrators, and the newest message none of them opened.
pub async fn waiting(store: &StoreCore) -> Result<(i64, Option<Newest>)> {
    let count =
        sqlx::query_scalar("SELECT count(*) FROM app_conversation WHERE state='waiting_for_us'")
            .fetch_one(&store.app_pool)
            .await?;
    let row = sqlx::query(
        "SELECT m.number,m.conversation_id,c.subject FROM app_conversation c
        JOIN app_message m ON m.conversation_id=c.id
        WHERE c.state='waiting_for_us' AND m.side='user' AND m.number>c.team_read
        ORDER BY m.number DESC LIMIT 1",
    )
    .fetch_optional(&store.app_pool)
    .await?;
    Ok((count, newest(store, row)?))
}

/// Message `number` of `conversation` as long as its reader has not opened it: `None` once they
/// have, once the team answered or closed the conversation, or when the same side wrote again (the
/// newer message has its own notification).
pub async fn unread_message(
    store: &StoreCore,
    conversation: &str,
    number: i64,
) -> Result<Option<UnreadMessage>> {
    let row = sqlx::query(
        "SELECT c.user_id,c.subject,m.side='user' AS to_team,m.body FROM app_message m
        JOIN app_conversation c ON c.id=m.conversation_id
        WHERE c.id=? AND m.number=? AND CASE m.side
            WHEN 'user' THEN c.state='waiting_for_us' AND m.number>c.team_read
            ELSE c.state<>'closed' AND m.number>c.user_read END
        AND NOT EXISTS(SELECT 1 FROM app_message n WHERE n.conversation_id=c.id
            AND n.number>m.number AND (n.side='user')=(m.side='user'))",
    )
    .bind(conversation)
    .bind(number)
    .fetch_optional(&store.app_pool)
    .await?;
    row.map(|row| {
        let subject = store.unseal(row.get("subject"))?;
        let body = store.unseal(row.get("body"))?;
        Ok(UnreadMessage {
            user: row.get("user_id"),
            to_team: row.get("to_team"),
            subject: subject["subject"].as_str().unwrap_or_default().into(),
            answer_needed: body["answer_needed"] == true,
        })
    })
    .transpose()
}

fn newest(store: &StoreCore, row: Option<SqliteRow>) -> Result<Option<Newest>> {
    row.map(|row| {
        let subject = store.unseal(row.get("subject"))?;
        Ok(Newest {
            conversation: row.get("conversation_id"),
            number: row.get("number"),
            subject: subject["subject"].as_str().unwrap_or_default().into(),
        })
    })
    .transpose()
}

/// Deletes every conversation of a deleted account, and its place among announcement recipients.
pub async fn forget_person(pool: &SqlitePool, user: &str) -> Result<()> {
    delete(pool, "user_id=?", user).await?;
    sqlx::query("DELETE FROM app_announcement_recipient WHERE user_id=?")
        .bind(user)
        .execute(pool)
        .await?;
    Ok(())
}

/// Deletes conversations closed more than `days` ago; open ones stay whatever their age.
pub async fn prune(pool: &SqlitePool, days: u32, now: u64) -> Result<u64> {
    let before = seconds(now.saturating_sub(u64::from(days) * DAY)).to_string();
    delete(
        pool,
        "state='closed' AND closed_at<CAST(? AS INTEGER)",
        &before,
    )
    .await
}

/// The messages go first, whether or not the connection enforces foreign keys.
async fn delete(pool: &SqlitePool, which: &str, value: &str) -> Result<u64> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(&format!(
        "DELETE FROM app_message WHERE conversation_id IN \
         (SELECT id FROM app_conversation WHERE {which})"
    ))
    .bind(value)
    .execute(&mut *tx)
    .await?;
    let done = sqlx::query(&format!("DELETE FROM app_conversation WHERE {which}"))
        .bind(value)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(done.rows_affected())
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
