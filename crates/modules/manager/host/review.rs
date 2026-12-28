//! Actual review control flow lives in the Manager package.
use super::*;
use webagent_access::authority::LiveAccess;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_manager::storage::RecordEffects;
use webagent_models::catalog_switch::CatalogBlocked;
pub(super) async fn judge(app: &App, record: &mut Value) -> Result<Verdict> {
    bridge::runtime(app).review(record).await
}

/// A message an owner tries on the settings page, with what was said before it.
pub(crate) struct Trial {
    pub criteria: String,
    pub limits: webagent_manager::limits::Chosen,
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
        .try_message(agent, &id, &trial.criteria, trial.limits, &trial.message)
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
    webagent_store_host::review_context::is_staff(&app.store, agent, access).await
        && config::incoming(&app.store, agent)
            .await
            .is_ok_and(|settings| !settings.review_staff)
}

/// The limits of `agent`'s review as they apply now.
pub(crate) async fn live_limits(
    app: &App,
    agent: &str,
) -> Result<webagent_manager::limits::Limits> {
    let settings = config::incoming(&app.store, agent).await?;
    let app_limits = webagent_manager::decision_settings::Settings::live();
    Ok(settings.limits.applied(&app_limits))
}

/// What someone reads when the agent's review cannot start.
pub(crate) fn not_ready(error: &anyhow::Error) -> ApiError {
    crate::conflict(CatalogBlocked::in_error(error).map_or(
        "Incoming-message review requires valid criteria and an authorized System model",
        CatalogBlocked::text,
    ))
}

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
    let actor = crate::shared_chat::actor(app);
    let agent = crate::session_agent_id(app, sid).await?;
    let access = crate::shared_chat::live_access(&app.store, actor, sid, &agent).await?;
    admit(app, &agent, actor, &access, Some(sid), text).await
}

/// [`admit_text`] for a text of `actor` that belongs to `agent` and to no chat: a Main Notes edit, a
/// saved automation, the title of a new chat, what their outside agent has a tool save.
pub(crate) async fn admit_agent_text(
    app: &App,
    agent: &str,
    actor: &str,
    text: &str,
) -> std::result::Result<(), ApiError> {
    let access = app.store.live_access(actor, agent).await?;
    admit(app, agent, actor, &access, None, text).await
}

async fn admit(
    app: &App,
    agent: &str,
    actor: &str,
    access: &LiveAccess,
    sid: Option<&str>,
    text: &str,
) -> std::result::Result<(), ApiError> {
    if text.trim().is_empty() || staff_exempt(app, agent, access).await {
        return Ok(());
    }
    let Some(review) = prepare(app, agent)
        .await
        .map_err(|error| not_ready(&error))?
    else {
        return Ok(());
    };
    let settings = config::IncomingMessage::stored(&review["settings"])?;
    let limits = settings
        .limits
        .applied(&webagent_manager::decision_settings::Settings::live());
    // Each asks a model, at the owner's cost.
    let allowed = app.login_attempts.hit_shared(
        format!("review-text:{agent}:{actor}"),
        limits.texts_per_day,
        86_400,
        crate::now(),
    );
    if !allowed.await {
        return Err(ApiError(
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            "Too many changes to check today. Try again tomorrow.".into(),
        ));
    }
    let mut runtime = bridge::runtime(app);
    runtime.trial = Some(match sid {
        Some(sid) => app.store.earlier_messages(sid, "", actor).await?,
        None => Vec::new(),
    });
    let id = format!("text-{}", uuid());
    let judged = runtime
        .try_message(agent, &id, &settings.criteria, settings.limits, text)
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
