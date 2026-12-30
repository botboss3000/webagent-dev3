//! `GET /staff-requests`: the chats where somebody waits for the caller as staff
//! (docs/shared-conversations.md). Beside the push routes because it reads the same alerts and
//! needs no more of the app. The alerts only say where to look: every row is shown from the
//! request in the chat owner's database and the caller's right to help there, both read now.
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde_json::{json, Value};
use webagent_access::identity::{CredentialKind, Identity};
use webagent_accounts_host::AccountsStore;
use webagent_app_state::App;
use webagent_chat_host_storage::help_alerts::{agent_name, is_staff, waiting};
use webagent_host_core::{now, Api, ApiError};
use webagent_notifications::help_alerts::{count_for_user, for_user, HelpAlert};
use webagent_storage_host::StorageStore;

/// Most requests listed; the count says how many there are in all.
const ROWS: i64 = 100;

pub(crate) async fn list(Extension(app): Extension<App>) -> Api {
    list_in(&app.store.0, app.identity.as_deref()).await
}

pub(crate) async fn list_in(store: &StorageStore, identity: Option<&Identity>) -> Api {
    let refused = |status, text: &str| Err(ApiError(status, text.into()));
    let Some(identity) = identity else {
        return refused(StatusCode::UNAUTHORIZED, "Sign in required");
    };
    if identity.kind != CredentialKind::Person {
        return refused(StatusCode::FORBIDDEN, "This needs your own sign-in");
    }
    let user = identity.user_id();
    let alerts = for_user(&store.app_pool, user, ROWS).await?;
    let mut hidden = 0;
    let mut requests = Vec::new();
    for alert in &alerts {
        match row(store, user, alert).await {
            Ok(Some(row)) => requests.push(row),
            Ok(None) => hidden += 1,
            // Not shown while it cannot be read, and the others are.
            Err(error) => {
                tracing::warn!(%error, chat = %alert.session_id, "A help request could not be read");
                hidden += 1;
            }
        }
    }
    let count = (count_for_user(&store.app_pool, user).await? - hidden).max(0);
    Ok(Json(json!({"requests": requests, "count": count})))
}

/// One request as staff see it before joining: who waits, since when and why, no title or text.
/// `None` when it no longer waits for them.
async fn row(store: &StorageStore, user: &str, alert: &HelpAlert) -> anyhow::Result<Option<Value>> {
    let request = waiting(
        store,
        &alert.owner_id,
        &alert.session_id,
        &alert.request_id,
        now(),
    )
    .await?;
    let Some(open) = request.filter(|open| open.may_join && !open.ran_out) else {
        return Ok(None);
    };
    if !is_staff(store, user, &open.agent_id).await? {
        return Ok(None);
    }
    let profile = store.user_profile(&alert.owner_id).await?;
    let person = profile
        .as_ref()
        .and_then(|profile| profile["display_name"].as_str())
        .map(str::trim)
        .filter(|name| !name.is_empty());
    Ok(Some(json!({
        "session_id": alert.session_id,
        "agent": {"id": open.agent_id, "name": agent_name(store, &open.agent_id).await?},
        "person": person,
        "requested_at": open.request.requested_at,
        "reason": open.request.reason,
    })))
}

#[cfg(test)]
#[path = "staff_requests_tests.rs"]
pub(crate) mod tests;
