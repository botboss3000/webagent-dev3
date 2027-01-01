//! `GET /notifications/counts`: what the side menu shows beside Notifications
//! (docs/push-notifications-implementation.md). Beside the staff requests because it counts them.
use axum::{Extension, Json};
use serde_json::{json, Value};
use webagent_access::identity::Identity;
use webagent_app_messages::Newest;
use webagent_app_state::App;
use webagent_host_core::{now, Api};
use webagent_notifications::alerts::any_unread;
use webagent_notifications::{agent_news, choices};
use webagent_notifications_host_storage::UserNotices;
use webagent_storage_host::StorageStore;

pub(crate) async fn counts(Extension(app): Extension<App>) -> Api {
    counts_in(&app.store.0, app.identity.as_deref()).await
}

/// `notices` holds the ids of the unread entries, because the browser leaves out the ones it
/// caused itself (web/push/caused.js); types the person does not keep on the page are left out.
/// `agents` is the number of unread entries about what agents did. `alerts` is only ever true for an administrator.
/// `messages` are this person's conversations with something new from the administrators, `team`
/// the ones that wait for the administrators (null for everybody else), and `announcements` what
/// this person was sent and has not opened.
async fn counts_in(store: &StorageStore, identity: Option<&Identity>) -> Api {
    // Refuses everything but a person's own sign-in.
    let help = crate::staff_requests::count_in(store, identity).await?;
    let admin = identity.is_some_and(Identity::admin_power);
    let alerts = admin && any_unread(&store.app_pool).await?;
    let user = identity.map(Identity::user_id).unwrap_or_default();
    agent_news::mark_looked(
        &store.app_pool,
        user,
        i64::try_from(now()).unwrap_or(i64::MAX),
    )
    .await?;
    let (wanted, _) = choices::read(&store.app_pool, user).await?;
    let notices: Vec<i64> = store
        .unread_notices()
        .await?
        .into_iter()
        .filter(|(_, kind)| wanted.shows_notice(kind))
        .map(|(id, _)| id)
        .collect();
    let messages = news(webagent_app_messages::unread(store, user).await?);
    let (count, newest) = webagent_app_messages::unread_announcements(store, user).await?;
    let announcements = json!({
        "count": count,
        "newest": newest.map(|newest| json!({"number": newest.number, "subject": newest.subject})),
    });
    let team = if admin {
        news(webagent_app_messages::waiting(store).await?)
    } else {
        Value::Null
    };
    Ok(Json(json!({
        "notices": notices,
        "agents": agent_news::unread(&store.app_pool, user).await?,
        "help": help,
        "alerts": alerts,
        "messages": messages,
        "announcements": announcements,
        "team": team,
    })))
}

/// How many conversations, and the newest message for the pop-up (web/shell/message-popup.js).
fn news((count, newest): (i64, Option<Newest>)) -> Value {
    json!({
        "count": count,
        "newest": newest.map(|newest| json!({
            "conversation": newest.conversation,
            "number": newest.number,
            "subject": newest.subject,
        })),
    })
}

#[cfg(test)]
#[path = "counts_tests.rs"]
mod tests;
