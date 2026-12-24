//! Session callback creation, owner-scoped management and bounded delivery.
use axum::Json;
use serde_json::{json, Value};
use sqlx::Row;
use std::{net::SocketAddr, sync::OnceLock, time::Duration};
use tokio::sync::Notify;
use webagent_accounts_host::AccountsStore;
use webagent_notifications::{callback_storage, callbacks};

use crate::{access, bad, conflict, now, Api, ApiError, App};

static CALLBACK_WAKE: OnceLock<Notify> = OnceLock::new();

fn wake_signal() -> &'static Notify {
    CALLBACK_WAKE.get_or_init(Notify::new)
}

/// Validates a callback destination against the exact-host HTTPS policy.
fn validate_url(input: &str, settings: &callbacks::Settings) -> Result<reqwest::Url, &'static str> {
    if !settings.available() || input.len() > callbacks::MAX_ADDRESS_BYTES {
        return Err("callbacks are unavailable");
    }
    let url = reqwest::Url::parse(input).map_err(|_| "callback address is invalid")?;
    if url.scheme() != "https"
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err("callback address is not allowed");
    }
    let host = url.host_str().ok_or("callback address is invalid")?;
    if !settings.allowed_hosts.iter().any(|allowed| allowed == host) {
        return Err("callback host is not allowed");
    }
    Ok(url)
}

/// Accepts DNS results only when every resolved address is globally public.
fn all_public(addresses: &[std::net::IpAddr]) -> bool {
    !addresses.is_empty()
        && addresses
            .iter()
            .all(|address| webagent_platform::egress::public(*address))
}

/// Version prefix of the delivery signature header.
const SIGNATURE_PREFIX: &str = concat!("v1", "=");

/// Signs the timestamp, event ID, and exact request body with HMAC-SHA256.
fn signature(secret: &[u8], timestamp: &str, event_id: &str, body: &[u8]) -> String {
    let message = callbacks::signature_message(timestamp, event_id, body);
    format!(
        "{SIGNATURE_PREFIX}{}",
        hex::encode(webagent_accounts::hmac_sha256(secret, &message))
    )
}

/// The refusal for a caller who may not manage callbacks.
fn denied() -> ApiError {
    ApiError(
        axum::http::StatusCode::FORBIDDEN,
        "Callback access denied".into(),
    )
}

/// Admits only an active administrator owner acting as a person or messaging bearer.
fn owner_identity<'a>(
    identity: Option<&'a access::identity::Identity>,
    current_user: &str,
) -> Result<&'a access::identity::Identity, ApiError> {
    let identity = identity.ok_or_else(denied)?;
    if !identity.admin_power()
        || !identity.kind_matches_account()
        || !matches!(
            identity.kind,
            access::identity::CredentialKind::Person
                | access::identity::CredentialKind::MessagingBearer
        )
        || !identity.principal.active()
        || identity.user_id() != current_user
    {
        return Err(denied());
    }
    Ok(identity)
}

/// A callback request validated before session creation writes any data.
pub(crate) struct PreparedCallback {
    url: reqwest::Url,
    expires_at: i64,
    owner_user: String,
    owner_instance: String,
    owner_revision: i64,
    credential_kind: String,
    settings: callbacks::Settings,
}

/// Validates callback permissions, policy, URL and expiry before creating a session.
pub(crate) fn prepare(
    app: &App,
    request: Option<&Value>,
) -> Result<Option<PreparedCallback>, ApiError> {
    let Some(value) = request.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let request: callbacks::CreateRequest =
        serde_json::from_value(value.clone()).map_err(|_| bad("Invalid callback request"))?;
    let identity = owner_identity(app.identity.as_deref(), app.store.current_user_id())?;
    let owner_instance = identity.generation.trim();
    let owner_revision = identity.auth_epoch.ok_or_else(|| {
        ApiError(
            axum::http::StatusCode::FORBIDDEN,
            "Callback access denied".into(),
        )
    })?;
    if owner_instance.is_empty() {
        return Err(ApiError(
            axum::http::StatusCode::FORBIDDEN,
            "Callback access denied".into(),
        ));
    }
    let settings = callbacks::Settings::live();
    let url = validate_url(&request.url, &settings).map_err(bad)?;
    let expires_in = callbacks::expiry_seconds(&request, &settings).map_err(bad)?;
    let expires_at = now()
        .checked_add(expires_in)
        .and_then(|value| i64::try_from(value).ok())
        .ok_or_else(|| bad("Invalid callback expiration"))?;
    Ok(Some(PreparedCallback {
        url,
        expires_at,
        owner_user: identity.user_id().to_owned(),
        owner_instance: owner_instance.to_owned(),
        owner_revision,
        credential_kind: identity.kind.name().to_owned(),
        settings,
    }))
}

/// Persists the secret once and returns it only in the session-creation response.
pub(crate) async fn create(
    app: &App,
    session_id: &str,
    prepared: &PreparedCallback,
) -> Result<Value, ApiError> {
    let id = crate::uuid();
    let secret = callbacks::new_secret();
    let sealed = app
        .store
        .seal(&json!({"url":prepared.url.as_str(),"secret":secret}))
        .map_err(ApiError::from)?;
    let inserted = callback_storage::create(
        &app.store.app_pool,
        &id,
        session_id,
        &prepared.owner_user,
        &prepared.owner_instance,
        prepared.owner_revision,
        &prepared.credential_kind,
        prepared.expires_at,
        now() as i64,
        &sealed,
        prepared.settings.max_active,
    )
    .await
    .map_err(anyhow::Error::from)
    .map_err(ApiError::from)?;
    if !inserted {
        return Err(conflict("A callback already exists for this session"));
    }
    wake_signal().notify_one();
    Ok(json!({"id":id,"secret":secret,"expires_at":prepared.expires_at}))
}

/// Reads redacted callback status, counts and receipts for the owning account only.
pub(crate) async fn get_session(app: App, session_id: String) -> Api {
    owner_identity(app.identity.as_deref(), app.store.current_user_id())?;
    let row = callback_storage::get(&app.store.app_pool, &session_id)
        .await
        .map_err(anyhow::Error::from)
        .map_err(ApiError::from)?
        .ok_or_else(|| {
            ApiError(
                axum::http::StatusCode::NOT_FOUND,
                "Callback not found".into(),
            )
        })?;
    let owner: String = row.try_get("owner_user").map_err(anyhow::Error::from)?;
    if owner != app.store.current_user_id() {
        return Err(ApiError(
            axum::http::StatusCode::NOT_FOUND,
            "Callback not found".into(),
        ));
    }
    let id: String = row.try_get("id").map_err(anyhow::Error::from)?;
    let counts = sqlx::query(
        "SELECT status,count(*) AS count FROM notification_delivery WHERE callback_id=? GROUP BY status",
    )
    .bind(&id)
    .fetch_all(&app.store.app_pool)
    .await
    .map_err(anyhow::Error::from)?;
    let mut count_view = json!({"pending":0,"sending":0,"delivered":0,"failed":0,"cancelled":0});
    for count in counts {
        let status: String = count.try_get("status").map_err(anyhow::Error::from)?;
        let total: i64 = count.try_get("count").map_err(anyhow::Error::from)?;
        count_view[status] = json!(total);
    }
    let receipts = callback_storage::receipts(&app.store.app_pool, &id)
        .await
        .map_err(anyhow::Error::from)?;
    let status_text: String = row.try_get("status").map_err(anyhow::Error::from)?;
    let expires_at: i64 = row.try_get("expires_at").map_err(anyhow::Error::from)?;
    Ok(Json(json!({
        "id":id,
        "status":status_text,
        "expires_at":expires_at,
        "counts":count_view,
        "receipts":receipts
    })))
}

/// Deletes the caller's callback and cancels its queued deliveries.
pub(crate) async fn delete_session(app: App, session_id: String) -> Api {
    owner_identity(app.identity.as_deref(), app.store.current_user_id())?;
    if let Some(row) = callback_storage::get(&app.store.app_pool, &session_id)
        .await
        .map_err(anyhow::Error::from)?
    {
        let owner: String = row.try_get("owner_user").map_err(anyhow::Error::from)?;
        if owner != app.store.current_user_id() {
            return Err(ApiError(
                axum::http::StatusCode::NOT_FOUND,
                "Callback not found".into(),
            ));
        }
    }
    callback_storage::delete(&app.store.app_pool, &session_id, now() as i64)
        .await
        .map_err(anyhow::Error::from)?;
    Ok(Json(json!({"deleted":true})))
}

/// Wakes the dispatcher after a relay pass publishes callback events.
pub(crate) fn wake() {
    wake_signal().notify_one();
}

/// Runs the single bounded session callback dispatcher.
pub(crate) async fn dispatcher(app: App) {
    loop {
        if app.stop.is_cancelled() {
            return;
        }
        let settings = callbacks::Settings::live();
        if !settings.available() {
            tokio::select! {
                _ = app.stop.cancelled() => return,
                _ = wake_signal().notified() => {},
                _ = tokio::time::sleep(callbacks::disabled_wait()) => {},
            }
            continue;
        }
        if callback_storage::recover_stale(
            &app.store.app_pool,
            now() as i64,
            settings.max_attempts,
            settings.disable_after_failed_events,
        )
        .await
        .is_err()
        {
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        }
        match callback_storage::claim_due(&app.store.app_pool, now() as i64).await {
            Ok(Some(delivery)) => {
                deliver_one(&app, delivery, &settings).await;
                continue;
            }
            Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
            Ok(None) => {}
        }
        let wait = match callback_storage::next_due(&app.store.app_pool).await {
            Ok(Some(at)) => Duration::from_secs(
                u64::try_from(at.saturating_sub(now() as i64))
                    .unwrap_or(0)
                    .min(300),
            ),
            Ok(None) | Err(_) => callbacks::disabled_wait(),
        };
        tokio::select! {
            _ = app.stop.cancelled() => return,
            _ = wake_signal().notified() => {},
            _ = tokio::time::sleep(wait) => {},
        }
    }
}

/// Whether the account that created a callback is still the same active administrator, unchanged
/// since then, and still holds the session. `auth_epoch` is a column of the account row, not a
/// field of the account record, so it is read from the accounts repository.
async fn owner_still_authorized(
    app: &App,
    owner_user: &str,
    owner_instance: &str,
    owner_revision: i64,
    session_id: &str,
) -> bool {
    async {
        let account = app.store.account_by_id(owner_user).await.ok().flatten()?;
        let epoch = app
            .store
            .accounts_repository()
            .auth_epoch(owner_user)
            .await
            .ok()
            .flatten()?;
        let principal = access::Principal::from_account(&account).ok()?;
        if !principal.active()
            || !principal.administrator()
            || account["generation"].as_str() != Some(owner_instance)
            || epoch != owner_revision
        {
            return None;
        }
        let owner_store = app.store.for_user(owner_user).await.ok()?;
        owner_store
            .get(&format!("session:{session_id}"))
            .await
            .ok()
            .flatten()
    }
    .await
    .is_some()
}

/// Rechecks ownership, pins public DNS answers and records one bounded attempt.
async fn deliver_one(
    app: &App,
    delivery: callback_storage::Delivery,
    settings: &callbacks::Settings,
) {
    let now_at = now() as i64;
    let authorized = owner_still_authorized(
        app,
        &delivery.owner_user,
        &delivery.owner_instance,
        delivery.owner_revision,
        &delivery.session_id,
    )
    .await;
    if !authorized {
        let _ = callback_storage::revoke(&app.store.app_pool, &delivery.callback_id, now_at).await;
        return;
    }
    let latest = callback_storage::get(&app.store.app_pool, &delivery.session_id)
        .await
        .ok()
        .flatten();
    let Some(latest) = latest else {
        return;
    };
    if latest.try_get::<String, _>("status").ok().as_deref() != Some("active")
        || latest.try_get::<i64, _>("expires_at").unwrap_or(0) <= now_at
    {
        return;
    }
    let callback = match app.store.unseal(&delivery.sealed) {
        Ok(value) => value,
        Err(_) => {
            let _ =
                callback_storage::revoke(&app.store.app_pool, &delivery.callback_id, now_at).await;
            return;
        }
    };
    let url = match validate_url(callback["url"].as_str().unwrap_or(""), settings) {
        Ok(url) => url,
        Err(_) => {
            record_failure(app, &delivery, settings, None).await;
            return;
        }
    };
    let timestamp = now().to_string();
    let payload: Value = serde_json::from_str(&delivery.payload).unwrap_or(Value::Null);
    let body_value = json!({
        "event_id":delivery.event_id,
        "seq":delivery.event_seq,
        "type":delivery.event_type,
        "session_id":delivery.session_id,
        "run_id":delivery.run_id,
        "agent_id":delivery.agent_id,
        "status":payload["status"],
        "created_at":delivery.created_at,
        "schema_version":payload["schema_version"]
    });
    let Ok(body) = serde_json::to_vec(&body_value) else {
        record_failure(app, &delivery, settings, None).await;
        return;
    };
    let secret = callback["secret"].as_str().unwrap_or("").as_bytes();
    let signature = signature(secret, &timestamp, &delivery.event_id, &body);
    let status = send(
        &url,
        &body,
        &delivery.event_id,
        &timestamp,
        &signature,
        settings,
    )
    .await;
    let http_status = status.ok();
    record_failure_or_success(app, &delivery, settings, http_status).await;
}

/// Sends directly to the checked DNS results without environment proxies or redirects.
async fn send(
    url: &reqwest::Url,
    body: &[u8],
    event_id: &str,
    timestamp: &str,
    signature: &str,
    settings: &callbacks::Settings,
) -> anyhow::Result<u16> {
    let host = url
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("callback host missing"))?;
    let addresses: Vec<SocketAddr> =
        tokio::time::timeout(Duration::from_secs(3), tokio::net::lookup_host((host, 443)))
            .await??
            .collect();
    if !all_public(&addresses.iter().map(SocketAddr::ip).collect::<Vec<_>>()) {
        anyhow::bail!("callback address refused");
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(settings.timeout_seconds))
        .resolve_to_addrs(host, &addresses)
        .build()?;
    let mut response = client
        .post(url.clone())
        .header("content-type", "application/json")
        .header("X-WebAgent-Event-Id", event_id)
        .header("X-WebAgent-Timestamp", timestamp)
        .header("X-WebAgent-Signature", signature)
        .body(body.to_vec())
        .send()
        .await?;
    let status = response.status().as_u16();
    let mut read = 0usize;
    while let Some(chunk) = response.chunk().await? {
        read = read.saturating_add(chunk.len());
        if read >= 1024 {
            break;
        }
    }
    Ok(status)
}

async fn record_failure(
    app: &App,
    delivery: &callback_storage::Delivery,
    settings: &callbacks::Settings,
    status: Option<u16>,
) {
    let retry = callbacks::retry_at(delivery.attempt, now() as i64, settings);
    let _ = callback_storage::finish_attempt(
        &app.store.app_pool,
        delivery,
        now() as i64,
        status,
        retry,
        settings.disable_after_failed_events,
    )
    .await;
}

async fn record_failure_or_success(
    app: &App,
    delivery: &callback_storage::Delivery,
    settings: &callbacks::Settings,
    status: Option<u16>,
) {
    let retry = if status.is_some_and(|value| (200..300).contains(&value)) {
        None
    } else {
        callbacks::retry_at(delivery.attempt, now() as i64, settings)
    };
    let _ = callback_storage::finish_attempt(
        &app.store.app_pool,
        delivery,
        now() as i64,
        status,
        retry,
        settings.disable_after_failed_events,
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled_settings() -> callbacks::Settings {
        callbacks::Settings {
            enabled: true,
            allowed_hosts: vec!["hooks.example.com".into()],
            ..callbacks::Settings::default()
        }
    }

    #[test]
    fn callback_url_accepts_exact_https_host_and_rejects_other_destinations() {
        let settings = enabled_settings();
        assert_eq!(
            validate_url("https://hooks.example.com/hook", &settings)
                .unwrap()
                .host_str(),
            Some("hooks.example.com")
        );
        for input in [
            "http://hooks.example.com/hook",
            "https://hooks.example.com:444/hook",
            concat!("https://user", "@hooks.example.com/hook"),
            concat!("https://user", ":", "secret@hooks.example.com/hook"),
            "https://hooks.example.com/hook#part",
            "https://sub.hooks.example.com/hook",
        ] {
            assert!(validate_url(input, &settings).is_err(), "{input}");
        }
        assert!(validate_url(
            &format!("https://hooks.example.com/{}", "a".repeat(2000)),
            &settings
        )
        .is_err());
        assert!(validate_url(
            "https://hooks.example.com/hook",
            &callbacks::Settings::default()
        )
        .is_err());
    }

    #[test]
    fn callback_dns_requires_every_answer_to_be_public() {
        assert!(all_public(&["8.8.8.8".parse().unwrap()]));
        for address in ["127.0.0.1", "100.64.0.1", "::ffff:10.0.0.1"] {
            assert!(!all_public(&[address.parse().unwrap()]));
        }
        assert!(!all_public(&[]));
    }

    #[test]
    fn callback_signature_is_versioned_and_full_length() {
        let key = [0u8; 32];
        let stamp = 1_700_000_000_u64.to_string();
        let header = signature(&key, &stamp, "evt", b"{}");
        assert!(header.starts_with(SIGNATURE_PREFIX));
        assert_eq!(header.len(), 67);
    }

    fn management_identity(
        role: access::Role,
        kind: access::identity::CredentialKind,
    ) -> access::identity::Identity {
        access::identity::Identity {
            principal: access::Principal {
                user_id: "owner".into(),
                status: access::AccountStatus::Active,
                role,
                tier_id: "administrator".into(),
                access_revision: 1,
                test_account: false,
            },
            username: "owner".into(),
            generation: "g".into(),
            auth_epoch: Some(1),
            kind,
            credential_key: String::new(),
            credential_record: Vec::new(),
            agent_id: None,
        }
    }

    fn code(result: Result<&access::identity::Identity, ApiError>) -> Option<u16> {
        result.err().map(|error| error.0.as_u16())
    }

    #[test]
    fn callback_management_admits_only_an_active_administrator_owner() {
        use access::identity::CredentialKind;
        let person = management_identity(access::Role::Administrator, CredentialKind::Person);
        assert_eq!(code(owner_identity(Some(&person), "owner")), None);
        let bearer =
            management_identity(access::Role::Administrator, CredentialKind::MessagingBearer);
        assert_eq!(code(owner_identity(Some(&bearer), "owner")), None);
        // Refused with 403: a non-administrator owner, a reader credential, a device
        // credential, an inactive owner, another account, and an unidentified caller.
        let member = management_identity(access::Role::User, CredentialKind::Person);
        assert_eq!(code(owner_identity(Some(&member), "owner")), Some(403));
        let reader = management_identity(
            access::Role::Administrator,
            CredentialKind::NotificationReader,
        );
        assert_eq!(code(owner_identity(Some(&reader), "owner")), Some(403));
        let device =
            management_identity(access::Role::Administrator, CredentialKind::BrowserDevice);
        assert_eq!(code(owner_identity(Some(&device), "owner")), Some(403));
        let mut inactive = management_identity(access::Role::Administrator, CredentialKind::Person);
        inactive.principal.status = access::AccountStatus::Suspended;
        assert_eq!(code(owner_identity(Some(&inactive), "owner")), Some(403));
        assert_eq!(code(owner_identity(Some(&person), "other")), Some(403));
        assert_eq!(code(owner_identity(None, "owner")), Some(403));
    }

    #[tokio::test]
    async fn callback_owner_check_reads_the_stored_account_epoch() {
        let (_dir, app) = crate::runtime_tests::fixture().await;
        let account = app.store.account_by_id("admin").await.unwrap().unwrap();
        let generation = account["generation"].as_str().unwrap().to_owned();
        let epoch = app
            .store
            .accounts_repository()
            .auth_epoch("admin")
            .await
            .unwrap()
            .unwrap();
        let store = app.store.for_user("admin").await.unwrap();
        store
            .put("session:callback-owner", &json!({"id":"callback-owner"}))
            .await
            .unwrap();
        let check = |generation: &str, epoch: i64, session: &str| {
            let (app, generation, session) =
                (app.clone(), generation.to_owned(), session.to_owned());
            async move { owner_still_authorized(&app, "admin", &generation, epoch, &session).await }
        };
        assert!(check(&generation, epoch, "callback-owner").await);
        assert!(!check(&generation, epoch + 1, "callback-owner").await);
        assert!(!check("another-generation", epoch, "callback-owner").await);
        assert!(!check(&generation, epoch, "no-such-session").await);
    }
}
