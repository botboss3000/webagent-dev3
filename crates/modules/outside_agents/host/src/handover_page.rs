//! The page behind a handover link (docs/outside-agents/handover.md 6.2): the page itself, what
//! it needs to draw the visitor's chat, and what still waits for the person there.
use crate::links::{page as opened_page, Opened};
use anyhow::Result;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Json;
use serde_json::{json, Map, Value};
use sqlx::Row;
use webagent_app_state::{App, State};
use webagent_chat::controls::Viewer;
use webagent_chat_host_storage::chat_config::chat;
use webagent_host_core::ApiError;
use webagent_person_requests::requests::waiting_in;
use webagent_storage_host::StorageStore;

/// The two layouts of the page: a phone's and a wider screen's.
const LAYOUTS: [&str; 2] = ["mobile", "desktop"];
/// The chat files a mounted chat reads.
const FILES: [&str; 8] = [
    "chat-footer.json",
    "chat-header.json",
    "chat-messages.json",
    "chat-scroll.json",
    "chat-session.json",
    "chat-sessions.json",
    "chat-shell.json",
    "screen-wake.json",
];
/// The controls whose addresses the page may use. The others would only be refused.
const CONTROLS: [&str; 15] = [
    "chat.input",
    "chat.send",
    "chat.stop",
    "chat.progress",
    "chat.run-activity",
    "chat.chat-options",
    "chat.attach",
    "mine.time",
    "mine.full_view",
    "mine.copy",
    "mine.collapse",
    "replies.time",
    "replies.full_view",
    "replies.copy",
    "replies.collapse",
];

/// The page is the same for everyone. The link's secret stands after `#`, so it never comes here.
pub(crate) async fn page() -> Response {
    let mut response = match webagent_webapp::pages::web_page("handover/handover.html").await {
        Ok(html) => Html(html).into_response(),
        Err(_) => {
            let text = "This page is unavailable";
            ApiError(StatusCode::INTERNAL_SERVER_ERROR, text.into()).into_response()
        }
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// What the page keeps after "Open": its credential, whose chat it is, and the chat's look.
pub(crate) async fn opened(store: &StorageStore, page: &Opened) -> Result<Value> {
    let link = &page.link;
    let view = store.for_agent(&link.agent_id).await?;
    let agent = sqlx::query("SELECT name,avatar_color,avatar_image FROM agents WHERE id=?")
        .bind(&link.agent_id)
        .fetch_optional(&view.agent_pool)
        .await?
        .map(|row| {
            json!({
                "name": row.get::<String, _>("name"),
                "avatar_color": row.get::<String, _>("avatar_color"),
                "avatar_image": row.get::<String, _>("avatar_image"),
            })
        });
    Ok(json!({
        "credential": page.credential,
        "expires_at": page.expires_at,
        "user_id": link.user_id,
        "session_id": link.session_id,
        "agent_id": link.agent_id,
        "request_id": link.request_id,
        "agent": agent,
        "web_chat": look(store, &link.agent_id).await?,
    }))
}

/// The agent's chat files per layout, with only the controls this page has.
async fn look(store: &StorageStore, agent: &str) -> Result<Value> {
    let chat = chat(store, agent).await?;
    let held = chat.held(&Viewer::visitor()).only(&CONTROLS);
    let mut layouts = Map::new();
    for layout in LAYOUTS {
        let mut files = Map::new();
        for file in FILES {
            if let Some(found) = chat.file(file, layout, &held)? {
                files.insert(file.to_owned(), found.document);
            }
        }
        layouts.insert(layout.to_owned(), Value::Object(files));
    }
    Ok(Value::Object(layouts))
}

/// What waits for the person in the page's chat, or `null`.
pub(crate) async fn waiting(State(app): State<App>, headers: HeaderMap) -> Response {
    let mut response = match asked(&app, &headers).await {
        Ok(body) => Json(body).into_response(),
        Err(error) => error.into_response(),
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn asked(app: &App, headers: &HeaderMap) -> Result<Value, ApiError> {
    let credential = crate::handover::bearer(headers).unwrap_or_default();
    let page = opened_page(&app.store, credential, crate::handover::now())
        .await?
        .ok_or_else(crate::handover::over)?;
    let owner = app.store.for_user(&page.user_id).await?;
    let waiting = waiting_in(&owner, &page.session_id).await?;
    Ok(json!({
        "waiting": waiting.map(|one| json!({"kind": one.kind, "need": one.need})),
    }))
}
