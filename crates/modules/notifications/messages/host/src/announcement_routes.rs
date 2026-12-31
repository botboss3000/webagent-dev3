//! The routes of announcements (docs/app-messages.md), merged into the messages routers. A person
//! reaches only what was sent to them; any other number answers "not found".
use crate::routes::{administrator, named, person, reference, written, Answer};
use axum::extract::Path;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use webagent_access::identity::Identity;
use webagent_app_messages::announcements::{self, Draft, Received, Sent};
use webagent_app_messages::store::Refusal;
use webagent_app_messages::Settings;
use webagent_app_state::App;
use webagent_host_core::{bad, conflict, now, Api, ApiError, StoreCore};

pub(crate) fn router() -> Router<App> {
    Router::new()
        .route("/team-announcements/{number}", get(mine_one).post(answer))
        .route("/team-announcements/{number}/read", post(mine_read))
}

pub(crate) fn admin_router() -> Router<App> {
    Router::new()
        .route("/admin/announcements", get(listed).post(send))
        .route("/admin/announcements/audience", get(audience))
}

fn not_found() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "Announcement not found".into())
}

/// A recipient's row in the list, without the text.
pub(crate) fn row(received: &Received) -> Value {
    json!({
        "number": received.number,
        "subject": received.subject,
        "unread": received.unread,
        "created_at": received.created_at,
    })
}

async fn mine_one(Extension(app): Extension<App>, Path(number): Path<i64>) -> Api {
    mine_one_in(&app.store, app.identity.as_deref(), number).await
}

async fn mine_one_in(store: &StoreCore, identity: Option<&Identity>, number: i64) -> Api {
    let user = person(identity)?.user_id();
    let received = announcements::one_of_user(store, user, number)
        .await?
        .ok_or_else(not_found)?;
    let mut whole = row(&received);
    whole["text"] = json!(received.text);
    whole["conversation"] = json!(received.conversation);
    Ok(Json(whole))
}

async fn answer(
    Extension(app): Extension<App>,
    Path(number): Path<i64>,
    Json(body): Json<Answer>,
) -> Api {
    let user = person(app.identity.as_deref())?.user_id();
    let reference = reference("user", user, &body.reference)?;
    let answer = (body.text.as_str(), reference.as_str());
    let limits = Settings::live();
    written(announcements::answer(&app.store, user, number, answer, &limits, now()).await?)
}

async fn mine_read(Extension(app): Extension<App>, Path(number): Path<i64>) -> Api {
    let user = person(app.identity.as_deref())?.user_id();
    if !announcements::mark_read(&app.store.app_pool, user, number, now()).await? {
        return Err(not_found());
    }
    Ok(Json(json!({"read": true})))
}

async fn listed(Extension(app): Extension<App>) -> Api {
    listed_in(&app.store, app.identity.as_deref()).await
}

async fn listed_in(store: &StoreCore, identity: Option<&Identity>) -> Api {
    administrator(identity)?;
    let mut known = HashMap::new();
    let mut rows = Vec::new();
    for sent in announcements::listed(store).await? {
        rows.push(json!({
            "number": sent.number,
            "tier": sent.tier,
            "author": named(store, &mut known, &sent.author).await?,
            "subject": sent.subject,
            "text": sent.text,
            "created_at": sent.created_at,
            "people": sent.people,
            "read": sent.read,
            "answers": sent.answers,
        }));
    }
    Ok(Json(json!({"announcements": rows})))
}

/// How many people an announcement would reach now: everybody, and by plan.
async fn audience(Extension(app): Extension<App>) -> Api {
    let writer = administrator(app.identity.as_deref())?.user_id();
    let tiers = announcements::audience(&app.store, writer).await?;
    Ok(Json(
        json!({"everyone": tiers.values().sum::<usize>(), "tiers": tiers}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewAnnouncement {
    /// A plan's id; without one everybody gets it.
    #[serde(default)]
    tier: Option<String>,
    subject: String,
    text: String,
    reference: String,
}

async fn send(Extension(app): Extension<App>, Json(body): Json<NewAnnouncement>) -> Api {
    send_in(&app.store, app.identity.as_deref(), &body).await
}

async fn send_in(store: &StoreCore, identity: Option<&Identity>, body: &NewAnnouncement) -> Api {
    let author = administrator(identity)?.user_id();
    let reference = reference("team", author, &body.reference)?;
    let draft = Draft {
        tier: body.tier.as_deref(),
        author,
        subject: &body.subject,
        text: &body.text,
        reference: &reference,
    };
    match announcements::send(store, &draft, now()).await? {
        Ok(Sent::To(number, people)) => Ok(Json(json!({"number": number, "people": people}))),
        Ok(Sent::Nobody) => Err(bad("Nobody would get this announcement")),
        Err(Refusal::ReferenceUsed) => Err(conflict(
            "This announcement was already sent with other content. Send it as a new one.",
        )),
        Err(_) => Err(bad(
            "Write an announcement of at most 4,000 characters, with a subject of at most 120",
        )),
    }
}

#[cfg(test)]
#[path = "announcement_routes_tests.rs"]
mod tests;
