//! Root composition for the independently compiled Manager production package.
use crate::*;
mod attachments;
mod bridge;
#[path = "configuration.rs"]
pub mod config;
pub(crate) mod outcomes;
mod review;
mod scheduler;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) use attachments::admit_attachments;
pub(crate) use review::{
    admit_agent_text, admit_text, live_limits, not_ready, staff_exempt, try_message, Trial,
};
pub(crate) use scheduler::scheduler;
pub(crate) use webagent_manager::{written, Verdict};
pub(crate) async fn prepare(app: &App, agent: &str) -> Result<Option<Value>> {
    bridge::runtime(app).prepare(agent).await
}
pub(crate) fn public(record: &Value) -> Value {
    webagent_manager::public(record, crate::usage::public)
}
pub(crate) async fn decorate(app: &App, messages: &mut [Value]) -> Result<()> {
    app.store.manager_repository().decorate(messages).await
}
/// A cancel for a message still held for review (no run yet): withdraw it in the caller's own store, so no run ever
/// starts for it. `Ok(None)` when the review was accepted first: its run now exists and the ordinary run cancel applies.
pub(crate) async fn cancel_held(
    app: &App,
    id: &str,
) -> std::result::Result<Option<Value>, ApiError> {
    use webagent_manager::repository::Withdrawal;
    let actor = crate::shared_chat::actor(app);
    let owner = app.store.current_user_id() == actor;
    match app
        .store
        .manager_repository()
        .withdraw_manager_review(id, actor, owner)
        .await?
    {
        Withdrawal::Withdrawn => Ok(Some(
            serde_json::json!({"status":"cancelled","review_id":id}),
        )),
        Withdrawal::Admitted => Ok(None),
        Withdrawal::Finished(status) => Err(crate::conflict(&format!(
            "This message was already decided ({status})"
        ))),
        Withdrawal::Absent | Withdrawal::Refused => Err(ApiError(
            axum::http::StatusCode::NOT_FOUND,
            "Run not found".into(),
        )),
    }
}
pub(crate) async fn judge_followup(app: &App, record: &mut Value) -> Result<Verdict> {
    review::judge(app, record).await
}
#[cfg(test)]
fn system_proxy(app: &App, record: &Value) -> Value {
    bridge::runtime(app).system_proxy(record)
}
