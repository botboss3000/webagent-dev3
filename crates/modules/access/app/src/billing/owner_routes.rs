//! What signed-in people see of billing: the Plan panel's figures, the one-time links to the
//! payment pages, and the final prices of the catalog models. Every amount and label comes from
//! the billing service.
use super::incoming::SUMMARY;
use super::session::code;
use super::{Group, Hub, Unanswered, Wire};
use crate::access::billing::messages;
use crate::access::billing::wire::{Answer, Body};
use crate::access::billing_store as stored;
use crate::store::StoreRootExt;
use crate::{Api, ApiError, App};
use anyhow::Result;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::time::Instant;
use webagent_models::platform_catalog::Entry;

const UNAVAILABLE: &str = "Billing is unavailable right now. Try again.";
/// How long an answer about rates is used again.
const RATES_KEPT: Duration = Duration::from_secs(60);
/// How often prices are read from the start because some were saved in between.
const PAGES_TRIES: usize = 3;
/// More pages than any catalog has.
const MOST_PAGES: usize = 100;

/// Why a request has no result, as the page reads it: a code, a sentence, and the code's own
/// fields.
pub(super) struct Refused {
    status: StatusCode,
    body: Value,
}

impl Refused {
    fn new(status: StatusCode, error: &str, message: &str) -> Self {
        Self {
            status,
            body: json!({"error":error,"message":message}),
        }
    }
    pub(super) fn unavailable() -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, "unavailable", UNAVAILABLE)
    }
    /// The app itself refuses the page's `field`.
    pub(super) fn field(field: &str) -> Self {
        let mut refused = Self::new(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "The request is not valid.",
        );
        refused.body["field"] = json!(field);
        refused
    }
    /// This refusal with the sentence `message`.
    pub(super) fn saying(mut self, message: &str) -> Self {
        self.body["message"] = json!(message);
        self
    }
    pub(super) fn unanswered(unanswered: Unanswered) -> Self {
        match unanswered {
            Unanswered::TooLong => Self::field(""),
            Unanswered::NotSent => Self::unavailable(),
            // Never sent again by the server: the person decides.
            Unanswered::Unknown => {
                Self::new(StatusCode::GATEWAY_TIMEOUT, "result_unknown", UNAVAILABLE)
            }
        }
    }
    /// Billing's refusal of an administrator's request of type `kind`, with the code's own fields.
    pub(super) fn for_administrator(kind: &str, answer: &Answer) -> Self {
        let error = code(answer.error());
        if matches!(error, "unavailable" | "not_ready") {
            let mut refused = Self::unavailable();
            refused.body["error"] = json!(error);
            return refused;
        }
        let message = messages::administrator_refused(error).unwrap_or_else(|| {
            tracing::error!(kind, error, "Refused by billing");
            "Billing refused this."
        });
        let mut refused = Self::new(StatusCode::CONFLICT, error, message);
        for name in ["field", "revision", "models", "available_cents"] {
            if let Some(value) = answer.body.get(name) {
                refused.body[name] = value.clone();
            }
        }
        refused
    }
    /// Billing's refusal of a request of type `kind`.
    fn of(kind: &str, answer: &Answer) -> Self {
        let error = answer.error();
        match error {
            "too_many_requests" => {
                let mut refused = Self::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    error,
                    "Too many tries. Try again later.",
                );
                refused.body["retry_after_seconds"] = json!(answer
                    .body
                    .get("retry_after_seconds")
                    .and_then(Value::as_u64));
                refused
            }
            "unavailable" | "not_ready" => Self::unavailable(),
            _ => match messages::link_refused(error) {
                Some(message) => Self::new(StatusCode::CONFLICT, error, message),
                None => {
                    tracing::error!(kind, error = code(error), "Refused by billing");
                    Self::unavailable()
                }
            },
        }
    }
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}

/// What the Plan panel may show. People only: no guests, widgets or agent browsers.
pub async fn summary(Extension(app): Extension<App>, Extension(identity): Extension<Value>) -> Api {
    let user = person(&identity)?;
    let hub = Hub::of(&app);
    let mut answer = json!({"configured":hub.configured(),"connected":false,"test_mode":false,
        "offers":[],"summary":null});
    if answer["configured"] == false {
        return Ok(Json(answer));
    }
    if hub.wire().is_some() {
        answer["connected"] = json!(true);
        if let Some(offers) = stored::offers(&app.store.app_pool).await? {
            let offers: Value = serde_json::from_str(&offers).map_err(anyhow::Error::from)?;
            answer["test_mode"] = offers["test_mode"].clone();
            // Nobody hears who else may buy.
            let named = |buyers: &Vec<Value>| buyers.iter().any(|buyer| buyer == user);
            if offers["buyers"].as_array().is_none_or(named) {
                answer["offers"] = offers["offers"].clone();
            }
        }
    }
    let own = app.store.for_user(user).await?;
    answer["summary"] = own.get(SUMMARY).await?.unwrap_or_default();
    Ok(Json(answer))
}

/// Which page a person asks a link to: the payment page of an offer, or their billing details.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wanted {
    #[serde(default)]
    offer: Option<String>,
    #[serde(default)]
    details: bool,
}

/// A one-time link to a page of the payment provider, for the caller only. It is neither stored
/// nor logged.
async fn link_for(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let user = person(&identity)?;
    let known = |offer: &String| {
        (1..=32).contains(&offer.len())
            && offer
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    let (kind, fields) = match serde_json::from_value(body) {
        Ok(Wanted {
            offer: Some(offer),
            details: false,
        }) if known(&offer) => ("payment_link", json!({"user":user,"offer":offer})),
        Ok(Wanted {
            offer: None,
            details: true,
        }) => ("billing_details_link", json!({"user":user})),
        _ => return Ok(Refused::field("offer").into_response()),
    };
    let Some(wire) = Hub::of(&app).wire() else {
        return Ok(Refused::unavailable().into_response());
    };
    Ok(match wire.request(Group::Links, kind, fields).await {
        Err(unanswered) => Refused::unanswered(unanswered).into_response(),
        Ok(answer) if !answer.ok => Refused::of(kind, &answer).into_response(),
        Ok(answer) => match link(&answer.body) {
            Some(link) => Json(link).into_response(),
            None => {
                tracing::error!(kind, "Billing's link is unusable");
                Refused::unavailable().into_response()
            }
        },
    })
}

fn link(body: &Body) -> Option<Value> {
    let url = body.get("url")?.as_str()?;
    let expires_at = body.get("expires_at")?.as_i64()?;
    (url.starts_with("https://") && url.len() <= 2_048 && !url.chars().any(char::is_control))
        .then(|| json!({"url":url,"expires_at":expires_at}))
}

/// The last answer about rates on one connection. The lock is held while billing is asked, so
/// everybody who comes meanwhile waits for the same answer.
#[derive(Default)]
pub(super) struct Rates {
    last: tokio::sync::Mutex<Option<Asked>>,
    /// Rises when prices were, or may have been, saved: what was asked before is outdated.
    saved: AtomicU64,
}

impl Rates {
    pub(super) fn outdated(&self) {
        self.saved.fetch_add(1, Ordering::Relaxed);
    }
}

struct Asked {
    at: Instant,
    /// [`Rates::saved`] before billing was asked.
    saved: u64,
    /// The final prices; the other side is why there are none.
    rates: Result<Vec<Value>, Unanswered>,
}

async fn rates(wire: &Wire) -> Result<Vec<Value>, Unanswered> {
    let came = Instant::now();
    let mut last = wire.rates.last.lock().await;
    let saved = wire.rates.saved.load(Ordering::Relaxed);
    if let Some(last) = last.as_ref().filter(|last| last.saved == saved) {
        // A failure is shared only by those who waited for it.
        if last.at >= came || (last.rates.is_ok() && last.at.elapsed() < RATES_KEPT) {
            return last.rates.clone();
        }
    }
    let rates = ask_rates(wire).await;
    *last = Some(Asked {
        at: Instant::now(),
        saved,
        rates: rates.clone(),
    });
    rates
}

async fn ask_rates(wire: &Wire) -> Result<Vec<Value>, Unanswered> {
    let (_, rates) = pages(wire, "get_rates", "rates", "prices_revision").await?;
    Ok(rates
        .iter()
        .map(|rate| {
            json!({"entry_id":rate["entry_id"],"model":rate["model"],"input":rate["input"],
                "cached_input":rate["cached_input"],"cache_write":rate["cache_write"],
                "output":rate["output"],"long_context":rate["long_context"]})
        })
        .collect())
}

/// All pages of the price list that `kind` asks for, of one revision: the fields of the last
/// page, and the items of all in its field `list`. The revision stands in the field `revision`.
pub(super) async fn pages(
    wire: &Wire,
    kind: &str,
    list: &str,
    revision: &str,
) -> Result<(Body, Vec<Value>), Unanswered> {
    let mut found: Vec<Value> = Vec::new();
    let mut known = None;
    let mut tries = 0;
    for _ in 0..MOST_PAGES {
        let after = found
            .last()
            .map(|item| json!({"entry_id":item["entry_id"],"model":item["model"]}));
        let answer = wire
            .request(Group::Pages, kind, json!({"after":after}))
            .await?;
        if !answer.ok {
            tracing::warn!(kind, error = code(answer.error()), "Refused by billing");
            return Err(Unanswered::NotSent);
        }
        let mut page = answer.body;
        let now = page.get(revision).cloned();
        if known.is_some() && known != now {
            tries += 1;
            if tries >= PAGES_TRIES {
                return Err(Unanswered::NotSent);
            }
            found.clear();
            known = None;
            continue;
        }
        known = now;
        let Some(Value::Array(items)) = page.remove(list) else {
            return Err(Unanswered::Unknown);
        };
        let last = items.is_empty() || page.get("more") != Some(&json!(true));
        found.extend(items);
        if last {
            return Ok((page, found));
        }
    }
    Err(Unanswered::Unknown)
}

/// The published catalog models owners pay for ([`sold`]).
pub(super) async fn open_to_owners(app: &App) -> Result<BTreeSet<(String, String)>> {
    let roster = app.store.models_repository().platform_roster().await?;
    let published = roster.as_ref().and_then(|roster| roster.published());
    Ok(published.map_or_else(BTreeSet::new, |snapshot| sold(&snapshot.entries)))
}

/// Those of `entries` that owners pay for, as catalog entry and provider model. The one place
/// that leaves a model out of the prices people see and of what must have a price.
pub(super) fn sold(entries: &BTreeMap<String, Entry>) -> BTreeSet<(String, String)> {
    entries
        .values()
        .filter(|entry| entry.sold())
        .map(|entry| (entry.id.clone(), entry.upstream_model.clone()))
        .collect()
}

/// The final prices of the published catalog models, in millionths of a dollar per million
/// tokens. A price is kept for every model that ever was published, so the rest is left out.
async fn rates_for(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
) -> Result<Response, ApiError> {
    person(&identity)?;
    let Some(wire) = Hub::of(&app).wire() else {
        return Ok(Refused::unavailable().into_response());
    };
    // On its own: a page that closes must not stop what the others wait for.
    let asked = tokio::spawn(async move { rates(&wire).await }).await;
    let rates = match asked.map_err(anyhow::Error::from)? {
        Ok(rates) => rates,
        // Reading changes nothing, so an unknown result is only one that is missing.
        Err(_) => return Ok(Refused::unavailable().into_response()),
    };
    let published = open_to_owners(&app).await?;
    let open: Vec<&Value> = rates
        .iter()
        .filter(|rate| {
            let text = |name: &str| rate[name].as_str().unwrap_or_default().to_owned();
            published.contains(&(text("entry_id"), text("model")))
        })
        .collect();
    Ok(Json(json!({"rates":open})).into_response())
}

/// The caller as a person with their own account: no guest, widget or agent browser.
fn person(identity: &Value) -> Result<&str, ApiError> {
    let forbidden = || {
        ApiError(
            StatusCode::FORBIDDEN,
            "Billing is for signed-in people".into(),
        )
    };
    if crate::access::identity::CredentialKind::restricted_document(identity)
        || identity["_role"] == "guest"
        || identity["_credential"] == crate::access::identity::TEST_PERSONA
    {
        return Err(forbidden());
    }
    identity["_user_id"]
        .as_str()
        .filter(|user| !user.is_empty())
        .ok_or_else(forbidden)
}

pub fn router() -> Router<App> {
    Router::new()
        .route("/billing", get(summary))
        .route("/billing/link", post(link_for))
        .route("/billing/rates", get(rates_for))
}
