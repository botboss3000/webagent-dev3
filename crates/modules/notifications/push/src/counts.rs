//! `GET /notifications/counts`: what the side menu shows beside Notifications, without any text
//! (docs/push-notifications-implementation.md). Beside the staff requests because it counts them.
use axum::{Extension, Json};
use serde_json::json;
use webagent_access::identity::Identity;
use webagent_app_state::App;
use webagent_host_core::Api;
use webagent_notifications::alerts::any_unread;
use webagent_notifications_host_storage::UserNotices;
use webagent_storage_host::StorageStore;

pub(crate) async fn counts(Extension(app): Extension<App>) -> Api {
    counts_in(&app.store.0, app.identity.as_deref()).await
}

/// `notices` holds the ids of the unread entries, because the browser leaves out the ones it
/// caused itself (web/push/caused.js). `alerts` is only ever true for an administrator.
async fn counts_in(store: &StorageStore, identity: Option<&Identity>) -> Api {
    // Refuses everything but a person's own sign-in.
    let Json(waiting) = crate::staff_requests::list_in(store, identity).await?;
    let alerts = identity.is_some_and(Identity::admin_power) && any_unread(&store.app_pool).await?;
    Ok(Json(json!({
        "notices": store.unread_notice_ids().await?,
        "help": waiting["count"],
        "alerts": alerts,
    })))
}

#[cfg(test)]
#[path = "counts_tests.rs"]
mod tests;
