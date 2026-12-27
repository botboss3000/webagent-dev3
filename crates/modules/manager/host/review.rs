//! Actual review control flow lives in the Manager package.
use super::*;
use webagent_access::{authority::LiveAccess, Relationship};
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_manager::storage::RecordEffects;
use webagent_models::catalog_switch::CatalogBlocked;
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

/// Whether `access` skips review: it screens visitors, so the agent's owner and the members the
/// owner or its agent administrators added by hand are not reviewed unless the agent also reviews
/// staff. A member who only has an app login (or came through a visitor path) is reviewed, and so
/// is anyone whose membership record cannot be read.
pub(crate) async fn staff_exempt(app: &App, agent: &str, access: &LiveAccess) -> bool {
    let staff = match access.relationship {
        Relationship::Owner => true,
        Relationship::Member => app
            .store
            .agent_membership(&access.principal.user_id, agent)
            .await
            .ok()
            .flatten()
            .is_some_and(|membership| added_by_hand(&membership)),
        _ => false,
    };
    staff
        && config::incoming(&app.store, agent)
            .await
            .is_ok_and(|settings| !settings.review_staff)
}

/// Whether a stored membership was added by hand by the owner or an agent administrator (origin `explicit`, or none on
/// records from before origins were kept), not by an app login, a visitor path or leaving.
fn added_by_hand(membership: &Value) -> bool {
    membership["relationship"] == "member"
        && matches!(membership["origin"].as_str(), None | Some("explicit"))
}

/// What someone reads when the agent's review cannot start.
pub(crate) fn not_ready(error: &anyhow::Error) -> ApiError {
    crate::conflict(CatalogBlocked::in_error(error).map_or(
        "Incoming-message review requires valid criteria and an authorized System model",
        CatalogBlocked::text,
    ))
}

/// Texts one person may have reviewed in a day through [`admit_text`]: each asks a model.
const TEXTS_PER_DAY: u32 = 200;
const REFUSED: &str = "Not accepted: this is outside the topics this assistant can help with.";
const UNCHECKED: &str = "Your text could not be checked, so nothing was changed. Try again.";

/// Reviews `text` that reaches the agent of chat `sid` without being a message (a task list edit,
/// a saved memory, what `/compact` should keep), by the same rules as a message of the acting
/// person. The verdict is waited for and nothing is recorded, so a review no model answers refuses
/// the text, whatever the owner chose for messages. Call it without holding `app.gate`, which the
/// review takes.
pub(crate) async fn admit_text(
    app: &App,
    sid: &str,
    text: &str,
) -> std::result::Result<(), ApiError> {
    if text.trim().is_empty() {
        return Ok(());
    }
    let actor = crate::shared_chat::actor(app);
    let agent = crate::session_agent_id(app, sid).await?;
    let access = crate::shared_chat::live_access(&app.store, actor, sid, &agent).await?;
    if staff_exempt(app, &agent, &access).await {
        return Ok(());
    }
    let Some(review) = prepare(app, &agent)
        .await
        .map_err(|error| not_ready(&error))?
    else {
        return Ok(());
    };
    let allowed = app.login_attempts.hit_shared(
        format!("review-text:{actor}"),
        TEXTS_PER_DAY,
        86_400,
        crate::now(),
    );
    if !allowed.await {
        return Err(ApiError(
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            "Too many changes to check today. Try again tomorrow.".into(),
        ));
    }
    let settings = config::IncomingMessage::stored(&review["settings"])?;
    let mut runtime = bridge::runtime(app);
    runtime.trial = Some(app.store.earlier_messages(sid, "", actor).await?);
    let id = format!("text-{}", uuid());
    let judged = runtime
        .try_message(&agent, &id, &settings.criteria, text)
        .await;
    let refusal = match judged {
        Ok((Verdict::Acceptable, _)) => return Ok(()),
        Ok((Verdict::Unacceptable, _)) => match settings.rejection.trim() {
            "" => REFUSED,
            own => own,
        },
        Err(error) => {
            webagent_manager::scheduler::note_failure(&json!({"id":id}), &error);
            UNCHECKED
        }
    };
    Err(ApiError(
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        refusal.into(),
    ))
}

#[cfg(test)]
mod review_skip_tests {
    use super::added_by_hand;
    use serde_json::json;

    #[test]
    /// Only a member the owner added by hand skips review; an app-login member, a visitor
    /// membership, one that left or was removed, and an unknown origin are reviewed.
    fn only_members_added_by_hand_skip_review() {
        assert!(added_by_hand(
            &json!({"relationship":"member","origin":"explicit"})
        ));
        assert!(added_by_hand(&json!({"relationship":"member"})));
        for origin in ["app_login", "visitor", "left", "removed", "share_link"] {
            assert!(
                !added_by_hand(&json!({"relationship":"member","origin":origin})),
                "{origin}"
            );
        }
        assert!(!added_by_hand(
            &json!({"relationship":"caller","origin":"explicit"})
        ));
    }
}
