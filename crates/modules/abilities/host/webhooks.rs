//! Private bounded webhook inbox routes. Bearer setup stays in the authenticated human page;
//! the webhook tools are `webagent_native_tools::webhooks`.
use crate::*;
use axum::{
    body::Bytes,
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Response},
    Extension,
};
use webagent_abilities_host::AbilitiesStore;
use webagent_access_host_storage::AccessPolicyStore;
/// The tool logic lives in the native tools crate; the root keeps the HTTP routes.
fn unavailable() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "Receiver unavailable".into())
}
fn decode_token(store: &Store, id: &str, headers: &HeaderMap) -> Result<(Value, String), ApiError> {
    Uuid::parse_str(id).map_err(|_| unavailable())?;
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|v| v.len() <= 1024)
        .ok_or_else(unavailable)?;
    webagent_native_tools::webhooks::verify_token(store, id, token).ok_or_else(unavailable)
}
/// This one bearer-only callback ignores cookies; it has no browser-session or tool authority.
pub async fn receive(
    State(mut app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let (binding, token_digest) = decode_token(&app.store, &id, &headers)?;
    if body.len() > 16384
        || headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_none_or(|v| v.split(';').next() != Some("application/json"))
    {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Bounded JSON body required".into(),
        ));
    }
    let event_id = headers
        .get("x-webhook-event-id")
        .and_then(|v| v.to_str().ok())
        .filter(|v| {
            !v.is_empty()
                && v.len() <= 128
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-:.".contains(&b))
        })
        .ok_or_else(|| {
            ApiError(
                StatusCode::BAD_REQUEST,
                "X-Webhook-Event-ID required".into(),
            )
        })?;
    let payload: Value = serde_json::from_slice(&body)
        .map_err(|_| ApiError(StatusCode::BAD_REQUEST, "Invalid JSON body".into()))?;
    let owner = binding["owner_id"].as_str().ok_or_else(unavailable)?;
    let account = app
        .store
        .account_by_id(owner)
        .await?
        .ok_or_else(unavailable)?;
    if account["generation"] != binding["generation"]
        || !access::Principal::from_account(&account)
            .map_err(|_| unavailable())?
            .active()
    {
        return Err(unavailable());
    }
    app.store = app.store.for_user(owner).await.map_err(|_| unavailable())?;
    app.chat_actor = Some(owner.to_owned());
    app.chat_access = None;
    let record = app
        .store
        .get(&format!("core_webhook:{id}"))
        .await?
        .ok_or_else(unavailable)?;
    let agent = record["artifact"]["agent_id"]
        .as_str()
        .ok_or_else(unavailable)?;
    let access = app
        .store
        .live_access(owner, agent)
        .await
        .map_err(|_| unavailable())?;
    let sid = record["session_id"].as_str().ok_or_else(unavailable)?;
    let run = app
        .store
        .get(&key(
            "run",
            record["updated_by_run"].as_str().ok_or_else(unavailable)?,
        ))
        .await?
        .ok_or_else(unavailable)?;
    let (_, visibility, state) = ability_controls(&app, sid)
        .await
        .map_err(|_| unavailable())?;
    let mode = session_mode(&app, sid).await.map_err(|_| unavailable())?;
    let decision = live_tool_decision(
        &app,
        &access,
        "register_webhook",
        &visibility,
        &state,
        &run["loaded_abilities"],
    )
    .for_execution_mode(&mode);
    if !access.admitted() || decision.permission == access::Permission::Off {
        return Err(unavailable());
    }
    let result = app
        .store
        .core_webhook_ingest(
            &id,
            record["revision"].as_u64().ok_or_else(unavailable)?,
            &token_digest,
            event_id,
            &payload,
        )
        .await
        .map_err(|_| {
            ApiError(
                StatusCode::CONFLICT,
                "Receiver rejected event; check expiry, revision, event identity and quota".into(),
            )
        })?;
    wake::notify_account(&app, wake::Kind::Module).await;
    Ok((StatusCode::ACCEPTED, Json(result)))
}
fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
/// The owner's live receiver record, or "unavailable" for anyone else or a revoked one.
async fn owned_record(app: &App, identity: &Value, id: &str) -> Result<(String, Value), ApiError> {
    Uuid::parse_str(id).map_err(|_| unavailable())?;
    let owner = identity["_user_id"].as_str().ok_or_else(unavailable)?;
    let store = app.store.for_user(owner).await.map_err(|_| unavailable())?;
    let record = store
        .get(&format!("core_webhook:{id}"))
        .await?
        .ok_or_else(unavailable)?;
    if record["artifact"]["deleted"] == true
        || record["artifact"]["expires_at"].as_u64().unwrap_or(0) <= now()
    {
        return Err(unavailable());
    }
    Ok((owner.to_owned(), record))
}

/// The page's own headers: never cached, never framed, never read cross-site (#462).
fn private_page(body: String) -> Response {
    let mut response = Html(body).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    response
}

/// Authenticated human setup is the sole credential projection; browser diagnostics masks
/// data-secret. #462: opening the page changes nothing. "Show the token now (only once)" is a POST
/// that shows it and removes the readable copies in one step; "Make a new token" replaces it.
pub async fn setup(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let (_, record) = owned_record(&app, &identity, &id).await?;
    let label = html_escape(record["artifact"]["name"].as_str().unwrap_or("Webhook"));
    Ok(private_page(format!("<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>Webhook setup</title><link rel=\"stylesheet\" href=\"/web/pages/webhook-setup/setup.css\"><main data-webhook-id=\"{id}\"><h1>{label}</h1><p>Use this app's address with this POST path:</p><code>/api/v3/core/webhook-receive/{id}</code><p>Send Content-Type: application/json and a unique X-Webhook-Event-ID header. JSON bodies are limited to 16 KiB. Event IDs are deduplicated within the retained log.</p><p>The sender needs a private Authorization header. It can be shown once; after that only a new token can be made.</p><section class=\"new-token\"><button type=\"button\" data-show-token>Show the token now (only once)</button> <button type=\"button\" data-new-token>Make a new token</button><div class=\"new-token-result\" role=\"status\" aria-live=\"polite\"></div></section><p>Receiving stores untrusted data. Agent follow-up requires a separately permitted and armed Automation subscription to webhook.received, filtered by webhook_id. Read private data with get_webhook_log.</p></main><script type=\"module\" src=\"/web/pages/webhook-setup/setup.js\"></script></html>")))
}

/// "Show the token now (only once)" (#462): the owner, with the request token and origin the router
/// checks for every POST, gets the readable token in this answer; the readable copies are removed
/// in the same step, so of two presses exactly one gets it. 409 when it was already shown.
pub async fn show_token(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let (owner, _) = owned_record(&app, &identity, &id).await?;
    let store = app
        .store
        .for_user(&owner)
        .await
        .map_err(|_| unavailable())?;
    let Some(token) = store
        .core_webhook_take_setup_token(&id)
        .await
        .map_err(|_| unavailable())?
    else {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "The token was already shown once; make a new token if you no longer have it".into(),
        ));
    };
    Ok(token_answer(&token))
}

/// The one answer that carries a readable token: not cached, not readable cross-site.
fn token_answer(token: &str) -> Response {
    let mut response =
        Json(json!({"header": format!("Authorization: Bearer {token}")})).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    response
}

/// "Make a new token" (#462): the owner, signed in and with the request token and origin the
/// router checks for every POST, gets a new bearer token in this answer only. The record keeps
/// its digest; the old token stops at once. Never logged or stored readable.
pub async fn new_token(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let (owner, record) = owned_record(&app, &identity, &id).await?;
    let account = app
        .store
        .account_by_id(&owner)
        .await?
        .ok_or_else(unavailable)?;
    let expires = record["artifact"]["expires_at"]
        .as_u64()
        .ok_or_else(unavailable)?;
    let token = webagent_native_tools::webhooks::issue_token(
        &app.store,
        &id,
        &owner,
        &account["generation"],
        expires,
    )
    .map_err(|_| unavailable())?;
    let store = app
        .store
        .for_user(&owner)
        .await
        .map_err(|_| unavailable())?;
    store
        .core_webhook_replace_token(&id, &webagent_native_tools::webhooks::token_digest(&token))
        .await
        .map_err(|_| unavailable())?;
    Ok(token_answer(&token))
}
#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    #[tokio::test]
    async fn callback_credentials_are_bound_to_purpose_id_and_expiry() {
        let (_root, app) = crate::runtime_tests::fixture_uninitialized().await;
        let id = uuid();
        let token=URL_SAFE_NO_PAD.encode(app.store.seal(&json!({"purpose":"core-webhook-receiver-v1","webhook_id":id,"owner_id":"admin","expires_at":now()+60})).unwrap());
        let mut headers = HeaderMap::new();
        headers.insert("authorization", format!("Bearer {token}").parse().unwrap());
        assert!(decode_token(&app.store, &id, &headers).is_ok());
        assert!(decode_token(&app.store, &uuid(), &headers).is_err());
        let wrong = URL_SAFE_NO_PAD.encode(
            app.store
                .seal(&json!({"purpose":"search-cursor","webhook_id":id,"expires_at":now()+60}))
                .unwrap(),
        );
        headers.insert("authorization", format!("Bearer {wrong}").parse().unwrap());
        assert!(decode_token(&app.store, &id, &headers).is_err());
        assert_eq!(html_escape("<script>\"&"), "&lt;script&gt;&quot;&amp;");
    }

    /// #462: the setup page shows the stored token once, with its own headers; "Make a new token"
    /// needs the request token, answers the new header once and stops the old token; the two
    /// provider reads answer 410 on GET.
    #[tokio::test]
    async fn setup_shows_the_token_once_and_a_new_token_replaces_it() {
        use axum::body::{to_bytes, Body};
        use axum::http::Request;
        use tower::ServiceExt;
        use webagent_access_host_storage::AccessRepositoryStore;
        use webagent_accounts_host::AccountsStore;
        let (_root, app) = crate::runtime_tests::fixture().await;
        let member = app
            .store
            .create_user_account("webhook-owner", "fixture-only-password-hash")
            .await
            .unwrap();
        let user_id = member["user_id"].as_str().unwrap().to_owned();
        app.store
            .update_account_access(&user_id, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        let account = app.store.account_by_id(&user_id).await.unwrap().unwrap();
        let session = crate::runtime_tests::new_cookie();
        app.store
            .put_account_doc(
                &format!("auth:{}", crate::digest(&json!(session))),
                &json!({"csrf":"fixture-csrf","expires":now()+3600,
                    "generation":account["generation"],"user_id":user_id}),
            )
            .await
            .unwrap();
        let id = crate::uuid();
        let old = webagent_native_tools::webhooks::issue_token(
            &app.store,
            &id,
            &user_id,
            &account["generation"],
            now() + 600,
        )
        .unwrap();
        let owner_store = app.store.for_user(&user_id).await.unwrap();
        owner_store
            .put(
                &format!("core_webhook:{id}"),
                &json!({"id":id,"revision":1,"session_id":"source","artifact":{"name":"Fixture",
                    "expires_at":now()+600,
                    "token_digest":webagent_native_tools::webhooks::token_digest(&old)}}),
            )
            .await
            .unwrap();
        owner_store
            .put(&format!("core_webhook_setup:{id}"), &json!({"token":old}))
            .await
            .unwrap();
        let call = |method: &str, path: String, csrf: Option<&str>| {
            let mut builder = Request::builder()
                .method(method)
                .uri(path)
                .header("cookie", format!("v3_session={session}"));
            if let Some(csrf) = csrf {
                builder = builder.header("x-csrf-token", csrf);
            }
            builder.body(Body::empty()).unwrap()
        };
        let read = |response: axum::response::Response| async move {
            let headers = response.headers().clone();
            let status = response.status();
            let body = to_bytes(response.into_body(), 65536).await.unwrap();
            (status, headers, String::from_utf8_lossy(&body).into_owned())
        };
        let setup = format!("/api/v3/core/webhooks/{id}/setup");
        for _ in 0..2 {
            // Opening the page (prefetch, reload, back) changes nothing and shows no token.
            let (status, headers, page) = read(
                crate::router(app.clone())
                    .oneshot(call("GET", setup.clone(), None))
                    .await
                    .unwrap(),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert!(!page.contains(&old));
            assert!(page.contains("Show the token now (only once)"));
            assert_eq!(headers["cache-control"], "no-store");
            assert_eq!(headers["cross-origin-resource-policy"], "same-origin");
        }
        let show = format!("/api/v3/core/webhooks/{id}/token/show");
        let (status, _, _) = read(
            crate::router(app.clone())
                .oneshot(call("POST", show.clone(), None))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "the request token is required"
        );
        let (status, headers, shown) = read(
            crate::router(app.clone())
                .oneshot(call("POST", show.clone(), Some("fixture-csrf")))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers["cache-control"], "no-store");
        assert!(shown.contains(&old), "the first press shows it");
        let (status, _, again) = read(
            crate::router(app.clone())
                .oneshot(call("POST", show, Some("fixture-csrf")))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(!again.contains(&old), "a second press does not");
        let renew = format!("/api/v3/core/webhooks/{id}/token");
        let (status, _, _) = read(
            crate::router(app.clone())
                .oneshot(call("POST", renew.clone(), None))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "the request token is required"
        );
        let (status, headers, made) = read(
            crate::router(app.clone())
                .oneshot(call("POST", renew, Some("fixture-csrf")))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers["cache-control"], "no-store");
        let header: Value = serde_json::from_str(&made).unwrap();
        let new = header["header"]
            .as_str()
            .unwrap()
            .strip_prefix("Authorization: Bearer ")
            .unwrap()
            .to_owned();
        let record = owner_store
            .get(&format!("core_webhook:{id}"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            record["artifact"]["token_digest"],
            json!(webagent_native_tools::webhooks::token_digest(&new))
        );
        assert!(record["artifact"].get("token").is_none());
        for path in [
            format!("/api/v3/models/me/connections/{}/discover", crate::uuid()),
            format!("/api/v3/models/connections/{}/models", crate::uuid()),
        ] {
            let (status, _, _) = read(
                crate::router(app.clone())
                    .oneshot(call("GET", path, None))
                    .await
                    .unwrap(),
            )
            .await;
            assert_eq!(status, StatusCode::GONE);
        }
    }
}
