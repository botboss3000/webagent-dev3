//! What the agent asks of the browser on the person's page (docs/browser-page.md, "The agent in
//! this browser"). The run leaves each call for one person and one agent; an open page of the app
//! waits here for the next one, takes it, does it in its own browser and sends the result. Only
//! a page that is signed in as that person, with that agent, sees it.
use crate::limiter::{waits, Counts};
use crate::{admitted, Caller};
use axum::extract::Extension;
use axum::http::{header, HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::Instant;
use webagent_access::browser_choice::{effective, Browser};
use webagent_app_state::App;
use webagent_browser::limits::Limits;
use webagent_browser::{open, page as rules, stale, POLL_SECS};
use webagent_chat_host_storage::shared_chat::SharedChatStore;
use webagent_host_core::{now, ApiError};
use webagent_store_host::own_messages::newest_own_message;
use webagent_store_host::store::StoreExt;
use webagent_store_host::Store;

/// The largest result, as for the browser extension.
const MAX_RESULT: usize = 200_000;
/// How long a call nobody waits for any more is kept before a page that asks for work removes it.
const STALE_KEPT_SECS: u64 = 60;

pub(crate) fn text<'a>(input: &'a Value, field: &str, most: usize) -> Result<&'a str, ApiError> {
    input[field]
        .as_str()
        .filter(|text| {
            (1..=most).contains(&text.len())
                && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        .ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, format!("{field} is missing")))
}

fn gone() -> ApiError {
    ApiError(
        StatusCode::CONFLICT,
        "This is no longer asked of this page".into(),
    )
}

/// Whether the agent's tools work in this browser at all: Browser Control's setting says so.
async fn in_use(app: &App, agent: &str) -> anyhow::Result<bool> {
    let store = app.store.for_agent(agent).await?;
    Ok(effective(&store.agent_abilities_for(agent).await?) == Browser::Page)
}

/// The person's newest message in the chat, `{seq, age}` with its age in seconds, or null. Who took
/// control of a tab gives it back with a message, which may come from another window or device than
/// the one with the tab. Its absence holds nothing up: the button is always there.
async fn spoke(app: &App, user: &str, session: &str) -> Value {
    let read = async {
        let owner = app.store.shared_standing(session, user).await?;
        let owner = owner.map_or_else(|| user.to_owned(), |(owner, _, _)| owner);
        let store = app.store.for_user(&owner).await?;
        newest_own_message(&store, session, user).await
    };
    match read.await {
        Ok(Some((seq, at))) => json!({"seq":seq,"age":now().saturating_sub(at)}),
        _ => Value::Null,
    }
}

/// Changes the call `key` with `change` when it still is as `expected`, as one step in the store: the
/// run that waits for it takes it away in another process. The changed call, or `None`.
pub async fn change(
    store: &Store,
    key: &str,
    expected: impl FnOnce(&Value) -> bool,
    change: impl FnOnce(&mut Value),
) -> anyhow::Result<Option<Value>> {
    store
        .update(key, |stored| match stored {
            Some(mut call) if expected(&call) => {
                change(&mut call);
                (Some(call.clone()), Some(call))
            }
            other => (other, None),
        })
        .await
}

/// Gives the page that asks with `asks` the next call, if there is one for it ([`rules::offered_to`]).
/// It is only offered: the page takes it with [`ack`] before it does anything.
async fn next(app: &App, user: &str, agent: &str, asks: &Value) -> anyhow::Result<Option<Value>> {
    let prefix = rules::calls(user, agent);
    if app.store.list(&prefix).await?.is_empty() {
        return Ok(None);
    }
    let _guard = app.gate.lock().await;
    let seen = app.store.get(&rules::seen(user, agent)).await?;
    let seen = seen.unwrap_or(Value::Null);
    let at = now();
    for call in app.store.list(&prefix).await? {
        let key = format!("{prefix}{}", call["id"].as_str().unwrap_or(""));
        if stale(&call, at) {
            // The tool that waits for it says how it ended, and reads it for that first.
            if stale(&call, at.saturating_sub(STALE_KEPT_SECS)) {
                app.store.delete(&key).await?;
            }
        } else if open(&call, at) && rules::offered_to(&call, asks, &seen, at) {
            let offer = |call: &mut Value| {
                call["state"] = json!("offered");
                call["offered"] = json!(at);
                call["page"] = asks["page"].clone();
            };
            // The run may have ended its wait since the list was read.
            let Some(call) = change(&app.store, &key, |call| open(call, at), offer).await? else {
                continue;
            };
            return Ok(Some(
                json!({"id":call["id"],"session":call["session"],"args":call["args"],
                "sites":call["sites"],"blocked":call["blocked"],"ask_sites":call["ask_sites"],"look":call["look"],
                "view_only":call["view_only"]}),
            ));
        }
    }
    Ok(None)
}

/// Waits up to 25 seconds for the agent's next call. `off` tells the page that the agent works in
/// another browser, so it need not ask again.
pub(crate) async fn wait(
    Extension(app): Caller,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let asker = admitted(&app, &headers).await?;
    let _place = if asker.visitor {
        let waiting = Counts::waiting(&asker.user, &asker.owner, &Limits::live().visitors.each);
        let Some(place) = waits().place(&waiting, false) else {
            return Err(ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "Too many windows wait for the agent at once".into(),
            ));
        };
        Some(place)
    } else {
        None
    };
    let (user, agent) = (asker.user, asker.agent.as_str());
    text(&input, "page", 64)?;
    if !in_use(&app, agent).await? {
        return Ok(Json(json!({"off":true})));
    }
    {
        let _guard = app.gate.lock().await;
        let key = rules::seen(&user, agent);
        let mut seen = app.store.get(&key).await?.unwrap_or_else(|| json!({}));
        seen["seen"] = json!(now());
        app.store.put(&key, &seen).await?;
    }
    let until = Instant::now() + Duration::from_secs(POLL_SECS);
    loop {
        if let Some(mut call) = next(&app, &user, agent, &input).await? {
            call["spoke"] = spoke(&app, &user, call["session"].as_str().unwrap_or("")).await;
            return Ok(Json(json!({"call":call})));
        }
        if Instant::now() >= until {
            return Ok(Json(json!({"call":null})));
        }
        tokio::select! {
            () = app.stop.cancelled() => return Ok(Json(json!({"call":null}))),
            () = tokio::time::sleep(Duration::from_millis(rules::LOOK_MS)) => {}
        }
    }
}

/// Takes the call offered to this page, so that only one page does it. A page asks again right
/// before it does something the person took time to agree to, and while it waits for them to give the
/// tab back: refused when the run no longer waits. Answers with what they wrote last ([`spoke`]).
pub(crate) async fn ack(
    Extension(app): Caller,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let asker = admitted(&app, &headers).await?;
    let (user, agent) = (asker.user, asker.agent.as_str());
    let (page, id) = (text(&input, "page", 64)?, text(&input, "id", 64)?);
    let key = format!("{}{id}", rules::calls(&user, agent));
    let guard = app.gate.lock().await;
    let at = now();
    let mine = |call: &Value| {
        call["page"] == page
            && call["cancelled"] != true
            && match call["state"].as_str() {
                Some("offered") => !open(call, at),
                Some("claimed") => !stale(call, at),
                _ => false,
            }
    };
    let take = |call: &mut Value| {
        call["state"] = json!("claimed");
        call["claimed"] = json!(at);
    };
    let call = change(&app.store, &key, mine, take)
        .await?
        .ok_or_else(gone)?;
    let key = rules::seen(&user, agent);
    let session = call["session"].as_str().unwrap_or("");
    let noted = async {
        let mut seen = app.store.get(&key).await?.unwrap_or(Value::Null);
        rules::took(&mut seen, page, session, at);
        app.store.put(&key, &seen).await
    };
    // The page has the call now, whatever becomes of this note, which only says whom to ask first next time:
    // an error here would make the page drop a call that no other one may do.
    let _ = noted.await;
    drop(guard);
    Ok(Json(
        json!({"taken":true,"spoke":spoke(&app, &user, session).await}),
    ))
}

/// The app's address as this page has it open, which a browser names on every `POST`; `None` when
/// it is not the address the request came to. The installed app and an address move have another
/// one than the server's setting says.
fn opened_at(headers: &HeaderMap, secure: bool) -> Option<&str> {
    let text = |name| headers.get(name).and_then(|value| value.to_str().ok());
    text(header::ORIGIN).filter(|origin| {
        webagent_accounts::valid_origin(Some(origin), text(header::HOST).unwrap_or(""), secure)
    })
}

/// The outcome of a call this page took: `output`, or `error` with `started` when the website may
/// already have been touched.
pub(crate) async fn result(
    Extension(app): Caller,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let asker = admitted(&app, &headers).await?;
    let (user, agent) = (asker.user, asker.agent.as_str());
    let (page, id) = (text(&input, "page", 64)?, text(&input, "id", 64)?);
    if serde_json::to_vec(&input["output"]).map_or(0, |bytes| bytes.len()) > MAX_RESULT {
        return Err(ApiError(
            StatusCode::PAYLOAD_TOO_LARGE,
            "The result is too long".into(),
        ));
    }
    let key = format!("{}{id}", rules::calls(&user, agent));
    let _guard = app.gate.lock().await;
    let mine = |call: &Value| call["state"] == "claimed" && call["page"] == page;
    let end = |call: &mut Value| {
        if let Some(error) = input["error"].as_str() {
            call["state"] = json!("failed");
            call["error"] = json!(error.chars().take(500).collect::<String>());
            call["started"] = json!(input["started"] == true);
            call["kind"] = json!(rules::trouble(&input["kind"]));
        } else {
            call["state"] = json!("replied");
            call["output"] = input["output"].clone();
            call["origin"] = json!(opened_at(&headers, app.secure));
        }
    };
    change(&app.store, &key, mine, end)
        .await?
        .ok_or_else(gone)?;
    Ok(Json(json!({"accepted":true})))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn a_link_uses_the_address_the_page_has_open() {
        let headers = |origin: &str, host: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::ORIGIN, origin.parse().unwrap());
            headers.insert(header::HOST, host.parse().unwrap());
            headers
        };
        let installed = headers("http://127.0.0.1:4567", "127.0.0.1:4567");
        assert_eq!(opened_at(&installed, false), Some("http://127.0.0.1:4567"));
        let hosted = headers("https://app.example", "app.example");
        assert_eq!(opened_at(&hosted, true), Some("https://app.example"));
        let foreign = headers("https://other.example", "app.example");
        assert_eq!(opened_at(&foreign, true), None);
        assert_eq!(opened_at(&HeaderMap::new(), false), None);
    }
}
