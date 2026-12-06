//! Root compatibility for the one Engine wake channel and authenticated socket listener.
use crate::*;
pub(crate) use webagent_engine::wake::Kind;
pub(crate) use webagent_engine::wake::{named_since, subscribe};
pub(crate) async fn notify(app: &App) {
    webagent_engine::wake::notify(&app.control_dir).await
}
/// A hint naming the account `app` is scoped to (its own work changed).
pub(crate) async fn notify_account(app: &App, kind: Kind) {
    webagent_engine::wake::notify_account(&app.control_dir, app.store.current_user_id(), kind).await
}
