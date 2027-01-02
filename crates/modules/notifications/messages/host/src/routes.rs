//! The routes behind the Notifications page and the administrators' Messages page
//! (docs/app-messages.md). A user reaches only their own conversations, any other id answers "not
//! found", and "the team" is all they learn about who wrote. Only a person's own sign-in may use
//! them: no guest, test account, widget, agent's browser or outside agent.
use crate::announcement_routes;
use axum::extract::{DefaultBodyLimit, Path, Query};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use webagent_access::identity::{CredentialKind, Identity};
use webagent_access::Role;
use webagent_accounts_host::{AccountsStore, ListedAccount};
use webagent_app_messages::store::{
    self, Conversation, Message, Opening, Post, Posted, Refusal, Side,
};
use webagent_app_messages::{announcements, Settings};
use webagent_app_state::App;
use webagent_host_core::{bad, conflict, now, Api, ApiError, StoreCore};

/// 4,000 characters of up to four bytes, their JSON escapes and the subject.
const MAX_BODY: usize = 64 * 1024;

/// The signed-in routes under `/api/v3`.
pub fn router() -> Router<App> {
    Router::new()
        .route("/team-messages", get(mine).post(contact))
        .route("/team-messages/{id}", get(mine_one).post(answer))
        .route("/team-messages/{id}/read", post(mine_read))
        .merge(announcement_routes::router())
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

/// The administrators' routes, merged into the administrator router before its layer.
pub fn admin_router() -> Router<App> {
    Router::new()
        .route("/admin/messages", get(listed).post(write_to))
        .route("/admin/messages/{id}", get(one).post(reply))
        .route("/admin/messages/{id}/read", post(team_read))
        .route("/admin/messages/{id}/close", post(close))
        .merge(announcement_routes::admin_router())
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

pub(crate) fn person(identity: Option<&Identity>) -> Result<&Identity, ApiError> {
    let refused = |status, text: &str| ApiError(status, text.into());
    let identity = identity.ok_or_else(|| refused(StatusCode::UNAUTHORIZED, "Sign in required"))?;
    if identity.kind != CredentialKind::Person
        || identity.principal.role == Role::Guest
        || identity.principal.test_account
    {
        return Err(refused(
            StatusCode::FORBIDDEN,
            "Messages need your own account",
        ));
    }
    Ok(identity)
}

pub(crate) fn administrator(identity: Option<&Identity>) -> Result<&Identity, ApiError> {
    let identity = person(identity)?;
    if !identity.admin_power() {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Administrators only".into(),
        ));
    }
    Ok(identity)
}

fn not_found() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "Conversation not found".into())
}

/// The answer to a written message, or the refusal in words for the person writing.
pub(crate) fn written(result: Result<Posted, Refusal>) -> Api {
    let too_many = |text: &str| ApiError(StatusCode::TOO_MANY_REQUESTS, text.into());
    match result {
        Ok(posted) => Ok(Json(
            json!({"conversation": posted.conversation, "number": posted.number}),
        )),
        Err(Refusal::NotFound) => Err(not_found()),
        Err(Refusal::Invalid) => Err(bad(
            "Write a message of at most 4,000 characters, with a subject of at most 120",
        )),
        Err(Refusal::ReferenceUsed) => Err(conflict(
            "This message was already sent with other text. Send it as a new one.",
        )),
        Err(Refusal::RepliesOff) => Err(conflict("This conversation takes no more answers")),
        Err(Refusal::MessagesPerDay) => Err(too_many(
            "That is enough messages for today. Try again tomorrow.",
        )),
        Err(Refusal::ConversationsPerDay) => Err(too_many(
            "You cannot start another conversation today. Answer in one you have.",
        )),
    }
}

/// A sender's own reference, kept apart from everybody else's and from those the app makes.
pub(crate) fn reference(side: &str, writer: &str, given: &str) -> Result<String, ApiError> {
    if given.is_empty() || given.len() > 64 || !given.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(bad("Invalid reference"));
    }
    Ok(format!("{side}:{writer}:{given}"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewConversation {
    subject: String,
    text: String,
    /// Made by the page once per message, so sending again after a lost answer adds nothing.
    reference: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Answer {
    pub(crate) text: String,
    pub(crate) reference: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    number: i64,
}

fn for_user(conversation: &Conversation) -> Value {
    json!({
        "id": conversation.id,
        "subject": conversation.subject,
        "state": conversation.state,
        "replies": conversation.replies,
        "unread": conversation.unread,
        "updated_at": conversation.updated_at,
    })
}

async fn mine(Extension(app): Extension<App>) -> Api {
    mine_in(&app.store, app.identity.as_deref(), &Settings::live()).await
}

async fn mine_in(store: &StoreCore, identity: Option<&Identity>, settings: &Settings) -> Api {
    let user = person(identity)?.user_id();
    let conversations = store::of_user(store, user).await?;
    let received = announcements::of_user(store, user).await?;
    Ok(Json(json!({
        "conversations": conversations.iter().map(for_user).collect::<Vec<_>>(),
        "announcements": received.iter().map(announcement_routes::row).collect::<Vec<_>>(),
        "may_start": settings.user_conversations_per_day > 0,
    })))
}

async fn contact(Extension(app): Extension<App>, Json(body): Json<NewConversation>) -> Api {
    contact_in(
        &app.store,
        app.identity.as_deref(),
        &Settings::live(),
        &body,
    )
    .await
}

async fn contact_in(
    store: &StoreCore,
    identity: Option<&Identity>,
    settings: &Settings,
    body: &NewConversation,
) -> Api {
    let user = person(identity)?.user_id();
    let reference = reference("user", user, &body.reference)?;
    let opening = Opening {
        user,
        source_type: "contact",
        source_id: "",
        subject: &body.subject,
    };
    let first = Post {
        side: Side::User,
        author: Some(user),
        text: &body.text,
        answer_needed: false,
        reference: &reference,
    };
    written(store::open(store, &opening, &first, settings, now()).await?)
}

async fn mine_one(Extension(app): Extension<App>, Path(id): Path<String>) -> Api {
    mine_one_in(&app.store, app.identity.as_deref(), &id).await
}

async fn mine_one_in(store: &StoreCore, identity: Option<&Identity>, id: &str) -> Api {
    let user = person(identity)?.user_id();
    let (conversation, messages) = store::read(store, id, Some(user))
        .await?
        .ok_or_else(not_found)?;
    let messages: Vec<Value> = messages
        .iter()
        .map(|message| {
            json!({
                "number": message.number,
                "from": if message.side == "user" { "you" } else { "team" },
                "text": message.text,
                "answer_needed": message.answer_needed,
                "created_at": message.created_at,
            })
        })
        .collect();
    Ok(Json(
        json!({"conversation": for_user(&conversation), "messages": messages}),
    ))
}

async fn answer(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    Json(body): Json<Answer>,
) -> Api {
    answer_in(
        &app.store,
        app.identity.as_deref(),
        &Settings::live(),
        &id,
        &body,
    )
    .await
}

async fn answer_in(
    store: &StoreCore,
    identity: Option<&Identity>,
    settings: &Settings,
    id: &str,
    body: &Answer,
) -> Api {
    let user = person(identity)?.user_id();
    let reference = reference("user", user, &body.reference)?;
    let message = Post {
        side: Side::User,
        author: Some(user),
        text: &body.text,
        answer_needed: false,
        reference: &reference,
    };
    written(store::post(store, id, &message, settings, now()).await?)
}

async fn mine_read(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    Json(body): Json<Read>,
) -> Api {
    let user = person(app.identity.as_deref())?.user_id();
    if !store::mark_read(&app.store.app_pool, &id, Some(user), body.number).await? {
        return Err(not_found());
    }
    Ok(Json(json!({"read": true})))
}

/// What the administrators see of an account: its sign-in name and display name, or nulls when
/// the account is gone; `unreadable` when its record cannot be read.
pub(crate) async fn named(
    store: &StoreCore,
    known: &mut HashMap<String, Value>,
    id: &str,
) -> Result<Value, ApiError> {
    if let Some(found) = known.get(id) {
        return Ok(found.clone());
    }
    let listed = store.listed_account(id).await?;
    let found = if listed == ListedAccount::Unreadable {
        json!({"id": id, "username": null, "display_name": null, "unreadable": true})
    } else {
        let account = listed.whole().unwrap_or_default();
        let profile = store.listed_profile(id).await?.unwrap_or_default();
        json!({
            "id": id,
            "username": account["username"],
            "display_name": profile["display_name"],
        })
    };
    known.insert(id.into(), found.clone());
    Ok(found)
}

async fn for_team(
    store: &StoreCore,
    known: &mut HashMap<String, Value>,
    conversation: &Conversation,
) -> Result<Value, ApiError> {
    let mut row = for_user(conversation);
    row["user"] = named(store, known, &conversation.user).await?;
    row["source_type"] = json!(conversation.source_type);
    Ok(row)
}

#[derive(Deserialize)]
struct Filter {
    #[serde(default)]
    state: Option<String>,
}

async fn listed(Extension(app): Extension<App>, Query(filter): Query<Filter>) -> Api {
    let state = filter.state.as_deref().unwrap_or("waiting_for_us");
    listed_in(&app.store, app.identity.as_deref(), state).await
}

async fn listed_in(store: &StoreCore, identity: Option<&Identity>, state: &str) -> Api {
    administrator(identity)?;
    let counts = store::state_counts(&store.app_pool).await?;
    if counts.get(state).is_none() {
        return Err(bad("Unknown state"));
    }
    let mut known = HashMap::new();
    let mut rows = Vec::new();
    for conversation in store::in_state(store, state).await? {
        rows.push(for_team(store, &mut known, &conversation).await?);
    }
    Ok(Json(json!({"conversations": rows, "counts": counts})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TeamConversation {
    user_id: String,
    subject: String,
    text: String,
    #[serde(default)]
    answer_needed: bool,
    reference: String,
}

async fn write_to(Extension(app): Extension<App>, Json(body): Json<TeamConversation>) -> Api {
    write_to_in(&app.store, app.identity.as_deref(), &body).await
}

async fn write_to_in(
    store: &StoreCore,
    identity: Option<&Identity>,
    body: &TeamConversation,
) -> Api {
    let writer = administrator(identity)?.user_id();
    if !store::is_app_user(store, &body.user_id).await? {
        return Err(bad(
            "Only an active account that is not a guest can get messages",
        ));
    }
    let reference = reference("team", writer, &body.reference)?;
    let opening = Opening {
        user: &body.user_id,
        source_type: "administrators",
        source_id: "",
        subject: &body.subject,
    };
    let first = Post {
        side: Side::Administrators,
        author: Some(writer),
        text: &body.text,
        answer_needed: body.answer_needed,
        reference: &reference,
    };
    written(store::open(store, &opening, &first, &Settings::live(), now()).await?)
}

async fn one(Extension(app): Extension<App>, Path(id): Path<String>) -> Api {
    one_in(&app.store, app.identity.as_deref(), &id).await
}

async fn one_in(store: &StoreCore, identity: Option<&Identity>, id: &str) -> Api {
    administrator(identity)?;
    let (conversation, messages) = store::read(store, id, None).await?.ok_or_else(not_found)?;
    let mut known = HashMap::new();
    let mut rows = Vec::new();
    for message in &messages {
        rows.push(team_message(store, &mut known, message).await?);
    }
    Ok(Json(json!({
        "conversation": for_team(store, &mut known, &conversation).await?,
        "messages": rows,
    })))
}

async fn team_message(
    store: &StoreCore,
    known: &mut HashMap<String, Value>,
    message: &Message,
) -> Result<Value, ApiError> {
    let author = match &message.author {
        Some(author) => named(store, known, author).await?,
        None => Value::Null,
    };
    Ok(json!({
        "number": message.number,
        "from": message.side,
        "author": author,
        "text": message.text,
        "answer_needed": message.answer_needed,
        "created_at": message.created_at,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TeamAnswer {
    text: String,
    #[serde(default)]
    answer_needed: bool,
    reference: String,
}

async fn reply(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    Json(body): Json<TeamAnswer>,
) -> Api {
    let writer = administrator(app.identity.as_deref())?.user_id();
    let reference = reference("team", writer, &body.reference)?;
    let message = Post {
        side: Side::Administrators,
        author: Some(writer),
        text: &body.text,
        answer_needed: body.answer_needed,
        reference: &reference,
    };
    written(store::post(&app.store, &id, &message, &Settings::live(), now()).await?)
}

async fn team_read(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    Json(body): Json<Read>,
) -> Api {
    administrator(app.identity.as_deref())?;
    if !store::mark_read(&app.store.app_pool, &id, None, body.number).await? {
        return Err(not_found());
    }
    Ok(Json(json!({"read": true})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Close {
    /// Whether an answer from the user opens the conversation again.
    replies: bool,
}

async fn close(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    Json(body): Json<Close>,
) -> Api {
    administrator(app.identity.as_deref())?;
    if !store::close(&app.store.app_pool, &id, body.replies, now()).await? {
        return Err(not_found());
    }
    Ok(Json(json!({"closed": true})))
}

#[cfg(test)]
#[path = "routes_tests.rs"]
pub(crate) mod tests;
