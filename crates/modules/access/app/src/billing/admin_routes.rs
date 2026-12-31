//! What an administrator sees of billing and does there: its state, prices, the start of
//! charging, gifted amounts, corrections and payments that wait for a decision. Billing keeps
//! all of it, judges every value and records who did what; the app checks the right and names
//! the signed-in person.
use super::owner_routes::{open_to_owners, pages, sold, Refused};
use super::session::code;
use super::{Group, Hub, Unanswered};
use crate::access::billing::wire::{Answer, Body};
use crate::access::billing_link::{Situation, State};
use crate::access::billing_store as stored;
use crate::phase3_api::administrator;
use crate::store::StoreRootExt;
use crate::{Api, ApiError, App};
use axum::extract::{Path, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use webagent_accounts_host::AccountsStore;
use webagent_models::platform_catalog::Entry;
use webagent_usage::catalog_calls;

/// The most models billing takes at the start of charging.
const MOST_MODELS: usize = 200;
/// The most accounts whose gifted amounts are asked at once.
const MOST_USERS: usize = 200;

const UNKNOWN: &str = "Billing did not answer, so the result is unknown. You can try again.";

type Answered = Result<Response, ApiError>;

fn no_answer(unanswered: Unanswered) -> Response {
    let refused = Refused::unanswered(unanswered);
    match unanswered {
        Unanswered::Unknown => refused.saying(UNKNOWN).into_response(),
        Unanswered::NotSent | Unanswered::TooLong => refused.into_response(),
    }
}

/// What the page gets for billing's answer to a request of type `kind`.
fn answered(kind: &str, answer: Result<Answer, Unanswered>) -> Response {
    match answer {
        Err(unanswered) => no_answer(unanswered),
        Ok(answer) if answer.ok => Json(answer.body).into_response(),
        Ok(answer) => Refused::for_administrator(kind, &answer).into_response(),
    }
}

/// The refusal of a change about `user` when there is no such account: billing cannot know every
/// account, so the app says whether this one exists.
async fn unknown_account(app: &App, user: Option<&str>) -> anyhow::Result<Option<Refused>> {
    let known = match user.filter(|user| crate::access::valid_id(user)) {
        Some(user) => app.store.account_by_id(user).await?.is_some(),
        None => false,
    };
    Ok((!known).then(|| Refused::field("user").saying("There is no such account.")))
}

/// The page's `body`, which may hold only `names`: who asks is never read from it, and billing
/// checks the values.
fn only(body: Value, names: &[&str]) -> Result<Body, Refused> {
    let Value::Object(body) = body else {
        return Err(Refused::field(""));
    };
    match body.keys().find(|name| !names.contains(&name.as_str())) {
        Some(unknown) => Err(Refused::field(unknown)),
        None => Ok(body),
    }
}

/// Sends the change `kind` about `subject` in the name of the signed-in administrator, once. In
/// a task of its own, so that a page that closes leaves nothing half done: the outcome is still
/// logged, and an unanswered start of charging still greets again.
async fn change(
    app: &App,
    identity: &Value,
    kind: &'static str,
    subject: &str,
    mut fields: Body,
) -> Answered {
    let Some(wire) = Hub::of(app).wire() else {
        return Ok(Refused::unavailable().into_response());
    };
    let by = identity["_user_id"].as_str().unwrap_or_default().to_owned();
    fields.insert("by".into(), json!(by));
    let subject = subject.to_owned();
    let sent = tokio::spawn(async move {
        let answer = wire
            .request(Group::Pages, kind, Value::Object(fields))
            .await;
        let outcome = match &answer {
            Ok(answer) if answer.ok => answer.body.get("result").and_then(Value::as_str),
            Ok(answer) => Some(answer.error()),
            Err(Unanswered::Unknown) => Some("result_unknown"),
            Err(Unanswered::NotSent | Unanswered::TooLong) => Some("not_sent"),
        };
        // Never the reason or another word that somebody typed.
        tracing::info!(
            kind,
            by,
            subject = code(&subject),
            outcome = code(outcome.unwrap_or_default()),
            "An administrator's change in billing"
        );
        answer
    });
    Ok(answered(kind, sent.await.map_err(anyhow::Error::from)?))
}

/// Billing's own account of itself, or why there is none, beside what the app knows. The second
/// part also answers without billing.
async fn overview(Extension(app): Extension<App>, Extension(identity): Extension<Value>) -> Api {
    administrator(&app, &identity).await?;
    let hub = Hub::of(&app);
    let wire = hub.wire();
    let connected = wire.is_some();
    let (mut service, mut service_error) = (Value::Null, Value::Null);
    if let Some(wire) = wire {
        // First, because its answer changes what the app knows.
        let kind = "service_status";
        match wire.request(Group::Pages, kind, json!({})).await {
            Ok(answer) if answer.ok => service = Value::Object(answer.body),
            Ok(answer) => service_error = json!(code(answer.error())),
            Err(_) => service_error = json!("unavailable"),
        }
    }
    let pool = &app.store.app_pool;
    let standing = stored::standing(pool).await?;
    let link = &standing.link;
    let situation = link.situation();
    let clock_start = stored::clock_start(pool, &standing).await?;
    let unread = match situation {
        Situation::On => Some(catalog_calls::unread_count(pool, link.read_seq).await?),
        Situation::OffNever | Situation::OffNow => None,
    };
    Ok(Json(json!({
        "configured":hub.configured(),
        "connected":connected,
        "situation":match situation {
            Situation::OffNever => "never_connected",
            Situation::OffNow => "off",
            Situation::On => "on",
        },
        "state":link.state.map(State::name),
        "charging_since":standing.charging_since,
        "bridges_closed":link.bridges_closed(),
        "prices_revision":standing.prices_revision,
        "lost_at":link.lost_at,
        "clock_start":clock_start,
        // The start that counts is among the ones `paused` looks for.
        "paused":link.paused(hub.now(), clock_start),
        "unread_calls":unread,
        "waiting_changes":webagent_accounts::waiting_tier_changes(&app.store.accounts_pool).await?,
        "service":service,
        "service_error":service_error,
    })))
}

async fn prices(Extension(app): Extension<App>, Extension(identity): Extension<Value>) -> Answered {
    administrator(&app, &identity).await?;
    let Some(wire) = Hub::of(&app).wire() else {
        return Ok(Refused::unavailable().into_response());
    };
    Ok(
        match pages(&wire, "get_prices", "entries", "revision").await {
            Err(unanswered) => no_answer(unanswered),
            Ok((page, entries)) => Json(json!({"revision":page.get("revision"),
            "markup_bp":page.get("markup_bp"),"saved_at":page.get("saved_at"),"entries":entries}))
            .into_response(),
        },
    )
}

async fn save_prices(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<Value>,
) -> Answered {
    administrator(&app, &identity).await?;
    let names = ["revision", "markup_bp", "entries", "confirm_large_change"];
    match only(body, &names) {
        Err(refused) => Ok(refused.into_response()),
        Ok(fields) => change(&app, &identity, "set_prices", "prices", fields).await,
    }
}

/// The page names only the prices it showed; which models are for sale is the app's to say.
async fn start(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<Value>,
) -> Answered {
    administrator(&app, &identity).await?;
    let mut fields = match only(body, &["prices_revision"]) {
        Err(refused) => return Ok(refused.into_response()),
        Ok(fields) => fields,
    };
    let roster = app.store.models_repository().platform_roster().await?;
    let published = roster.as_ref().and_then(|roster| roster.published());
    if let Some(text) = published.and_then(|snapshot| unsellable(&snapshot.entries)) {
        return Ok(Refused::field("open_models").saying(&text).into_response());
    }
    let models: Vec<Value> = open_to_owners(&app)
        .await?
        .into_iter()
        .map(|(entry_id, model)| json!({"entry_id":entry_id,"model":model}))
        .collect();
    if models.len() > MOST_MODELS {
        let text = format!("Billing takes at most {MOST_MODELS} published catalog models.");
        return Ok(Refused::field("open_models").saying(&text).into_response());
    }
    fields.insert("open_models".into(), Value::Array(models));
    change(&app, &identity, "start_charging", "charging", fields).await
}

/// The refusal for those of `entries` that are open to owners and can't be sold to them
/// ([`Entry::unsellable`]), with each one's name and reason.
fn unsellable(entries: &BTreeMap<String, Entry>) -> Option<String> {
    let named: Vec<String> = entries
        .values()
        .filter_map(|entry| Some(format!("{} ({})", entry.display_name, entry.unsellable()?)))
        .collect();
    (!named.is_empty()).then(|| {
        format!(
            "Choose Administrators only first for: {}.",
            named.join("; ")
        )
    })
}

/// Refuses a publication of the Model Catalog that would open a model to owners who can't be
/// charged for it: one that can't be sold at all ([`unsellable`]), or one without a price that is
/// new, runs on another provider model, or was closed to them until now. Asked only
/// while calls are billing's to judge, so nothing changes without billing; and what is published
/// already, a removed model and one for administrators only never need an answer from it.
/// `expected` is the revision the page publishes from and `rollback` the earlier publication it
/// goes back to; the publication itself judges both.
pub async fn check_publication(
    app: &App,
    expected: u64,
    rollback: Option<u64>,
) -> Result<(), ApiError> {
    let standing = stored::standing(&app.store.app_pool).await?;
    if !standing.link.billable() {
        return Ok(());
    }
    let roster = app.store.models_repository().platform_roster().await?;
    let Some(roster) = roster.filter(|roster| roster.revision == expected) else {
        return Ok(());
    };
    let next = match rollback {
        None => Some(&roster.draft),
        Some(revision) => roster
            .history
            .iter()
            .find(|snapshot| snapshot.revision == revision)
            .map(|snapshot| &snapshot.entries),
    };
    let Some(next) = next else {
        return Ok(());
    };
    if let Some(text) = unsellable(next) {
        return Err(ApiError(StatusCode::CONFLICT, text));
    }
    let before = roster.published().map(|snapshot| sold(&snapshot.entries));
    let mut opened = sold(next);
    opened.retain(|model| before.as_ref().is_none_or(|before| !before.contains(model)));
    if opened.is_empty() {
        return Ok(());
    }
    let priced = match Hub::of(app).wire() {
        Some(wire) => pages(&wire, "get_prices", "entries", "revision").await.ok(),
        None => None,
    };
    let Some((_, priced)) = priced else {
        let text = "Billing is unavailable, so the prices of new models can't be checked. Try \
                    again, or publish them for administrators only.";
        return Err(ApiError(StatusCode::SERVICE_UNAVAILABLE, text.into()));
    };
    let without: Vec<&str> = opened
        .iter()
        .filter(|(id, model)| {
            !priced
                .iter()
                .any(|price| price["entry_id"] == *id && price["model"] == *model)
        })
        .filter_map(|(id, _)| next.get(id))
        .map(|entry| entry.display_name.as_str())
        .collect();
    if without.is_empty() {
        return Ok(());
    }
    let text = format!(
        "Set a price before you publish, or choose Administrators only: {}.",
        without.join(", ")
    );
    Err(ApiError(StatusCode::CONFLICT, text))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Users {
    /// Account ids with commas between them.
    users: String,
}

async fn gift_allowances(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Query(wanted): Query<Users>,
) -> Answered {
    administrator(&app, &identity).await?;
    let users: Vec<&str> = wanted.users.split(',').collect();
    if users.len() > MOST_USERS || !users.iter().all(|user| crate::access::valid_id(user)) {
        return Ok(Refused::field("users").into_response());
    }
    let Some(wire) = Hub::of(&app).wire() else {
        return Ok(Refused::unavailable().into_response());
    };
    let kind = "get_gift_allowances";
    let answer = wire.request(Group::Pages, kind, json!({"users":users}));
    Ok(answered(kind, answer.await))
}

async fn save_gift_allowance(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path(user): Path<String>,
    Json(body): Json<Value>,
) -> Answered {
    administrator(&app, &identity).await?;
    match only(body, &["monthly_cents"]) {
        Err(refused) => Ok(refused.into_response()),
        Ok(mut fields) => {
            if let Some(refused) = unknown_account(&app, Some(&user)).await? {
                return Ok(refused.into_response());
            }
            fields.insert("user".into(), json!(user));
            change(&app, &identity, "set_gift_allowance", &user, fields).await
        }
    }
}

/// A correction. The page makes `reference` when its form opens, so trying again is the same one.
async fn adjust(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<Value>,
) -> Answered {
    administrator(&app, &identity).await?;
    let names = ["reason", "user", "what", "amount_cents", "reference"];
    match only(body, &names) {
        Err(refused) => Ok(refused.into_response()),
        Ok(fields) => {
            let user = fields.get("user").and_then(Value::as_str);
            if let Some(refused) = unknown_account(&app, user).await? {
                return Ok(refused.into_response());
            }
            let user = user.unwrap_or_default().to_owned();
            change(&app, &identity, "adjust_owner", &user, fields).await
        }
    }
}

async fn settle_held_payment(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path(held_id): Path<String>,
    Json(body): Json<Value>,
) -> Answered {
    administrator(&app, &identity).await?;
    let mut fields = match only(body, &["reason", "decision", "user", "credit_cents"]) {
        Err(refused) => return Ok(refused.into_response()),
        Ok(fields) => fields,
    };
    if let Some(user) = fields.get("user") {
        if let Some(refused) = unknown_account(&app, user.as_str()).await? {
            return Ok(refused.into_response());
        }
    }
    fields.insert("held_id".into(), json!(held_id));
    change(&app, &identity, "settle_held_payment", &held_id, fields).await
}

async fn clear_purchase_block(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path(user): Path<String>,
    Json(body): Json<Value>,
) -> Answered {
    administrator(&app, &identity).await?;
    match only(body, &["reason"]) {
        Err(refused) => Ok(refused.into_response()),
        Ok(mut fields) => {
            if let Some(refused) = unknown_account(&app, Some(&user)).await? {
                return Ok(refused.into_response());
            }
            fields.insert("user".into(), json!(user));
            change(&app, &identity, "clear_purchase_block", &user, fields).await
        }
    }
}

/// For the administrator routes of the API; every handler checks the right itself too.
pub fn admin_router() -> Router<App> {
    Router::new()
        .route("/admin/billing", get(overview))
        .route("/admin/billing/prices", get(prices).put(save_prices))
        .route("/admin/billing/start", post(start))
        .route("/admin/billing/gift-allowances", get(gift_allowances))
        .route(
            "/admin/billing/gift-allowances/{user}",
            put(save_gift_allowance),
        )
        .route("/admin/billing/adjustments", post(adjust))
        .route(
            "/admin/billing/held-payments/{held_id}",
            post(settle_held_payment),
        )
        .route(
            "/admin/billing/purchase-block/{user}/clear",
            post(clear_purchase_block),
        )
}
