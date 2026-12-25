//! The addresses behind a handover link, and the sign-in of the page a visitor's link opened
//! (docs/outside-agents.md). Looking at a link changes nothing; opening it uses it up.
use crate::links::{look, open, page, visit, Page, Usable};
use anyhow::Result;
use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use webagent_access::identity::{CredentialKind, Identity};
use webagent_access::Principal;
use webagent_accounts_host::AccountsStore;
use webagent_app_state::{App, State};
use webagent_host_core::ApiError;
use webagent_outside_agents::{is_link_token, LinkRefusal, Who, PAGE_PREFIX};
use webagent_storage_host::StorageStore;
use webagent_store_host::store::StoreExt;

const MAX_BODY: usize = 1024;
/// Tries per link and minute; a token has 256 bits, so this only bounds the work.
const TRIES: u32 = 10;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sent {
    token: String,
}

pub(crate) fn now() -> i64 {
    i64::try_from(webagent_host_core::now()).unwrap_or(i64::MAX)
}

/// The routes that need no sign-in: the link is the proof.
pub(crate) fn router() -> Router<App> {
    Router::new()
        .route("/handover", get(crate::handover_page::page))
        .route(
            "/api/v3/handover/waiting",
            get(crate::handover_page::waiting),
        )
        .route("/api/v3/handover/inspect", post(inspect_link))
        .route("/api/v3/handover/visit", post(visit_link))
        .route("/api/v3/handover/open", post(open_link))
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

fn refused(refusal: LinkRefusal) -> Response {
    let status = StatusCode::from_u16(refusal.status()).unwrap_or(StatusCode::GONE);
    let body = json!({"error":refusal.text(),"code":refusal.code()});
    (status, Json(body)).into_response()
}

/// A browser always names its page on a POST; a request without the app's own address is not
/// from a page of this app. A script can name any, so this protects people, not the link.
pub(crate) fn own_page(app: &App, headers: &HeaderMap) -> bool {
    let text = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let (Some(origin), Some(host)) = (text(header::ORIGIN), text(header::HOST)) else {
        return false;
    };
    origin == format!("https://{host}") || (!app.secure && origin == format!("http://{host}"))
}

/// Count one try of a link; the refusal when it has been tried too often this minute.
async fn too_often(app: &App, token: &str) -> Option<Response> {
    // An address without the form of a link costs no lookup and needs no count.
    if !is_link_token(token) {
        return None;
    }
    let key = format!(
        "handover:{}",
        webagent_outside_agents::hex(&crate::store::digest(token))
    );
    let at = webagent_host_core::now();
    if app.login_attempts.hit(key.clone(), TRIES, 60, at).await {
        return None;
    }
    let wait = app.login_attempts.retry_after(&key, TRIES, at).await.max(1);
    let body =
        json!({"error":"Too many tries. Wait a moment and try again.","code":"rate_limited"});
    let mut response = (StatusCode::TOO_MANY_REQUESTS, Json(body)).into_response();
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, wait.into());
    Some(response)
}

/// The checks every one of the three addresses starts with, then its own answer.
async fn answer<F>(app: &App, headers: &HeaderMap, token: &str, work: F) -> Response
where
    F: std::future::Future<Output = Result<Result<Value, LinkRefusal>>>,
{
    if !own_page(app, headers) {
        return ApiError(StatusCode::FORBIDDEN, "Invalid request origin".into()).into_response();
    }
    if let Some(response) = too_often(app, token).await {
        return response;
    }
    let mut response = match work.await {
        Ok(Ok(body)) => Json(body).into_response(),
        Ok(Err(refusal)) => refused(refusal),
        Err(error) => ApiError::from(error).into_response(),
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn inspect_link(
    State(app): State<App>,
    headers: HeaderMap,
    Json(sent): Json<Sent>,
) -> Response {
    let work = inspect(&app.store, &sent.token, now());
    answer(&app, &headers, &sent.token, work).await
}

async fn visit_link(
    State(app): State<App>,
    headers: HeaderMap,
    Json(sent): Json<Sent>,
) -> Response {
    let work = visited(&app.store, &sent.token, now());
    answer(&app, &headers, &sent.token, work).await
}

async fn open_link(State(app): State<App>, headers: HeaderMap, Json(sent): Json<Sent>) -> Response {
    let work = opened(&app.store, &sent.token, now());
    answer(&app, &headers, &sent.token, work).await
}

async fn visited(
    store: &StorageStore,
    token: &str,
    now: i64,
) -> Result<Result<Value, LinkRefusal>> {
    Ok(match visit(store, token, now).await? {
        Ok(page) => Ok(crate::handover_page::opened(store, &page).await?),
        Err(refusal) => Err(refusal),
    })
}

async fn opened(store: &StorageStore, token: &str, now: i64) -> Result<Result<Value, LinkRefusal>> {
    Ok(open(store, token, now)
        .await?
        .map(|link| json!({"session_id": link.session_id})))
}

/// What the page shows before the button is pressed. For a person with an account it says only
/// that: nobody has signed in yet.
pub(crate) async fn inspect(
    store: &StorageStore,
    token: &str,
    now: i64,
) -> Result<Result<Value, LinkRefusal>> {
    let usable = match look(store, token, now).await? {
        Ok(usable) => usable,
        Err(refusal) => return Ok(Err(refusal)),
    };
    Ok(Ok(match usable.link.who {
        Who::Account => json!({"who":"account","state":"waiting"}),
        Who::Visitor => {
            let Usable {
                link,
                connection,
                request,
            } = usable;
            json!({
                "who": "visitor",
                "state": "waiting",
                "agent_name": agent_name(store, &link.agent_id).await?,
                "outside_name": connection.client.name,
                "outside_host": connection.client.host,
                "outside_checked": connection.client.checked,
                "kind": request.request.kind,
                "need": request.request.need,
                "expires_at": link.expires_at,
            })
        }
    }))
}

async fn agent_name(store: &StorageStore, agent: &str) -> Result<Option<String>> {
    let view = store.for_agent(agent).await?;
    Ok(sqlx::query_scalar("SELECT name FROM agents WHERE id=?")
        .bind(agent)
        .fetch_optional(&view.agent_pool)
        .await?)
}

pub(crate) fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

/// The answer once a page's time, chat or connection has ended.
pub(crate) fn over() -> ApiError {
    ApiError(
        StatusCode::UNAUTHORIZED,
        "This page has ended. Ask your assistant for a new link.".into(),
    )
}

/// Whether the request says it comes from an opened handover page.
#[must_use]
pub fn from_page(headers: &HeaderMap) -> bool {
    bearer(headers).is_some_and(|token| token.starts_with(PAGE_PREFIX))
}

/// Sign the request of an opened handover page in: as its visitor, for its one chat, on the
/// routes the page has (`route_open`, decided by the app's route table).
pub async fn page_bearer(
    app: &App,
    request: &mut Request,
    route_open: bool,
) -> Result<(), ApiError> {
    if request.headers().contains_key(header::ORIGIN) && !own_page(app, request.headers()) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Invalid request origin".into(),
        ));
    }
    // Owned, because a borrowed request may not be held over the waits below.
    let credential = bearer(request.headers()).unwrap_or_default().to_owned();
    let path = request.uri().path().to_owned();
    let page = page(&app.store, &credential, now())
        .await?
        .ok_or_else(over)?;
    if !route_open {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Not available on this page".into(),
        ));
    }
    let mut caller = app.clone();
    caller.store = app.store.for_user(&page.user_id).await?;
    if !in_chat(&caller, &page, &path).await? {
        return Err(ApiError(StatusCode::NOT_FOUND, "Session not found".into()));
    }
    let account = app
        .store
        .account_by_id(&page.user_id)
        .await?
        .ok_or_else(over)?;
    let principal = Principal::from_account(&account).map_err(|_| over())?;
    let identity = Arc::new(Identity {
        username: account["username"].as_str().unwrap_or_default().to_owned(),
        generation: page.generation.clone(),
        // Checked in full on every request.
        auth_epoch: None,
        kind: CredentialKind::HandoverPage,
        credential_key: page.key.clone(),
        credential_record: Vec::new(),
        agent_id: Some(page.agent_id.clone()),
        principal,
    });
    let document = json!({
        "generation": page.generation,
        "expires": page.expires_at,
        "_auth_key": page.key,
        "_user_id": page.user_id,
        "_role": identity.effective_role(),
        "_tier_id": account["tier_id"],
        "_access_revision": account["access_revision"],
        "_credential": identity.kind.name(),
        (webagent_app_state::PAGE_CHAT): page.session_id,
    });
    caller.identity = Some(identity.clone());
    request.extensions_mut().insert(caller);
    request.extensions_mut().insert(identity);
    request.extensions_mut().insert(document);
    Ok(())
}

/// Whether `path` is about the page's own chat. The Git routes name the chat in their body,
/// which their handlers compare (`webagent_app_state::page_chat`).
async fn in_chat(caller: &App, page: &Page, path: &str) -> Result<bool> {
    let path = path.strip_prefix("/api/v3").unwrap_or(path);
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    let own = |sid: &Value| sid.as_str() == Some(page.session_id.as_str());
    Ok(match parts.as_slice() {
        ["sessions", sid, ..]
        | ["core", "vault", sid, ..]
        | ["outside-agents", "chats", sid, ..] => *sid == page.session_id,
        ["runs", id, ..] => caller
            .store
            .get(&format!("run:{id}"))
            .await?
            .is_some_and(|run| own(&run["session_id"])),
        ["approvals", id, ..] => caller
            .store
            .runs_with_status(&["waiting_approval"])
            .await?
            .iter()
            .any(|run| run["pending"]["id"] == *id && own(&run["session_id"])),
        ["git-hosts", ..] => true,
        _ => false,
    })
}

/// The page behind an open event stream, checked again: `generation` and `expires` as a
/// sign-in record has them, or none when the page has ended.
pub async fn page_record(store: &StorageStore, key: &str) -> Option<Value> {
    let page = crate::links::live_page(store, key, now()).await.ok()??;
    Some(json!({"generation": page.generation, "expires": page.expires_at}))
}
