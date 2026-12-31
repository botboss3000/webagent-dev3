//! The People panel of a chat: messages between the people in it, which the agent never reads
//! (docs/shared-conversations.md). Everybody who is in the chat reads and writes them, staff who
//! joined included. A message starts no run, no notification and no activity of the chat.
use super::shared_chat::{access, record};
use super::*;
use crate::shared_chat::SessionAccess;
use crate::store::people_messages::{self, Rows};
use crate::store::shared_chat::shown_name;
use axum::Extension;
use webagent_access::chat_people;
use webagent_chat_host_storage::shared_chat::settings;

/// Rows of one answer when the page names no number, and the most it can ask for.
const PAGE: u32 = 50;
const PAGE_MAX: u32 = 100;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    after: Option<i64>,
    before: Option<i64>,
    limit: Option<u32>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Post {
    client_message_id: String,
    text: String,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    seq: i64,
}

/// The chat for somebody who is in it now: its owner, a person who joined, or staff who joined.
struct Inside {
    store: Store,
    session: Value,
    rights: SessionAccess,
}
async fn inside(app: &App, sid: &str) -> Result<Inside, ApiError> {
    let rights = access(app, sid).await?;
    let store = app.store.for_user(&rights.owner_id).await?;
    let session = record(&store, sid).await?;
    Ok(Inside {
        store,
        session,
        rights,
    })
}

/// The lowest seq the reader sees; `None` when they see nothing, or nobody ever joined the chat,
/// which then has no rows to look for.
async fn first_shown(
    store: &Store,
    session: &Value,
    rights: &SessionAccess,
) -> Result<Option<i64>> {
    if session["people"].is_null() {
        return Ok(None);
    }
    let sid = rights.session_id.as_str();
    people_messages::first_shown(store, sid, &rights.actor_id, rights.history).await
}

/// The seq of the last row the reader sees (0: none) and how many messages they have not read.
pub(super) async fn state(
    store: &Store,
    session: &Value,
    rights: &SessionAccess,
) -> Result<(i64, i64)> {
    match first_shown(store, session, rights).await? {
        Some(first) => {
            people_messages::unread(store, &rights.session_id, &rights.actor_id, first).await
        }
        None => Ok((0, 0)),
    }
}

/// The newest message the reader has not read: `{seq, staff}` (`staff`: somebody from the team
/// wrote it), null when there is none. Neither its text nor who wrote it.
pub(super) async fn newest_unread(
    store: &Store,
    session: &Value,
    rights: &SessionAccess,
) -> Result<Value> {
    let Some(first) = first_shown(store, session, rights).await? else {
        return Ok(Value::Null);
    };
    let (sid, reader) = (&rights.session_id, &rights.actor_id);
    let newest = people_messages::newest_unread(store, sid, reader, first).await?;
    Ok(newest.map_or(Value::Null, |(seq, author)| {
        // Staff who left since keep their role; staff who also came in by a link have the mark.
        let role = chat_people::speaker(session, &author).map(|(_, role)| role);
        let staff = role == Some(chat_people::STAFF) || session["operator_joined"][&author] == true;
        json!({"seq":seq,"staff":staff})
    }))
}

/// Rows of the panel, oldest first: the newest ones, or those before or after a seq. `first_seq`
/// and `last_seq` are the ends of what this person sees, so the page knows when it has it all.
async fn list(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Query(asked): Query<Asked>,
) -> Api {
    let limit = asked.limit.unwrap_or(PAGE);
    let rows = match (asked.after, asked.before) {
        (None, None) => Rows::Newest,
        (Some(seq), None) => Rows::After(seq),
        (None, Some(seq)) => Rows::Before(seq),
        (Some(_), Some(_)) => return Err(bad("Ask for messages before or after one, not both")),
    };
    if !(1..=PAGE_MAX).contains(&limit) {
        return Err(bad(&format!("Ask for 1 to {PAGE_MAX} messages")));
    }
    let _read = app.gate.shared().await;
    let Inside {
        store,
        session,
        rights,
    } = inside(&app, &sid).await?;
    let Some(first) = first_shown(&store, &session, &rights).await? else {
        return Ok(Json(
            json!({"messages":[],"first_seq":0,"last_seq":0,"unread":0}),
        ));
    };
    let (messages, first_seq) = people_messages::page(&store, &sid, first, rows, limit).await?;
    let (last_seq, unread) = people_messages::unread(&store, &sid, &rights.actor_id, first).await?;
    Ok(Json(json!({
        "messages": messages,
        "first_seq": first_seq,
        "last_seq": last_seq,
        "unread": unread,
    })))
}

/// Writes to the people of the chat. The same request again gives the first row.
async fn post_message(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Json(body): Json<Post>,
) -> Api {
    if body.client_message_id.is_empty() || body.client_message_id.len() > 128 {
        return Err(bad("Message ID required"));
    }
    let text = body.text.trim();
    let most = settings().people_message_characters;
    let length = text.chars().count();
    if length == 0 || length > most as usize {
        return Err(bad(&format!("A message has 1 to {most} characters")));
    }
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(bad("The message has characters that cannot be shown"));
    }
    let _guard = app.gate.lock().await;
    let Inside {
        store,
        session,
        rights,
    } = inside(&app, &sid).await?;
    if session["people"].is_null() {
        return Err(conflict("Nobody else has joined this chat yet"));
    }
    let author = rights.actor_id.as_str();
    let stored = json!({
        "name": shown_name(&app.store, author).await?,
        "guest": chat_people::is_guest(&session, author),
        "text": text,
    });
    let row = people_messages::post(&store, &sid, author, &body.client_message_id, &stored)
        .await?
        .ok_or_else(|| conflict("This message was already sent with another text"))?;
    crate::wake::notify(&app).await;
    Ok(Json(row))
}

/// Marks the panel as read up to `seq`: only forwards, and never past its last row.
async fn mark_read(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Json(body): Json<Read>,
) -> Api {
    let _guard = app.gate.lock().await;
    let Inside {
        store,
        session,
        rights,
    } = inside(&app, &sid).await?;
    if !session["people"].is_null() {
        people_messages::mark_read(&store, &sid, &rights.actor_id, body.seq).await?;
    }
    let (_, unread) = state(&store, &session, &rights).await?;
    Ok(Json(json!({"unread":unread})))
}

pub(super) fn router() -> Router<App> {
    Router::new()
        .route(
            "/sessions/{sid}/people-messages",
            get(list).post(post_message),
        )
        .route("/sessions/{sid}/people-messages/read", post(mark_read))
}
