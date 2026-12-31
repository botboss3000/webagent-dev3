//! The web side of the messages between app users and the administrators (docs/app-messages.md):
//! the routes behind the pages, and the clean-up of what is old. What is stored and every rule about
//! it is in `webagent-app-messages`.
mod announcement_routes;
mod routes;

pub use routes::{admin_router, router};

use std::time::Duration;
use webagent_app_messages::{announcements, store, Settings};
use webagent_app_state::App;

/// Between two clean-ups of old closed conversations.
const CLEAN_UP_EVERY: Duration = Duration::from_secs(6 * 3600);

/// Deletes closed conversations once they are older than the live setting, until the app stops.
pub async fn service(app: App) {
    loop {
        let now = webagent_host_core::now();
        match store::prune(&app.store.app_pool, Settings::live().keep_closed_days, now).await {
            Ok(0) => {}
            Ok(deleted) => tracing::info!(deleted, "messages: old closed conversations deleted"),
            Err(error) => tracing::warn!(%error, "messages: the clean-up was deferred"),
        }
        match announcements::prune(&app.store.app_pool, Settings::live().keep_closed_days, now)
            .await
        {
            Ok(0) => {}
            Ok(deleted) => tracing::info!(deleted, "messages: old announcements deleted"),
            Err(error) => tracing::warn!(%error, "messages: the clean-up was deferred"),
        }
        tokio::select! {
            () = app.stop.cancelled() => break,
            () = tokio::time::sleep(CLEAN_UP_EVERY) => {},
        }
    }
}
