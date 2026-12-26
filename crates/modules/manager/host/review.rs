//! Actual review control flow lives in the Manager package.
use super::*;
pub(super) async fn judge(app: &App, record: &mut Value) -> Result<Verdict> {
    bridge::runtime(app).review(record).await
}
/// A message an owner tries on the settings page, with what was said before it.
pub(crate) struct Trial {
    pub criteria: String,
    pub message: String,
    pub earlier: Vec<webagent_manager::incoming_message::Earlier>,
}
/// The verdict `agent`'s reviewer gives now for `trial` with what its decision model said, or why
/// it gave none. The caller has
/// checked that `user` manages the agent.
pub(crate) async fn try_message(
    app: &App,
    user: &str,
    agent: &str,
    trial: Trial,
) -> Result<std::result::Result<(Verdict, Value), &'static str>> {
    let mut scoped = app.clone();
    scoped.store = app.store.for_user(user).await?.for_agent(agent).await?;
    scoped.chat_actor = Some(user.to_owned());
    scoped.chat_access = None;
    let mut runtime = bridge::runtime(&scoped);
    runtime.trial = Some(trial.earlier);
    let id = format!("trial-{}", uuid());
    let judged = runtime
        .try_message(agent, &id, &trial.criteria, &trial.message)
        .await;
    Ok(
        judged
            .map_err(|error| webagent_manager::scheduler::note_failure(&json!({"id":id}), &error)),
    )
}
