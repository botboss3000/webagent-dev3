#![cfg(all(unix, feature = "administrator"))]
//! App-side build-audit bridge: starts the auditor chats the build broker asks for,
//! acknowledges them with the agent's model and delivers open audit cards into builder
//! chats. The broker records verdicts through the audit tools themselves.
use crate::model_selection::ModelSelectionStoreExt;
use crate::store::session::{ChatSessionStoreExt, FollowupQueueStoreExt};
use crate::store::StoreRootExt;
use crate::tools::administrator::Host;
use crate::EngineAppExt;
use crate::{App, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::time::{Duration, Instant};
use webagent_accounts_host::AccountsStore;
use webagent_administration::dashboard::DASHBOARD_SESSION;

mod known_issues;

/// Polls in a row with the build status unavailable before the watch logs an error: about two
/// minutes. Shorter gaps are a broker restart (an install) and log a warning (#403). A lasting
/// outage is also filed by the broker-failures watch (`broker not answering`).
const UNAVAILABLE_ERROR_AFTER: u32 = 24;

/// The pending-launch read answered 503: the broker gave no answer or an incomplete one.
#[derive(Debug)]
struct Unavailable;

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("build status unavailable")
    }
}

impl std::error::Error for Unavailable {}

/// Makes the Build Auditor and the Broker Steward at start when absent, each only in an app that ships its
/// ability. A failure is logged and leaves that agent unavailable, never stops the start.
pub(crate) async fn start_build_agents(store: &crate::store::Store) {
    use crate::agent_storage::AgentStorageStoreExt;
    let abilities = webagent_configuration::paths::app().join("abilities/Administrator");
    for agent in &webagent_agents::build_agents::ALL {
        if !abilities.join(agent.ability).is_dir() {
            continue;
        }
        if let Err(error) = store.ensure_build_agent(agent).await {
            tracing::error!(%error, agent = agent.id, "built-in build agent not created");
        }
    }
}

/// Polls the broker for pending auditor launches every 5 seconds until the app stops.
pub(crate) async fn watch(app: App) {
    let mut unavailable = 0_u32;
    // When each launch's agent first refused its chat (`REFUSED_FOR`).
    let mut refused = HashMap::new();
    // When each launch's chat first failed to start for another reason (`LATER_FOR`).
    let mut stuck = HashMap::new();
    let mut docs = known_issues::DocsReport::default();
    let mut attempts = known_issues::AttemptsReport::default();
    loop {
        if app.stop.is_cancelled() {
            break;
        }
        let polled = tick(&app, &mut refused, &mut stuck, &mut docs, &mut attempts).await;
        forget_streaks_after(&polled, &mut refused, &mut stuck);
        match polled {
            Ok(()) => unavailable = 0,
            Err(error) if error.is::<Unavailable>() => {
                unavailable = unavailable.saturating_add(1);
                if unavailable == UNAVAILABLE_ERROR_AFTER {
                    tracing::error!(
                        polls = unavailable,
                        "Build audit watch: build status unavailable"
                    );
                } else if unavailable < UNAVAILABLE_ERROR_AFTER {
                    tracing::warn!(
                        polls = unavailable,
                        "Build audit watch: build status unavailable"
                    );
                }
            }
            Err(error) => tracing::error!(%error, "Build audit watch failed"),
        }
        tokio::select! {
            () = app.stop.cancelled() => break,
            () = tokio::time::sleep(Duration::from_secs(5)) => {}
        }
    }
}

/// After a failed poll, forgets since when each launch failed to start. A poll fails only
/// before it reaches the launches (`tick`), so no launch was tried: a streak must not go on
/// across the gap, or one failure before an unreachable broker would count as two minutes.
fn forget_streaks_after<T, E>(
    polled: &Result<T, E>,
    refused: &mut HashMap<String, Instant>,
    stuck: &mut HashMap<String, Instant>,
) {
    if polled.is_err() {
        refused.clear();
        stuck.clear();
    }
}

/// One poll: reads pending launches as an administrator and starts each one; it fails only
/// before the first launch is tried (`forget_streaks_after` relies on that).
async fn tick(
    app: &App,
    refused: &mut HashMap<String, Instant>,
    stuck: &mut HashMap<String, Instant>,
    docs: &mut known_issues::DocsReport,
    attempts: &mut known_issues::AttemptsReport,
) -> anyhow::Result<()> {
    if webagent_administration::broker_sleep::asleep(&app.build_socket) {
        return Ok(()); // it sleeps only with nothing pending here, and a request would wake it
    }
    let admin = crate::api::host_admin::watch_administrator(app).await?;
    let mut caller = app.clone();
    caller.store = app.store.for_user(&admin).await?;
    let page = webagent_administration_host::dashboard::audit(
        &Host(&caller),
        json!({"action": "pending"}),
    )
    .await
    .map_err(|error| {
        if error.0 == StatusCode::SERVICE_UNAVAILABLE {
            anyhow::Error::new(Unavailable)
        } else {
            anyhow::anyhow!(error.1)
        }
    })?;
    let launches = page["launches"].as_array().cloned().unwrap_or_default();
    refused.retain(|id, _| launches.iter().any(|launch| launch["id"] == id.as_str()));
    stuck.retain(|id, _| launches.iter().any(|launch| launch["id"] == id.as_str()));
    // Before new launches, so a repeat audit finds its chat quiet. An older broker sends no list.
    for sid in page["ended_chats"].as_array().into_iter().flatten() {
        if let Err(error) = stop_auditor(&caller, sid.as_str().unwrap_or_default()).await {
            // The broker lists an ended chat for 15 minutes; the next poll stops it again.
            tracing::warn!(%error, "Build auditor not stopped");
        }
    }
    for launch in launches {
        if let Err(error) = start_launch(&caller, &launch, refused, stuck).await {
            // The launch stays pending; the next poll retries it (session and message
            // creation are receipt-idempotent, so a retry never starts a second chat).
            tracing::warn!(%error, "Build audit launch deferred");
        }
    }
    for card in page["cards"].as_array().cloned().unwrap_or_default() {
        if let Err(error) = deliver_card(&caller, app, &card).await {
            // The card stays open on the broker; the next poll retries its delivery.
            tracing::warn!(%error, "Build audit card delivery deferred");
        }
    }
    // Cards the broker closed by itself; the list comes with broker release R1b, so it may be missing.
    for card in page["closed_cards"].as_array().cloned().unwrap_or_default() {
        if let Err(error) = settle_closed_card(&caller, app, &card).await {
            // The broker lists a closed card for an hour; the next poll settles it again.
            tracing::warn!(%error, "Build audit closed card not settled");
        }
    }
    for item in page["feedback"].as_array().cloned().unwrap_or_default() {
        if let Err(error) = file_feedback(&caller, &item).await {
            // The occurrence stays pending on the broker; the next poll files it again.
            tracing::warn!(%error, "Build audit feedback filing deferred");
        }
    }
    for item in page["resolved_issues"].as_array().into_iter().flatten() {
        if let Err(error) = known_issues::resolve_fixed(&caller, item).await {
            // The broker lists it until it is settled; the next poll closes it again.
            tracing::warn!(%error, "Issue fixed by a release not closed");
        }
    }
    if let Err(error) = known_issues::report_docs_issues(&caller, docs).await {
        // The broker keeps the last list; the next read, a minute later, sends it again.
        tracing::warn!(%error, "Open docs issues not reported");
    }
    if let Err(error) = known_issues::exchange_attempts(&caller, attempts).await {
        // Leases still run out on their own; the next minute asks again.
        tracing::debug!(%error, "Issue work attempts not exchanged with the broker");
    }
    // Send-backs, dispute results and answered finding questions for in-app builders (R3a).
    for note in page["builder_notes"]
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        if let Err(error) = deliver_builder_note(&caller, app, &note).await {
            // The note stays listed on the broker; the next poll sends it again under the same id.
            tracing::warn!(%error, "Build audit note delivery deferred");
        }
    }
    for open in page["open_audits"].as_array().cloned().unwrap_or_default() {
        if let Err(error) = forward_later_messages(&caller, app, &open).await {
            // The messages stay in the chat; the next poll sends them again and the broker drops repeats.
            tracing::warn!(%error, "Build audit later messages deferred");
        }
    }
    for launch in page["running"].as_array().cloned().unwrap_or_default() {
        if let Err(error) = report_auditor_run(&caller, &launch).await {
            // The launch stays listed; the next poll reads its run again.
            tracing::error!(%error, "Build auditor run check deferred");
        }
    }
    // Broker Steward runs: problems the broker could not clear itself (docs/broker-steward.md).
    match webagent_administration_host::dashboard::audit(
        &Host(&caller),
        json!({"action": "steward_pending"}),
    )
    .await
    {
        Ok(steward) => {
            for launch in steward["launches"].as_array().cloned().unwrap_or_default() {
                if let Err(error) = start_steward_launch(&caller, &launch).await {
                    // The run stays pending; the next poll retries it and never starts a second chat.
                    tracing::error!(%error, "Broker Steward launch deferred");
                }
            }
        }
        Err(error) => tracing::error!(error = %error.1, "Broker Steward launch poll failed"),
    }
    Ok(())
}

/// How an auditor chat's last run ended: `Some(None)` completed, `Some(reason)` failed, was
/// cancelled or stopped on an error, `None` while it is still going.
fn run_end(run: &Value) -> Option<Option<String>> {
    let error = run["error"].as_str().filter(|error| !error.is_empty());
    match run["status"].as_str().unwrap_or_default() {
        "completed" => Some(None),
        status @ ("failed" | "cancelled") => Some(Some(run_reason(status, error))),
        "stopped" if error.is_some() => Some(Some(run_reason("stopped", error))),
        _ => None,
    }
}

/// The public reason of a run that ended early, short enough for an audit question.
fn run_reason(status: &str, error: Option<&str>) -> String {
    let detail = error.map_or(
        "no reason recorded",
        webagent_engine::runtime::failure::public_error,
    );
    format!("its run {status}: {detail}")
        .chars()
        .take(280)
        .collect()
}

/// Whether an auditor chat's last run is under way. One that waits for a person or is paused is not.
fn run_works(run: &Value) -> bool {
    matches!(run["status"].as_str(), Some("queued" | "running"))
}

/// Reports an auditor whose run ended early, so its release is settled now with the reason
/// instead of waiting for the auditor time limit. A run that completed without a verdict is
/// left to that limit, because a turn-end reminder may still start another run. Near that limit
/// the broker asks (`ask_working`) whether the auditor still works: then it gets extra time.
async fn report_auditor_run(app: &App, launch: &Value) -> anyhow::Result<()> {
    let (id, sid) = running_chat(launch)?;
    let last = app.store.followup_last_run(sid).await?;
    if let Some(Some(reason)) = last.as_ref().and_then(run_end) {
        file_failed_run(app, "build auditor", sid, &reason).await;
        return report_launch_failed(app, id, &reason).await;
    }
    let Some(answer) = working_answer(launch, id, last.as_ref()) else {
        return Ok(());
    };
    webagent_administration_host::dashboard::audit(&Host(app), answer)
        .await
        .map_err(|error| anyhow::anyhow!(error.1))?;
    Ok(())
}

/// The answer to the broker's `ask_working`; `None` when it did not ask.
fn working_answer(launch: &Value, id: &str, last: Option<&Value>) -> Option<Value> {
    (launch["ask_working"] == true).then(|| {
        json!({"action": "launch_working", "launch_id": id, "working": last.is_some_and(run_works)})
    })
}

/// Tells the broker that a launch failed, so it settles that launch's audit with `reason`.
async fn report_launch_failed(app: &App, id: &str, reason: &str) -> anyhow::Result<()> {
    webagent_administration_host::dashboard::audit(
        &Host(app),
        json!({"action": "launch_failed", "launch_id": id, "reason": reason}),
    )
    .await
    .map_err(|error| anyhow::anyhow!(error.1))?;
    Ok(())
}

/// The shared place in the tracker for an auditor run that ended only because its model gave no
/// answer: it could not be reached, or its account is out of usage (#499). `None` for any other
/// stop.
fn model_outage(reason: &str) -> Option<&'static str> {
    // The engine's stop texts, webagent_engine runtime/failure.rs.
    if reason.contains("The model is unreachable") {
        Some("build auditors: model unreachable")
    } else if reason.contains("The provider's usage limit for this account was reached") {
        Some("build auditors: model usage limit reached")
    } else {
        None
    }
}

/// The launch id and chat of one started auditor.
fn running_chat(launch: &Value) -> anyhow::Result<(&str, &str)> {
    let id = launch["id"].as_str().unwrap_or_default();
    let sid = launch["session_id"].as_str().unwrap_or_default();
    if !component_id(id) || !session_id(sid) {
        anyhow::bail!("Running auditor launch is missing its id or chat");
    }
    Ok((id, sid))
}

/// Counts one failed auditor run in the issue tracker; a filing problem is only logged, so it
/// never keeps the broker from hearing about the failure.
async fn file_failed_run(app: &App, who: &str, sid: &str, reason: &str) {
    use webagent_issue_reporting as issues;
    // #448: an auditor run that stopped only because its model gave no answer is one outage,
    // not a fault per run: every auditor's stop goes to one shared place with no cause, so an
    // outage is one entry and later stops are its occurrences. It is filed here because the
    // provider rule files a short outage nowhere (temporary errors only past 20 an hour).
    let outage = model_outage(reason);
    let place = outage.map_or_else(|| format!("{who}: run failed"), str::to_owned);
    let cause = if outage.is_some() { "" } else { reason };
    let evidence = format!("The {who} chat ended without a result: {reason}");
    let meta = json!({"session_id": sid});
    let found = issues::Detected {
        source: "the build audit watch",
        feature: "Builds",
        kind: "bug",
        priority: "normal",
        place: &place,
        cause,
        evidence: &evidence,
        meta: &meta,
        open: webagent_issue_reporting::Open::AtOnce,
        sighting: "",
    };
    let filed = match issues::Issues::open(&app.store.root).await {
        Ok(tracker) => tracker.file_detected(&found, sid, "system").await,
        Err(error) => Err(error),
    };
    if let Err(error) = filed {
        tracing::warn!(%error, "Failed auditor run was not filed as an issue");
    }
}

/// Sends the user's newest messages in an open audit's builder chat to the broker, which keeps
/// those sent after the intent froze as later messages and re-runs an auditor waiting on the user.
async fn forward_later_messages(admin: &App, app: &App, open: &Value) -> anyhow::Result<()> {
    let audit_id = open["audit_id"].as_str().unwrap_or_default();
    let sid = open["session_id"].as_str().unwrap_or_default().to_owned();
    let owner = open["user_id"].as_str().unwrap_or_default();
    if audit_id.is_empty() || !session_id(&sid) || owner.is_empty() {
        anyhow::bail!("Open build audit is missing its chat or owner");
    }
    let Some(builder) = owner_app(admin, app, owner, &format!("audit:{audit_id}")).await? else {
        return Ok(());
    };
    let (mut rows, _) = builder.store.chat_snapshot(&sid).await?;
    // message_kind (agent_message, after_stop) lives in message metadata.
    crate::shared_projection::messages(&builder, &mut rows).await?;
    let request = later_messages_request(audit_id, &rows);
    if request["messages"].as_array().is_none_or(Vec::is_empty) {
        return Ok(());
    }
    webagent_administration_host::dashboard::audit(&Host(admin), request)
        .await
        .map_err(|error| anyhow::anyhow!(error.1))?;
    Ok(())
}

/// The broker request carrying a builder chat's 20 newest user messages; agent
/// and notice messages are left out as they are for the frozen intent.
fn later_messages_request(audit_id: &str, rows: &[Value]) -> Value {
    let record = webagent_administration_host::tools::intent_record(
        rows,
        None,
        &std::collections::HashMap::new(),
    );
    let messages = record["raw_messages"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let newest = &messages[messages.len().saturating_sub(20)..];
    json!({"action": "later_messages", "audit_id": audit_id, "messages": newest})
}

/// The chat title (`label` and the launch id) and first message for one launch, or none without an id or message.
fn launch_chat(label: &str, launch: &Value) -> Option<(String, String)> {
    let id = launch["id"].as_str().filter(|id| component_id(id))?;
    let text = launch["message"]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())?;
    Some((format!("{label} {id}"), text.to_owned()))
}

/// Creates the launch's chat with its assigned agent; `kind` keys the receipt, so a retry finds
/// the same chat. Returns the chat id and the first message, which the caller sends.
async fn open_launch_chat(
    app: &App,
    kind: &str,
    label: &str,
    launch: &Value,
) -> anyhow::Result<(String, String)> {
    let (title, text) = launch_chat(label, launch)
        .ok_or_else(|| anyhow::anyhow!("{label} launch is missing its id or message"))?;
    let id = launch["id"].as_str().unwrap_or_default();
    let created = crate::api::chat_sessions::create_session(
        State(app.clone()),
        Json(json!({
            "client_request_id": format!("{kind}-launch-{id}"),
            "title": title,
            "agent_id": launch["agent_id"].as_str().unwrap_or_default(),
        })),
    )
    .await
    .map_err(|error| anyhow::anyhow!(error.1))?;
    let sid = created.0["id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("{label} session creation returned no id"))?
        .to_owned();
    Ok((sid, text))
}

/// Sends a launch's first message once: a retry with the same launch adds no second message.
async fn send_launch_message(
    app: &App,
    kind: &str,
    launch: &Value,
    sid: &str,
    text: &str,
) -> anyhow::Result<()> {
    let id = launch["id"].as_str().unwrap_or_default();
    let _ = crate::api::message_admission::send_app_message(
        app.clone(),
        sid.to_owned(),
        json!({"text": text, "client_message_id": format!("{kind}-message-{id}")}),
    )
    .await
    .map_err(|error| anyhow::anyhow!(error.1))?;
    Ok(())
}

/// Starts one Broker Steward run. The broker learns the chat before its first message, because
/// from then on it refuses that chat every release and install; if it does not answer, no
/// message is sent and the run stays pending. Only then does the chat enter Auto mode (user
/// decision 12-23): nobody is there to answer an approval card, while a chat a person opens
/// with this agent keeps asking.
///
/// The broker's limits belong to this one chat, so an agent with a tool that reaches past it
/// (another chat, the host, live settings) gets no run: its incident says why instead.
async fn start_steward_launch(app: &App, launch: &Value) -> anyhow::Result<()> {
    let agent = launch["agent_id"].as_str().unwrap_or_default();
    let usable = crate::api::ability_admin::read(
        State(app.clone()),
        axum::Extension(json!({"_user_id": app.store.current_user_id()})),
        axum::extract::Path(agent.to_owned()),
    )
    .await
    .map_err(|error| anyhow::anyhow!(error.1))?;
    let beyond = webagent_administration::steward::tools_beyond_a_run(&usable.0["abilities"]);
    if !beyond.is_empty() {
        let _ = webagent_administration_host::dashboard::steward_record(
            &Host(app),
            &launch["incident_id"],
            &webagent_administration::steward::refused_run(&beyond),
        )
        .await
        .map_err(|error| anyhow::anyhow!(error.1))?;
        return Ok(());
    }
    let (sid, text) = open_launch_chat(app, "steward", "Broker Steward", launch).await?;
    limited_start(
        acknowledge_steward(app, launch, &sid, false),
        skip_approvals(app, &sid),
        send_launch_message(app, "steward", launch, &sid, &text),
        acknowledge_steward(app, launch, &sid, true),
    )
    .await
}

/// The only safe order for a run's start: the broker limits the chat, then approvals are
/// skipped, then it gets its message, then the run counts as started. A step that fails stops
/// the ones after it.
async fn limited_start(
    limit: impl Future<Output = anyhow::Result<()>>,
    skip_approvals: impl Future<Output = anyhow::Result<()>>,
    send: impl Future<Output = anyhow::Result<()>>,
    started: impl Future<Output = anyhow::Result<()>>,
) -> anyhow::Result<()> {
    limit.await?;
    skip_approvals.await?;
    send.await?;
    started.await
}

/// Puts a chat the server started in `mode`; a chat already in it is left alone, so a retry is safe.
async fn enter_mode(app: &App, sid: &str, mode: &str) -> Result<(), crate::ApiError> {
    let current = app.engine().session_mode(sid).await?;
    if current["execution_mode"] != mode {
        let _ = crate::api::change_session_mode(app, sid, mode, current["revision"].as_u64(), None)
            .await?;
    }
    Ok(())
}

/// Puts a run's chat in Auto mode; a retry of a chat already in it changes nothing.
async fn skip_approvals(app: &App, sid: &str) -> anyhow::Result<()> {
    enter_mode(app, sid, "auto")
        .await
        .map_err(|error| anyhow::anyhow!(error.1))
}

/// Tells the broker which chat a Steward run has, and with `sent` that its first message is in.
async fn acknowledge_steward(
    app: &App,
    launch: &Value,
    sid: &str,
    sent: bool,
) -> anyhow::Result<()> {
    webagent_administration_host::dashboard::audit(
        &Host(app),
        json!({"action": "steward_ack", "launch_id": launch["id"], "session_id": sid, "sent": sent}),
    )
    .await
    .map_err(|error| anyhow::anyhow!(error.1))?;
    Ok(())
}

/// The longest broker text sent into a builder chat, in characters; `send_message` refuses a
/// message over 65,536 bytes.
const NOTE_CHARS: usize = 15_000;

/// A broker text as the message a builder reads, marked as the auditor's and not the user's;
/// `None` for a blank text.
fn auditor_message(audit_id: &str, text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if text.starts_with(webagent_chat::AUDITOR_NOTE) {
        return Some(text.to_owned());
    }
    let mut body: String = text.chars().take(NOTE_CHARS).collect();
    if body.len() < text.len() {
        body.push_str(
            " … (cut; read the rest with build_status action=status on this task's release job)",
        );
    }
    Some(format!(
        "{} Build audit {audit_id}: {body}]",
        webagent_chat::AUDITOR_NOTE
    ))
}

/// Sends one send-back or dispute result into its builder chat, once.
async fn send_builder_note(builder: App, note: &Value) -> anyhow::Result<()> {
    let id = note["id"].as_str().unwrap_or_default();
    let sid = note["session_id"].as_str().unwrap_or_default().to_owned();
    let session = builder.store.get(&crate::key("session", &sid)).await?;
    // A deleted or closed chat: nobody is left to tell.
    if session
        .as_ref()
        .is_none_or(|session| session["status"] != "active")
    {
        return Ok(());
    }
    let text = auditor_message(
        note["audit_id"].as_str().unwrap_or_default(),
        note["text"].as_str().unwrap_or_default(),
    )
    .unwrap_or_default();
    match crate::api::message_admission::send_app_message(
        builder,
        sid,
        json!({"text": text, "client_message_id": format!("audit-note-{id}")}),
    )
    .await
    {
        Ok(_) => Ok(()),
        // The message is there already; only its text changed since.
        Err(error)
            if error.0 == StatusCode::CONFLICT
                && error.1 == "Message identifier reused with different input" =>
        {
            Ok(())
        }
        Err(error) => Err(anyhow::anyhow!(error.1)),
    }
}

/// Delivers it as its owner, then tells the broker, which stops listing it.
async fn deliver_builder_note(admin: &App, app: &App, note: &Value) -> anyhow::Result<()> {
    let id = note["id"].as_str().unwrap_or_default();
    let sid = note["session_id"].as_str().unwrap_or_default();
    let owner = note["user_id"].as_str().unwrap_or_default();
    let text = auditor_message(
        note["audit_id"].as_str().unwrap_or_default(),
        note["text"].as_str().unwrap_or_default(),
    );
    if !component_id(id) || !session_id(sid) || owner.is_empty() || text.is_none() {
        anyhow::bail!("Build audit note is missing its chat, owner or text");
    }
    let Some(builder) = owner_app(admin, app, owner, &format!("note:{id}")).await? else {
        return Ok(());
    };
    send_builder_note(builder, note).await?;
    webagent_administration_host::dashboard::audit(
        &Host(admin),
        json!({"action": "verdict_delivered", "verdict_id": id}),
    )
    .await
    .map_err(|error| anyhow::anyhow!(error.1))?;
    Ok(())
}

/// Files one pending audit-feedback occurrence in the Issues tracker as the watching
/// administrator: a new grouped Issue (`submit`) or an occurrence on the linked one, then
/// tells the broker which entry it went to.
async fn file_feedback(app: &App, item: &Value) -> anyhow::Result<()> {
    use webagent_issue_reporting as issues;
    let occurrence_id = item["occurrence_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| anyhow::anyhow!("Audit feedback has no occurrence id"))?;
    let args: issues::WriteArgs = serde_json::from_value(item["issue_request"].clone())?;
    if let Some(reason) = issues::check_write(&args) {
        anyhow::bail!("Audit feedback request refused: {reason}");
    }
    let tracker = issues::Issues::open(&app.store.root).await?;
    let user = app.store.current_user_id();
    let entry = if args.action == "occurrence" {
        let entry = args.entry.unwrap_or_default();
        let noted = tracker
            .occurrence(
                entry,
                args.note.as_deref().unwrap_or(""),
                args.error_signature.as_deref().unwrap_or(""),
                "",
                user,
            )
            .await?;
        if noted.is_none() {
            // An auditor can name a number nobody has: settle it, a retry would never end.
            tracing::warn!(entry, "Audit feedback names an Issue that does not exist");
        }
        entry
    } else {
        submit_feedback(&tracker, &args, user).await?
    };
    webagent_administration_host::dashboard::audit(
        &Host(app),
        json!({"action": "feedback_filed", "occurrence_id": occurrence_id, "issue_entry": entry}),
    )
    .await
    .map_err(|error| anyhow::anyhow!(error.1))?;
    Ok(())
}

/// Submits one feedback Issue and returns its entry number. A request that matches an open Issue
/// by its signature adds no text there, so what it asks for is added as a comment.
async fn submit_feedback(
    tracker: &webagent_issue_reporting::Issues,
    args: &webagent_issue_reporting::WriteArgs,
    user: &str,
) -> anyhow::Result<i64> {
    let filed = tracker
        .submit(args, "", user)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Audit feedback Issue was not filed"))?;
    let entry = filed["entry"]
        .as_i64()
        .ok_or_else(|| anyhow::anyhow!("Filed Issue returned no entry number"))?;
    if filed["created"] == false {
        if let Some(text) = args.symptom.as_deref().filter(|text| !text.is_empty()) {
            tracker.comment(entry, text, user).await?;
        }
    }
    Ok(entry)
}

/// Delivers one open audit card into its builder chat as a server-built `audit_card`
/// component; a card whose delivery fails stays in the broker's list and is retried.
async fn deliver_card(admin: &App, app: &App, card: &Value) -> anyhow::Result<()> {
    let id = card["id"].as_str().unwrap_or_default().to_owned();
    let sid = card["session_id"].as_str().unwrap_or_default().to_owned();
    let owner = card["user_id"].as_str().unwrap_or_default();
    if !component_id(&id) || !session_id(&sid) || owner.is_empty() {
        anyhow::bail!("Build audit card is missing its session or owner");
    }
    let Some(builder) = owner_app(admin, app, owner, &format!("card:{id}")).await? else {
        return Ok(());
    };
    if builder.store.base_component(&sid, &id).await?.is_some() {
        return Ok(());
    }
    let (_, after_seq) = builder.store.chat_snapshot(&sid).await?;
    let created_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64);
    // The auditor chat for the card's stage, from the audit snapshot's launch sessions (none before the broker records it).
    let snapshot = webagent_administration_host::dashboard::audit(
        &Host(app),
        json!({"action": "snapshot", "audit_id": card["audit_id"]}),
    )
    .await
    .ok();
    // A failed lookup only drops the link; the card the audit waits on is still delivered.
    let auditor_sid = snapshot
        .as_ref()
        .and_then(|snapshot| auditor_session(snapshot, card["stage"].as_str().unwrap_or_default()));
    let document = json!({
        "schema_version": 1, "revision": 1, "kind": "component", "id": &id,
        "session_id": &sid, "updated_by_run": "audit", "created_at": created_at,
        "after_seq": after_seq, "origin": {"run_id": null, "call_id": null},
        "artifact": card_spec(card, auditor_sid.as_deref()),
    });
    builder
        .store
        .put(&format!("base_component:{sid}:{id}"), &document)
        .await?;
    builder.store.base_component_changed(&sid, &id, 1).await?;
    Ok(())
}

/// Marks a card the broker closed by itself as answered in its builder chat, with the broker's
/// note; a card already answered there, or never delivered, is left alone.
async fn settle_closed_card(admin: &App, app: &App, card: &Value) -> anyhow::Result<()> {
    let id = card["id"].as_str().unwrap_or_default().to_owned();
    let sid = card["session_id"].as_str().unwrap_or_default().to_owned();
    let owner = card["user_id"].as_str().unwrap_or_default();
    if !component_id(&id) || !session_id(&sid) || owner.is_empty() {
        anyhow::bail!("Closed build audit card is missing its session or owner");
    }
    let Some(builder) = owner_app(admin, app, owner, &format!("card:{id}")).await? else {
        return Ok(());
    };
    let Some(document) = builder.store.base_component(&sid, &id).await? else {
        return Ok(());
    };
    // The broker lists a closed card for an hour and the watch polls every 5 seconds: read
    // first, so a settled card never takes the database write lock again.
    if document["artifact"]["lifecycle"]["user_state"].is_string() {
        return Ok(());
    }
    let note = card["note"]
        .as_str()
        .map(str::trim)
        .filter(|note| !note.is_empty())
        .unwrap_or("The build broker closed this question; no answer is needed any more.");
    builder
        .store
        .base_component_settle(&sid, &id, &json!({"text": note}), note)
        .await?;
    Ok(())
}

/// The app acting as a delivery's owner account, or none once that account is really gone
/// (an operator task's owner such as `t480` never is an app account). `key` names the delivery.
async fn owner_app(admin: &App, app: &App, owner: &str, key: &str) -> anyhow::Result<Option<App>> {
    let exists = app.store.account_exists(owner).await;
    if !owner_exists(admin, owner, key, exists).await? {
        return Ok(None);
    }
    let mut builder = app.clone();
    builder.store = app.store.for_user(owner).await?;
    Ok(Some(builder))
}

/// Settles an owner lookup: true when the account exists; false when it is gone, recording the
/// reason in the administrator's store and logging it once (later polls stay silent); a failed
/// lookup (database busy, store not ready) is an error, so the poll retries it as before.
async fn owner_exists(
    admin: &App,
    owner: &str,
    key: &str,
    exists: anyhow::Result<bool>,
) -> anyhow::Result<bool> {
    if exists? {
        return Ok(true);
    }
    let record = format!("audit_delivery_given_up:{key}");
    if admin.store.get(&record).await?.is_none() {
        let reason = "the builder chat's owner account does not exist";
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        admin
            .store
            .put(
                &record,
                &json!({"owner": owner, "reason": reason, "at": at}),
            )
            .await?;
        tracing::warn!(
            delivery = key,
            owner,
            reason,
            "Build audit delivery given up"
        );
    }
    Ok(false)
}

/// Sends one audit card's answer to the build broker as the signed-in user and returns
/// the broker's `{card, audit}` outcome.
pub(crate) async fn answer_card(
    app: &App,
    sid: &str,
    card: &Value,
    answer: &Value,
) -> anyhow::Result<Value> {
    let request = answer_request(card, answer)?;
    let user = app.store.current_user_id();
    let fingerprint = json!(crate::digest(&json!(["v3_build_audit", user])));
    let identity = webagent_administration_host::trusted(user, sid, &fingerprint, false);
    let response = crate::tools::execute_host_trusted(
        "v3_build_audit",
        &request,
        sid,
        &app.build_socket,
        Some(identity),
        tokio_util::sync::CancellationToken::new(),
    )
    .await?;
    if response["status"] != "success" {
        anyhow::bail!(
            "Broker refused the audit card answer: {}",
            response["output"].as_str().unwrap_or("unknown refusal")
        );
    }
    Ok(response["output"].clone())
}

/// The broker request carrying one audit card's answer, refused when the card does not
/// answer through the build audit broker.
fn answer_request(card: &Value, answer: &Value) -> anyhow::Result<Value> {
    let action = &card["server_action"];
    let card_id = action["card_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| anyhow::anyhow!("Audit card has no card id"))?;
    if action["tool"] != "v3_build_audit" || action["action"] != "answer_card" {
        anyhow::bail!("Audit card does not answer through the build audit broker");
    }
    Ok(json!({"action": "answer_card", "card_id": card_id, "answer": answer}))
}

/// The note the builder reads with its next message after an audit card is answered:
/// the outcome and which criteria are still held, never the auditor's question.
pub(crate) fn answer_note(output: &Value) -> String {
    let outcome = &output["card"]["outcome"];
    let chosen = outcome["choice"]
        .as_str()
        .filter(|choice| !choice.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| {
            outcome["text"]
                .as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "answered".to_owned());
    let state = output["audit"]["state"].as_str().unwrap_or("unknown");
    let held: Vec<&str> = output["audit"]["held_criteria"]
        .as_array()
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let held = if held.is_empty() {
        "none".to_owned()
    } else {
        held.join(", ")
    };
    format!("[Audit card answered: {chosen}. Build audit state: {state}. Held criteria: {held}.]")
}

/// The owner's view of one builder chat's auditor launches: role, auditor chat, status and verdict word. Findings and auditor wording never leave the broker.
pub(crate) async fn session_launches_api(
    app: App,
    sid: String,
    embedded: bool,
) -> Result<Value, StatusCode> {
    let owner = app
        .chat_access
        .as_ref()
        .is_some_and(|access| access.is_owner());
    if !owner || embedded || !session_id(&sid) {
        return Err(StatusCode::FORBIDDEN);
    }
    let mut audits: Vec<String> = Vec::new();
    for fact in app.store.session_facts().await.unwrap_or_default() {
        if fact.parent_id.as_deref() != Some(sid.as_str()) {
            continue;
        }
        let record = app.store.session_record(&fact.id).await.ok().flatten();
        let audit = record.as_ref().and_then(|record| {
            (record["audit_builder_session_id"] == sid.as_str())
                .then(|| record["audit_id"].as_str())?
        });
        if let Some(audit) = audit.filter(|audit| !audits.iter().any(|seen| seen == audit)) {
            audits.push(audit.to_owned());
        }
    }
    if audits.is_empty() {
        return Ok(json!({"launches": []}));
    }
    let admin = crate::api::host_admin::watch_administrator(&app)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut reader = app.clone();
    reader.store = app
        .store
        .for_user(&admin)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut launches = Vec::new();
    for audit_id in audits {
        let snapshot = webagent_administration_host::dashboard::audit(
            &Host(&reader),
            json!({"action": "snapshot", "audit_id": audit_id}),
        )
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        // A forged audit id on someone's own chat never exposes another builder's audit.
        if snapshot["session_id"] == sid.as_str() {
            launches.extend(launch_rows(&snapshot));
        }
    }
    Ok(json!({"launches": launches}))
}

/// The auditor launch rows of one audit snapshot: role, auditor chat, status and, once finished, the verdict word.
fn launch_rows(snapshot: &Value) -> Vec<Value> {
    snapshot["launch_sessions"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter(|row| row["session_id"].is_string())
                .map(|row| {
                    let key = match row["role"].as_str() {
                        Some("prebuild") => "prebuild_verdict",
                        Some("postbuild") => "postbuild_verdict",
                        Some("dispute") => "dispute_verdict",
                        _ => "second_verdict",
                    };
                    let found = &snapshot[key];
                    let word = found.as_str().or_else(|| found["verdict"].as_str());
                    let verdict = if row["status"] == "finished" {
                        word
                    } else {
                        None
                    };
                    json!({"role": row["role"], "session_id": row["session_id"],
                        "status": row["status"], "verdict": verdict})
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `id` fits a chat component id.
fn component_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Whether `sid` fits a session id.
fn session_id(sid: &str) -> bool {
    !sid.is_empty()
        && sid.len() <= 128
        && sid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The newest auditor chat of the role that raised a card at this stage, if the broker recorded one.
fn auditor_session(snapshot: &Value, stage: &str) -> Option<String> {
    let role = match stage {
        "pre" => "prebuild",
        "post" => "postbuild",
        "dispute" => "dispute",
        _ => "second",
    };
    snapshot["launch_sessions"]
        .as_array()?
        .iter()
        .rev()
        .find(|row| row["role"] == role)
        .and_then(|row| row["session_id"].as_str())
        .filter(|sid| session_id(sid))
        .map(str::to_owned)
}

/// The chat component for one audit card: visibly from the auditor, tied to one criterion,
/// one to four choices plus free text, and answered back through the broker.
fn card_spec(card: &Value, auditor_sid: Option<&str>) -> Value {
    let id = card["id"].as_str().unwrap_or_default();
    let criterion = card["criterion"].as_str().unwrap_or_default();
    // The finding numbers a question about a finding is about (R1b); none on other cards.
    let numbers: Vec<u64> = card["findings"]
        .as_array()
        .map(|items| items.iter().filter_map(Value::as_u64).take(16).collect())
        .unwrap_or_default();
    let title = match numbers.as_slice() {
        [] => format!("Audit card — {criterion}"),
        _ if card["batch"] != "finding" => format!("Audit card — {criterion}"),
        [one] => format!("Audit card — finding {one}"),
        many => format!(
            "Audit card — findings {}",
            many.iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    let choices: Vec<Value> = card["choices"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter(|choice| choice.is_string())
                .take(4)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    json!({
        "id": id,
        "type": "audit_card",
        "title": title,
        "placement": "inline",
        "authority": "user_reply",
        "data": {"from": "auditor", "audit_id": card["audit_id"], "criterion": criterion,
            "stage": card["stage"], "prompt": card["question"], "choices": choices,
            "auditor_session_id": auditor_sid, "batch": card["batch"], "findings": numbers},
        "server_action": {"tool": "v3_build_audit", "action": "answer_card", "card_id": id},
        "lifecycle": {},
    })
}

/// The model the auditor's chat runs on: the agent roster's model for the chat's execution
/// mode (or the Default without a chat), resolved as message admission resolves it.
pub(crate) async fn auditor_model(
    app: &App,
    agent_id: &str,
    sid: Option<&str>,
) -> anyhow::Result<String> {
    let catalog = app.store.agent_model_catalog(agent_id).await?;
    let mode = match sid {
        Some(sid) => app
            .engine()
            .session_mode(sid)
            .await
            .ok()
            .and_then(|mode| mode["execution_mode"].as_str().map(str::to_owned)),
        None => None,
    };
    let plan = catalog.resolve_mode(agent_id, mode.as_deref())?;
    plan.candidates
        .first()
        .map(|candidate| candidate.upstream_model.clone())
        .ok_or_else(|| anyhow::anyhow!("Auditor agent has no usable text model"))
}

/// How long an agent must keep refusing a launch's chat before the broker hears of it: a busy
/// database gives `create_session` the same answers for a moment.
const REFUSED_FOR: Duration = Duration::from_secs(60);

/// How long a launch's chat may keep failing for another reason (a database, message or
/// mode error) before the broker hears of it.
const LATER_FOR: Duration = Duration::from_secs(120);

/// Why an auditor's chat did not start.
#[derive(Debug)]
enum NotStarted {
    /// Tried again at the next poll; reported once it kept failing for `LATER_FOR`. `step`
    /// and `status` name what failed for the broker, which never gets the error's own text.
    Later {
        error: anyhow::Error,
        step: &'static str,
        status: Option<StatusCode>,
    },
    /// The agent refuses the chat; reported once it did so for `REFUSED_FOR`.
    Refused(String),
    /// A setting somebody must fix; reported at once.
    Fault(String),
}

/// The refusals a wrong agent setting gives. A 409 (chat limit, changed revision) is not one.
fn setting_fault(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
    )
}

/// Whether a launch whose chat failed to start at `now` has failed for `LATER_FOR`: true once,
/// then its clock starts again. A 409 (chat limit, changed revision) is the app's own
/// back-pressure, not a fault, and clears the clock.
fn later_due(
    stuck: &mut HashMap<String, Instant>,
    id: &str,
    status: Option<StatusCode>,
    now: Instant,
) -> bool {
    if status == Some(StatusCode::CONFLICT) {
        stuck.remove(id);
        return false;
    }
    let since = *stuck.entry(id.to_owned()).or_insert(now);
    if now.saturating_duration_since(since) < LATER_FOR {
        return false;
    }
    stuck.remove(id);
    true
}

/// The broker's reason for a launch that kept failing: the step and its status, never the
/// error's text, which may quote the message.
fn later_reason(step: &str, status: Option<StatusCode>) -> String {
    let answer = status.map_or_else(|| "no answer".to_owned(), |status| status.to_string());
    format!(
        "the auditor's chat could not start for {} minutes: {step} kept failing ({answer})",
        LATER_FOR.as_secs() / 60
    )
}

/// Whether a refusal first seen at `since` has lasted long enough to be reported.
fn refusal_due(since: Instant, now: Instant) -> bool {
    now.saturating_duration_since(since) >= REFUSED_FOR
}

/// The auditor chat's title: the task id and the role, for example `models-abilities-redesign
/// pre-build audit`. An older launch without its task id keeps the audit id.
fn auditor_chat_title(role: &str, task_id: &str, audit_id: &str) -> String {
    let label = match role {
        "prebuild" => "pre-build",
        "postbuild" => "post-build",
        other => other,
    };
    if task_id.is_empty() {
        format!("Build audit {role} {audit_id}")
    } else {
        format!("{task_id} {label} audit")
    }
}

/// Stops an auditor whose release ended or changed, so it does not go on for nothing; a chat
/// with nothing running is left alone. No "stopped by the user" note is kept: the same chat may
/// judge the next version.
pub(crate) async fn stop_auditor(app: &App, sid: &str) -> anyhow::Result<()> {
    if !session_id(sid) {
        anyhow::bail!("Ended auditor chat has no valid id");
    }
    if app.store.active_runs_for(sid).await?.is_empty() {
        return Ok(());
    }
    crate::api::session_stop::stop_for_undo(app, sid, "audit-ended")
        .await
        .map_err(|error| anyhow::anyhow!(error.1))?;
    Ok(())
}

/// What a repeat audit's message starts with in the chat that judged the earlier version.
const NEW_VERSION: &str = "[A new version of the change you audited in this chat. What you read \
    of its changed files before may be out of date: judge this version, and read again what you \
    rely on.]\n\n";

/// Whether one of a chat's unfinished runs started before `launch` was made.
fn older_run(runs: &[Value], launch: &Value) -> bool {
    let made = launch["created_at"].as_f64().unwrap_or_default();
    runs.iter()
        .any(|run| run["created_at"].as_f64().is_some_and(|at| at < made))
}

/// Whether a repeat audit may go on in its earlier chat: the auditor's model is still `model`.
fn same_model(launch: &Value, model: &str) -> bool {
    launch["resume_model"].as_str() == Some(model)
}

/// The chat of this audit's previous auditor when a repeat audit can go on in it, or `None` for
/// a new chat: the broker names none, the chat is gone, or the auditor's model changed since.
pub(crate) async fn resumable_chat(app: &App, launch: &Value) -> anyhow::Result<Option<String>> {
    let Some(sid) = launch["resume_session_id"]
        .as_str()
        .filter(|sid| session_id(sid))
    else {
        return Ok(None);
    };
    if app
        .store
        .get(&webagent_host_core::key("session", sid))
        .await?
        .is_none()
    {
        return Ok(None);
    }
    let agent = launch["agent_id"].as_str().unwrap_or_default();
    let model = auditor_model(app, agent, Some(sid)).await?;
    Ok(same_model(launch, &model).then(|| sid.to_owned()))
}

/// The broker's message for a launch, marked as a new version in a chat that judged an earlier one.
fn opening(launch: &Value, resumed: bool) -> String {
    let text = launch["message"].as_str().unwrap_or_default();
    format!("{}{text}", if resumed { NEW_VERSION } else { "" })
}

fn unusable(launch: &Value, error: &str) -> String {
    let agent = launch["agent_id"].as_str().unwrap_or_default();
    format!("the auditor agent {agent} cannot be used: {error}")
}

/// Creates a launch's own chat; a retry finds the same one.
async fn create_auditor_chat(app: &App, launch: &Value) -> Result<String, NotStarted> {
    let id = launch["id"].as_str().unwrap_or_default();
    let audit_id = launch["audit_id"].as_str().unwrap_or_default();
    let created = crate::api::chat_sessions::create_session(
        State(app.clone()),
        Json(json!({
            "client_request_id": format!("audit-launch-{id}"),
            "title": auditor_chat_title(
                launch["role"].as_str().unwrap_or("auditor"),
                launch["task_id"].as_str().unwrap_or_default(),
                audit_id,
            ),
            "agent_id": launch["agent_id"].as_str().unwrap_or_default(),
            "audit_builder_session_id": launch["builder_session_id"],
            "audit_id": audit_id,
        })),
    )
    .await
    .map_err(|error| {
        if setting_fault(error.0) {
            NotStarted::Refused(unusable(launch, &error.1))
        } else {
            NotStarted::Later {
                error: anyhow::anyhow!(error.1),
                step: "creating the chat",
                status: Some(error.0),
            }
        }
    })?;
    created.0["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| NotStarted::Later {
            error: anyhow::anyhow!("Auditor session creation returned no id"),
            step: "creating the chat",
            status: None,
        })
}

/// Opens one launch's auditor chat, or goes on in the chat of its previous auditor
/// (`resumable_chat`), puts it in the launch's mode, then sends the broker's message. Session,
/// mode and message are each idempotent, so a retry repeats none of them.
async fn open_auditor_chat(app: &App, launch: &Value) -> Result<String, NotStarted> {
    let id = launch["id"].as_str().unwrap_or_default();
    let later = |step: &'static str| {
        move |error: anyhow::Error| NotStarted::Later {
            error,
            step,
            status: None,
        }
    };
    let earlier = resumable_chat(app, launch)
        .await
        .map_err(later("reading the earlier chat"))?;
    if let Some(sid) = &earlier {
        let runs = app.store.active_runs_for(sid).await;
        // A message to a running chat would wait behind the old version's audit. A run this
        // launch already started (its acknowledgement failed) goes on.
        if older_run(&runs.map_err(later("reading the earlier chat"))?, launch) {
            stop_auditor(app, sid)
                .await
                .map_err(later("stopping the earlier audit"))?;
        }
    }
    let resumed = earlier.is_some();
    let sid = match earlier {
        Some(sid) => sid,
        None => create_auditor_chat(app, launch).await?,
    };
    if let Some(mode) = launch["mode"].as_str() {
        enter_mode(app, &sid, mode)
            .await
            .map_err(|error| match error.0 {
                StatusCode::BAD_REQUEST => {
                    NotStarted::Fault(format!("the auditor agent has no mode {mode}"))
                }
                StatusCode::FORBIDDEN | StatusCode::NOT_FOUND => {
                    NotStarted::Fault(unusable(launch, &error.1))
                }
                status => NotStarted::Later {
                    error: anyhow::anyhow!(error.1),
                    step: "entering the mode",
                    status: Some(status),
                },
            })?;
    }
    let _ = crate::api::message_admission::send_app_message(
        app.clone(),
        sid.clone(),
        json!({
            "text": opening(launch, resumed),
            "client_message_id": format!("audit-message-{id}"),
        }),
    )
    .await
    .map_err(|error| NotStarted::Later {
        error: anyhow::anyhow!(error.1),
        step: "sending the message",
        status: Some(error.0),
    })?;
    Ok(sid)
}

/// Starts one launch's auditor chat (kind `launch`), or resolves the agent's model for a
/// registration, then acknowledges the launch with the broker. A chat that cannot start is
/// reported to the broker (`launch_failed`) instead; `refused` remembers since when each
/// launch's agent refuses its chat, `stuck` since when it fails for another reason.
async fn start_launch(
    app: &App,
    launch: &Value,
    refused: &mut HashMap<String, Instant>,
    stuck: &mut HashMap<String, Instant>,
) -> anyhow::Result<()> {
    let id = launch["id"].as_str().unwrap_or_default().to_owned();
    let kind = launch["kind"].as_str().unwrap_or("launch");
    let agent_id = launch["agent_id"].as_str().unwrap_or_default().to_owned();
    let mut session_id = Value::Null;
    if kind == "launch" {
        match open_auditor_chat(app, launch).await {
            Ok(sid) => {
                refused.remove(&id);
                stuck.remove(&id);
                session_id = json!(sid);
            }
            Err(NotStarted::Later {
                error,
                step,
                status,
            }) => {
                refused.remove(&id);
                if !later_due(stuck, &id, status, Instant::now()) {
                    return Err(error);
                }
                let reason = later_reason(step, status);
                tracing::error!(launch = %id, %reason, %error, "Build auditor could not start");
                return report_launch_failed(app, &id, &reason).await;
            }
            Err(NotStarted::Refused(reason)) => {
                stuck.remove(&id);
                let since = *refused.entry(id.clone()).or_insert_with(Instant::now);
                if !refusal_due(since, Instant::now()) {
                    anyhow::bail!(reason);
                }
                tracing::error!(launch = %id, %reason, "Build auditor could not start");
                return report_launch_failed(app, &id, &reason).await;
            }
            Err(NotStarted::Fault(reason)) => {
                stuck.remove(&id);
                tracing::error!(launch = %id, %reason, "Build auditor could not start");
                return report_launch_failed(app, &id, &reason).await;
            }
        }
    }
    let model_name = auditor_model(app, &agent_id, session_id.as_str()).await?;
    let family = model_family(&model_name);
    let request = json!({
        "action": "ack",
        "launch_id": id,
        "session_id": session_id,
        "model": model_name,
        "family": family,
        "agent_id": agent_id,
    });
    let user = app.store.current_user_id();
    let fingerprint = json!(crate::digest(&json!(["v3_build_audit", user])));
    let identity =
        webagent_administration_host::trusted(user, DASHBOARD_SESSION, &fingerprint, true);
    let response = crate::tools::execute_host_trusted(
        "v3_build_audit",
        &request,
        DASHBOARD_SESSION,
        &app.build_socket,
        Some(identity),
        tokio_util::sync::CancellationToken::new(),
    )
    .await?;
    if response["status"] != "success" {
        anyhow::bail!(
            "Broker refused the build audit acknowledgement: {}",
            response["output"].as_str().unwrap_or("unknown refusal")
        );
    }
    Ok(())
}

/// The model family a display model id belongs to: the first word of its short name.
fn model_family(model: &str) -> String {
    let short = model.rsplit('/').next().unwrap_or(model);
    let short = short.split(':').next().unwrap_or(short);
    short
        .split(|c| c == '.' || c == '_' || c == '-')
        .next()
        .unwrap_or(short)
        .to_lowercase()
}

#[cfg(test)]
mod feedback_tests {
    use super::submit_feedback;
    use serde_json::json;
    use webagent_issue_reporting::{Issues, WriteArgs};

    #[tokio::test]
    async fn later_remarks_on_a_docs_page_join_its_open_issue() {
        let folder = tempfile::tempdir().unwrap();
        let tracker = Issues::open(folder.path()).await.unwrap();
        let request = |symptom: &str| -> WriteArgs {
            serde_json::from_value(json!({
                "action": "submit", "kind": "bug", "feature": "docs", "priority": "low",
                "title": "Docs page needs a correction: docs/a.md", "symptom": symptom,
                "evidence": "Audit aud-1", "error_signature": "docs-page:docs/a.md",
            }))
            .unwrap()
        };
        let first = submit_feedback(&tracker, &request("name the limit"), "admin")
            .await
            .unwrap();
        let second = submit_feedback(&tracker, &request("say minutes"), "admin")
            .await
            .unwrap();
        assert_eq!(first, second);
        let entry = tracker.get(first).await.unwrap().unwrap().to_string();
        assert!(entry.contains("name the limit") && entry.contains("say minutes"));
    }
}

#[cfg(test)]
mod owner_tests {
    use super::{owner_exists, run_end, working_answer};
    use crate::store::StoreRootExt;

    #[test]
    fn only_a_run_that_ended_is_reported_and_only_a_bad_end_has_a_reason() {
        let end = |status: &str, error: &str| {
            run_end(&serde_json::json!({"status": status, "error": error}))
        };
        for going in ["queued", "running", "waiting_approval", "parked", "paused"] {
            assert!(end(going, "").is_none(), "{going}");
        }
        assert!(end("stopped", "").is_none());
        assert_eq!(end("completed", ""), Some(None));
        for bad in ["failed", "cancelled", "stopped"] {
            let reason = end(bad, "The model is unreachable").flatten().unwrap();
            assert!(reason.starts_with(&format!("its run {bad}: ")), "{reason}");
        }
    }

    #[test]
    fn the_broker_hears_only_when_it_asks_whether_an_auditor_works() {
        use serde_json::json;
        let asked = json!({"id": "l-1", "session_id": "s-1", "ask_working": true});
        let working = |last: Option<&serde_json::Value>| {
            let answer = working_answer(&asked, "l-1", last).unwrap();
            assert_eq!(answer["action"], "launch_working");
            assert_eq!(answer["launch_id"], "l-1");
            answer["working"].as_bool().unwrap()
        };
        for status in ["queued", "running"] {
            assert!(working(Some(&json!({"status": status}))), "{status}");
        }
        for status in [
            "completed",
            "stopped",
            "paused",
            "parked",
            "waiting_approval",
        ] {
            assert!(!working(Some(&json!({"status": status}))), "{status}");
        }
        assert!(!working(None), "a chat without a run");
        let not_asked = json!({"id": "l-1", "session_id": "s-1"});
        let running = json!({"status": "running"});
        assert_eq!(working_answer(&not_asked, "l-1", Some(&running)), None);
    }

    #[tokio::test]
    async fn a_gone_owner_is_given_up_once_with_a_recorded_reason() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        assert!(!owner_exists(&app, "t480", "card:card-1", Ok(false))
            .await
            .unwrap());
        let record = app
            .store
            .get("audit_delivery_given_up:card:card-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(record["owner"], "t480");
        assert_eq!(
            record["reason"],
            "the builder chat's owner account does not exist"
        );
        // A later poll keeps the first record and still delivers nothing.
        assert!(!owner_exists(&app, "t480", "card:card-1", Ok(false))
            .await
            .unwrap());
        let again = app
            .store
            .get("audit_delivery_given_up:card:card-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(again, record);
    }

    #[tokio::test]
    async fn a_failed_lookup_is_retried_and_never_counts_as_gone() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let busy = owner_exists(
            &app,
            "u1",
            "card:card-2",
            Err(anyhow::anyhow!("database is locked")),
        )
        .await;
        assert!(busy.is_err());
        assert!(app
            .store
            .get("audit_delivery_given_up:card:card-2")
            .await
            .unwrap()
            .is_none());
        assert!(owner_exists(&app, "u1", "card:card-2", Ok(true))
            .await
            .unwrap());
        assert!(app
            .store
            .get("audit_delivery_given_up:card:card-2")
            .await
            .unwrap()
            .is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::{
        auditor_chat_title, auditor_message, auditor_session, card_spec, component_id,
        later_messages_request, launch_rows, model_family, model_outage, older_run, opening,
        same_model, session_id, NEW_VERSION,
    };
    use serde_json::{json, Value};

    #[test]
    fn a_repeat_audit_goes_on_in_its_chat_only_with_the_same_model() {
        let launch = json!({"message": "Judge", "resume_model": "m-1", "created_at": 100.5});
        assert!(same_model(&launch, "m-1"));
        assert!(!same_model(&launch, "m-2"));
        assert!(!same_model(&json!({}), "m-1"));
        assert_eq!(opening(&launch, false), "Judge");
        assert_eq!(opening(&launch, true), format!("{NEW_VERSION}Judge"));
        // The earlier version's run is stopped; the one this launch started is not.
        assert!(older_run(&[json!({"created_at": 40})], &launch));
        assert!(!older_run(&[json!({"created_at": 103})], &launch));
        assert!(!older_run(&[], &launch));
    }

    #[test]
    fn an_auditor_chat_is_titled_by_its_task_and_role() {
        assert_eq!(
            auditor_chat_title(
                "prebuild",
                "models-abilities-redesign",
                "aud-0123456789abcdef"
            ),
            "models-abilities-redesign pre-build audit"
        );
        assert_eq!(
            auditor_chat_title("postbuild", "task-1", "aud-1"),
            "task-1 post-build audit"
        );
        assert_eq!(
            auditor_chat_title("dispute", "task-1", "aud-1"),
            "task-1 dispute audit"
        );
        assert_eq!(
            auditor_chat_title("prebuild", "", "aud-0123456789abcdef"),
            "Build audit prebuild aud-0123456789abcdef"
        );
    }

    #[test]
    fn a_model_outage_is_told_apart_from_other_stops() {
        // #448, #499: these stops share one place with no cause, so one outage is one entry.
        assert_eq!(
            model_outage("its run stopped: The model is unreachable"),
            Some("build auditors: model unreachable")
        );
        assert_eq!(
            model_outage(
                "its run failed: The provider's usage limit for this account was reached; \
                 try again after it resets"
            ),
            Some("build auditors: model usage limit reached")
        );
        assert_eq!(
            model_outage("its run stopped: the context window is full"),
            None
        );
    }

    #[test]
    fn later_messages_carry_only_the_users_newest_words_with_their_send_time() {
        let mut rows: Vec<Value> = (0..25)
            .map(
                |n| json!({"role":"user","content":format!("m{n}"),"created_at":1_700_000_000 + n}),
            )
            .collect();
        rows.push(json!({"role":"user","message_kind":"agent_message","content":"steer","created_at":1_800_000_000}));
        rows.push(json!({"role":"assistant","content":"reply","created_at":1_800_000_001}));
        let request = later_messages_request("aud-1", &rows);
        assert_eq!(request["action"], "later_messages");
        assert_eq!(request["audit_id"], "aud-1");
        let messages = request["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 20);
        assert_eq!(messages[0]["text"], "m5");
        assert_eq!(
            messages[19],
            json!({"role":"user","text":"m24","at":1_700_000_024})
        );
    }

    #[test]
    fn an_audit_card_spec_is_from_the_auditor_and_answers_through_the_broker() {
        let card = json!({"id":"card-abc123","audit_id":"audit-1","session_id":"s-1",
            "criterion":"guide","stage":"pre",
            "question":"Maximum fix rounds reached; decide how to continue.",
            "choices":["Proceed on best guess","Stop this change"]});
        let spec = card_spec(&card, Some("aud-s"));
        assert_eq!(spec["data"]["auditor_session_id"], "aud-s");
        assert!(card_spec(&card, None)["data"]["auditor_session_id"].is_null());
        assert_eq!(spec["id"], "card-abc123");
        assert_eq!(spec["type"], "audit_card");
        assert_eq!(spec["authority"], "user_reply");
        assert_eq!(spec["title"], "Audit card — guide");
        assert_eq!(spec["data"]["from"], "auditor");
        assert_eq!(spec["data"]["criterion"], "guide");
        assert_eq!(spec["data"]["prompt"], card["question"]);
        assert_eq!(spec["data"]["choices"], card["choices"]);
        assert_eq!(spec["server_action"]["tool"], "v3_build_audit");
        assert_eq!(spec["server_action"]["action"], "answer_card");
        assert_eq!(spec["server_action"]["card_id"], "card-abc123");
        assert!(component_id("card-abc123") && !component_id("bad id") && !component_id(""));
        assert!(session_id("s-1") && !session_id("s 1") && !session_id(""));
    }

    #[test]
    fn the_card_links_the_newest_auditor_chat_of_its_stage() {
        let snapshot = json!({"launch_sessions": [
            {"role": "prebuild", "session_id": "old"},
            {"role": "prebuild", "session_id": "new"},
            {"role": "postbuild", "session_id": "post"}]});
        assert_eq!(auditor_session(&snapshot, "pre").as_deref(), Some("new"));
        assert_eq!(auditor_session(&snapshot, "post").as_deref(), Some("post"));
        assert_eq!(auditor_session(&snapshot, "second"), None);
        let bad = json!({"launch_sessions": [{"role": "prebuild", "session_id": "bad id"}]});
        assert_eq!(auditor_session(&bad, "pre"), None);
    }

    #[test]
    fn launch_rows_carry_role_status_and_verdict_but_no_findings() {
        let snapshot = json!({"prebuild_verdict": "pass", "postbuild_verdict": null,
            "findings": ["secret wording"],
            "launch_sessions": [
                {"role": "prebuild", "session_id": "a", "status": "finished"},
                {"role": "postbuild", "session_id": "b", "status": "launched"},
                {"role": "postbuild", "session_id": null, "status": "pending"}]});
        let rows = launch_rows(&snapshot);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            json!({"role": "prebuild", "session_id": "a", "status": "finished", "verdict": "pass"})
        );
        assert!(rows[1]["verdict"].is_null());
        assert!(!json!(rows).to_string().contains("secret"));
    }

    #[test]
    fn an_auditor_message_is_marked_once_and_cut_to_fit_a_message() {
        assert_eq!(
            auditor_message("aud-1", "  Fix finding 3.  ").as_deref(),
            Some("[From the build auditor, not the user. Build audit aud-1: Fix finding 3.]")
        );
        let marked = "[From the build auditor, not the user. Already marked]";
        assert_eq!(auditor_message("aud-1", marked).as_deref(), Some(marked));
        assert_eq!(auditor_message("aud-1", "  \n "), None);
        let long = auditor_message("aud-1", &"é".repeat(20_000)).unwrap();
        assert!(long.len() < 65_536, "{}", long.len());
        assert!(long.contains("(cut; read the rest with build_status action=status"));
        assert!(long.ends_with(']'));
    }

    #[test]
    fn later_messages_leave_out_the_build_audits_own_messages() {
        let note = auditor_message("aud-1", "Fix finding 3.").unwrap();
        let rows = vec![
            json!({"role":"user","content":"Fix the docs"}),
            json!({"role":"user","content":note}),
        ];
        let messages = later_messages_request("aud-1", &rows)["messages"].clone();
        assert_eq!(messages, json!([{"role":"user","text":"Fix the docs"}]));
    }

    #[test]
    fn a_dispute_check_has_its_own_row_and_link() {
        let snapshot = json!({"dispute_verdict": {"verdict": "revise"}, "launch_sessions": [
            {"role": "prebuild", "session_id": "pre", "status": "finished"},
            {"role": "dispute", "session_id": "dis", "status": "finished"}]});
        let rows = launch_rows(&snapshot);
        assert_eq!(rows[1]["role"], "dispute");
        assert_eq!(rows[1]["verdict"], "revise");
        assert_eq!(
            auditor_session(&snapshot, "dispute").as_deref(),
            Some("dis")
        );
        assert_eq!(auditor_session(&snapshot, "pre").as_deref(), Some("pre"));
    }

    #[test]
    fn a_finding_card_is_titled_by_its_finding_numbers() {
        let card = |findings: Value| {
            json!({"id": "card-1", "audit_id": "aud-1", "criterion": "c1", "stage": "pre",
                "question": "What should happen?", "batch": "finding", "findings": findings,
                "choices": ["Proceed anyway", "Fix it first", "Stop this change"]})
        };
        let one = card_spec(&card(json!([3])), None);
        assert_eq!(one["title"], "Audit card — finding 3");
        assert_eq!(one["data"]["batch"], "finding");
        assert_eq!(one["data"]["findings"], json!([3]));
        assert_eq!(
            card_spec(&card(json!([3, 4])), None)["title"],
            "Audit card — findings 3, 4"
        );
        let none = card_spec(&card(Value::Null), None);
        assert_eq!(none["title"], "Audit card — c1");
        assert_eq!(none["data"]["findings"], json!([]));
    }

    #[test]
    fn model_family_uses_the_first_word_of_the_short_model_name() {
        assert_eq!(model_family("openai/gpt-5.1:latest"), "gpt");
        assert_eq!(model_family("anthropic/claude-sonnet-4"), "claude");
        assert_eq!(model_family("deepseek-v3.2"), "deepseek");
        assert_eq!(model_family(""), "");
    }
}

#[cfg(test)]
mod launch_chat_tests {
    use super::{launch_chat, limited_start};
    use serde_json::json;
    use std::cell::RefCell;

    /// Runs a start whose step `fails` (1 to 4, or 0 for none) errors; returns the steps that ran.
    async fn steps_run(fails: usize) -> Vec<usize> {
        let ran = RefCell::new(Vec::new());
        let step = |number: usize| {
            let ran = &ran;
            async move {
                ran.borrow_mut().push(number);
                anyhow::ensure!(number != fails, "step {number} failed");
                Ok(())
            }
        };
        let result = limited_start(step(1), step(2), step(3), step(4)).await;
        assert_eq!(result.is_ok(), fails == 0);
        ran.into_inner()
    }

    #[tokio::test]
    async fn a_run_skips_approvals_and_gets_its_message_only_once_the_broker_limits_its_chat() {
        assert_eq!(steps_run(0).await, [1, 2, 3, 4]);
        assert_eq!(steps_run(1).await, [1]);
        assert_eq!(steps_run(2).await, [1, 2]);
        assert_eq!(steps_run(3).await, [1, 2, 3]);
    }

    #[test]
    fn a_launch_chat_needs_an_id_and_a_message() {
        let launch = json!({"id": "run-1a2b", "message": "  Read this problem.  "});
        assert_eq!(
            launch_chat("Broker Steward", &launch),
            Some((
                "Broker Steward run-1a2b".to_owned(),
                "Read this problem.".to_owned()
            ))
        );
        assert_eq!(
            launch_chat(
                "Broker Steward",
                &json!({"id": "run-1a2b", "message": "  "})
            ),
            None
        );
        assert_eq!(
            launch_chat("Broker Steward", &json!({"id": "bad id!", "message": "x"})),
            None
        );
        assert_eq!(
            launch_chat("Broker Steward", &json!({"message": "x"})),
            None
        );
    }
}

#[cfg(test)]
mod mode_tests {
    use super::{
        card_spec, open_auditor_chat, refusal_due, setting_fault, settle_closed_card,
        skip_approvals, NotStarted, REFUSED_FOR,
    };
    use crate::store::session::ChatSessionStoreExt;
    use crate::{App, EngineAppExt};
    use axum::http::StatusCode;
    use serde_json::{json, Value};
    use std::time::{Duration, Instant};

    fn launch(id: &str, mode: Value) -> Value {
        let mut launch = json!({"id": id, "kind": "launch", "role": "prebuild",
            "audit_id": "aud-0123456789abcdef", "agent_id": "shared_default",
            "builder_session_id": null, "message": "Judge this"});
        if !mode.is_null() || id.ends_with("null") {
            launch["mode"] = mode;
        }
        launch
    }

    async fn mode_of(app: &App, sid: &str) -> (String, u64) {
        let mode = app.engine().session_mode(sid).await.unwrap();
        (
            mode["execution_mode"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            mode["revision"].as_u64().unwrap_or_default(),
        )
    }

    async fn user_messages(app: &App, sid: &str) -> Vec<String> {
        let (rows, _) = app.store.chat_snapshot(sid).await.unwrap();
        rows.iter()
            .filter(|row| row["role"] == "user")
            .map(|row| row["content"].as_str().unwrap_or_default().to_owned())
            .collect()
    }

    #[tokio::test]
    async fn a_launch_enters_its_mode_before_its_first_message() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = open_auditor_chat(&app, &launch("launch-0123456789ab", json!("plan")))
            .await
            .unwrap();
        assert_eq!(mode_of(&app, &sid).await, ("plan".to_owned(), 1));
        assert_eq!(user_messages(&app, &sid).await, ["Judge this"]);
    }

    #[tokio::test]
    async fn a_retried_launch_keeps_one_chat_one_message_and_one_mode_change() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let one = launch("launch-0123456789ab", json!("plan"));
        let first = open_auditor_chat(&app, &one).await.unwrap();
        let again = open_auditor_chat(&app, &one).await.unwrap();
        assert_eq!(first, again);
        assert_eq!(user_messages(&app, &first).await.len(), 1);
        assert_eq!(mode_of(&app, &first).await.1, 1);
    }

    #[tokio::test]
    async fn a_launch_without_a_mode_keeps_the_agents_default() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        for id in ["launch-mode-null", "launch-mode-missing"] {
            let sid = open_auditor_chat(&app, &launch(id, Value::Null))
                .await
                .unwrap();
            assert_eq!(mode_of(&app, &sid).await.1, 0, "{id}");
            assert_eq!(user_messages(&app, &sid).await, ["Judge this"], "{id}");
        }
    }

    #[tokio::test]
    async fn a_missing_mode_is_a_fault_and_sends_nothing() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let one = launch("launch-0123456789ab", json!("prebuild"));
        match open_auditor_chat(&app, &one).await {
            Err(NotStarted::Fault(reason)) => {
                assert_eq!(reason, "the auditor agent has no mode prebuild");
            }
            other => panic!("expected a fault, got {other:?}"),
        }
        // The receipt returns the chat the failed launch created.
        let created = crate::api::chat_sessions::create_session(
            crate::State(app.clone()),
            axum::Json(json!({
                "client_request_id": "audit-launch-launch-0123456789ab",
                "title": "Build audit prebuild aud-0123456789abcdef",
                "agent_id": "shared_default",
                "audit_builder_session_id": null,
                "audit_id": "aud-0123456789abcdef",
            })),
        )
        .await
        .unwrap();
        let sid = created.0["id"].as_str().unwrap().to_owned();
        assert!(user_messages(&app, &sid).await.is_empty());
    }

    #[tokio::test]
    async fn an_unusable_agent_is_refused_with_its_name() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let mut one = launch("launch-0123456789ab", json!("plan"));
        one["agent_id"] = json!("agent-missing");
        match open_auditor_chat(&app, &one).await {
            Err(NotStarted::Refused(reason)) => assert!(
                reason.starts_with("the auditor agent agent-missing cannot be used: "),
                "{reason}"
            ),
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn only_setting_faults_are_reported() {
        for status in [
            StatusCode::BAD_REQUEST,
            StatusCode::FORBIDDEN,
            StatusCode::NOT_FOUND,
        ] {
            assert!(setting_fault(status), "{status}");
        }
        for status in [
            StatusCode::CONFLICT,
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::SERVICE_UNAVAILABLE,
        ] {
            assert!(!setting_fault(status), "{status}");
        }
    }

    #[test]
    fn a_refusal_is_reported_only_after_a_minute() {
        let since = Instant::now();
        assert!(!refusal_due(since, since));
        assert!(!refusal_due(since, since + Duration::from_secs(59)));
        assert!(refusal_due(since, since + REFUSED_FOR));
    }

    /// What each build agent can use as the app makes it, read from the real abilities: the Steward nothing beyond an
    /// unattended run, or no run would start; the auditor its reading tools, none of which asks first. A test has no
    /// plug-ins, so the auditor's own tools are not listed here (`build_agents` tests its settings).
    #[tokio::test]
    async fn the_build_agents_start_with_only_the_tools_their_runs_may_have() {
        use crate::agent_storage::AgentStorageStoreExt;
        let (_root, app) = crate::runtime_tests::fixture().await;
        for agent in &webagent_agents::build_agents::ALL {
            app.store.ensure_build_agent(agent).await.unwrap();
        }
        let listing = |agent: &'static str| {
            crate::api::ability_admin::read(
                crate::State(app.clone()),
                axum::Extension(json!({"_user_id": "admin"})),
                axum::extract::Path(agent.to_owned()),
            )
        };
        let steward = listing("broker_steward").await.unwrap();
        // Test builds alone have this tool.
        let fixture = "test_owner_purchase";
        let mut beyond =
            webagent_administration::steward::tools_beyond_a_run(&steward.0["abilities"]);
        beyond.retain(|name| name != fixture);
        assert!(beyond.is_empty(), "{beyond:?}");
        let auditor = listing("build_auditor").await.unwrap();
        let mut usable: Vec<(&str, &str)> = auditor.0["abilities"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|ability| ability["tools"].as_array())
            .flatten()
            .filter(|tool| {
                tool["name"] != fixture
                    && tool["runtime_control"] != true
                    && tool["effective"]["permission"] != "off"
            })
            .map(|tool| {
                let permission = tool["effective"]["permission"].as_str().unwrap_or("none");
                (tool["name"].as_str().unwrap(), permission)
            })
            .collect();
        usable.sort_unstable();
        let reading = [
            "background_calls_cancel",
            "background_calls_read",
            "file_list",
            "file_read",
            "file_search",
            "issue_read",
            "list_skills",
            "load_skill",
            "read_attachment",
            "recall_compacted",
            "search_this_session",
            "state_inspect",
            "task_list_read",
            "task_list_write",
        ];
        assert_eq!(usable, reading.map(|name| (name, "allow")));
    }

    /// A build agent made before the new manifest defaults has levels with no saved choice for its
    /// switched-off abilities; the next start saves them off, and keeps a choice already saved.
    #[tokio::test]
    async fn an_existing_build_agent_gets_its_switched_off_abilities_saved_off() {
        use crate::agent_storage::AgentStorageStoreExt;
        use webagent_access::capabilities::Exposure;
        let (_root, app) = crate::runtime_tests::fixture().await;
        let agent = &webagent_agents::build_agents::ALL[1];
        app.store.ensure_build_agent(agent).await.unwrap();
        use webagent_access_host_storage::CapabilityStore as _;
        // As the published app left it: the operator level names only what the agent works with.
        let levels = app.store.capability_levels(agent.id).await.unwrap();
        let mut operator = levels.levels["operator"].clone();
        operator
            .ability_exposure
            .retain(|_, exposure| *exposure != Exposure::Off);
        operator
            .ability_exposure
            .insert("web_search".into(), Exposure::Loaded);
        app.store
            .save_capability_level(agent.id, operator, levels.revision)
            .await
            .unwrap();
        app.store.ensure_build_agent(agent).await.unwrap();
        let operator =
            app.store.capability_levels(agent.id).await.unwrap().levels["operator"].clone();
        assert_eq!(operator.ability_exposure["credentials"], Exposure::Off);
        assert_eq!(operator.ability_exposure["web_search"], Exposure::Loaded);
    }

    #[tokio::test]
    async fn a_steward_chat_still_enters_auto_once() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        skip_approvals(&app, &sid).await.unwrap();
        skip_approvals(&app, &sid).await.unwrap();
        assert_eq!(mode_of(&app, &sid).await, ("auto".to_owned(), 1));
    }

    /// Stores an open audit card in `sid` as `deliver_card` does.
    async fn store_card(app: &App, sid: &str, id: &str) {
        let card = json!({"id": id, "audit_id": "aud-0123456789abcdef", "session_id": sid,
            "criterion": "c1", "stage": "pre", "question": "Proceed?",
            "choices": ["Proceed anyway", "Stop this change"]});
        let document = json!({
            "schema_version": 1, "revision": 1, "kind": "component", "id": id,
            "session_id": sid, "updated_by_run": "audit", "created_at": 0,
            "after_seq": 0, "origin": {"run_id": null, "call_id": null},
            "artifact": card_spec(&card, None),
        });
        app.store
            .put(&format!("base_component:{sid}:{id}"), &document)
            .await
            .unwrap();
    }

    fn closed(sid: &str, id: &str) -> Value {
        json!({"id": id, "audit_id": "aud-0123456789abcdef", "session_id": sid,
            "user_id": "admin", "note": " No answer is needed any more: the task was abandoned. "})
    }

    #[tokio::test]
    async fn a_closed_card_is_settled_once_and_an_answer_is_kept() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        store_card(&app, &sid, "card-closed").await;
        let note = "No answer is needed any more: the task was abandoned.";
        settle_closed_card(&app, &app, &closed(&sid, "card-closed"))
            .await
            .unwrap();
        settle_closed_card(&app, &app, &closed(&sid, "card-closed"))
            .await
            .unwrap();
        let settled = app
            .store
            .base_component(&sid, "card-closed")
            .await
            .unwrap()
            .unwrap();
        let lifecycle = &settled["artifact"]["lifecycle"];
        assert_eq!(lifecycle["user_state"], "answered");
        assert_eq!(lifecycle["answer"]["text"], note);
        assert_eq!(settled["revision"], 2);
        // A card the user already answered keeps that answer.
        store_card(&app, &sid, "card-answered").await;
        app.store
            .base_component_settle(&sid, "card-answered", &json!({"text": "Mine"}), "mine")
            .await
            .unwrap();
        let before = app
            .store
            .base_component(&sid, "card-answered")
            .await
            .unwrap()
            .unwrap();
        settle_closed_card(&app, &app, &closed(&sid, "card-answered"))
            .await
            .unwrap();
        let after = app
            .store
            .base_component(&sid, "card-answered")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after, before);
        assert_eq!(after["artifact"]["lifecycle"]["answer"]["text"], "Mine");
    }

    #[tokio::test]
    async fn a_closed_card_that_never_reached_the_chat_is_ignored() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        settle_closed_card(&app, &app, &closed(&sid, "card-never"))
            .await
            .unwrap();
        assert!(app
            .store
            .base_component(&sid, "card-never")
            .await
            .unwrap()
            .is_none());
    }
}

#[cfg(test)]
mod note_tests {
    use super::send_builder_note;
    use crate::store::session::ChatSessionStoreExt;
    use crate::App;
    use serde_json::{json, Value};

    async fn user_messages(app: &App, sid: &str) -> Vec<String> {
        let (rows, _) = app.store.chat_snapshot(sid).await.unwrap();
        rows.iter()
            .filter(|row| row["role"] == "user")
            .map(|row| row["content"].as_str().unwrap_or_default().to_owned())
            .collect()
    }

    fn note(id: &str, sid: &str, text: &str) -> Value {
        json!({"id": id, "audit_id": "aud-1", "session_id": sid, "user_id": "admin", "text": text})
    }

    #[tokio::test]
    async fn a_builder_note_is_sent_once_under_its_id() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        for id in ["ver-0123456789abcdef", "card-0123456789ab"] {
            let one = note(id, &sid, "Fix finding 3.");
            send_builder_note(app.clone(), &one).await.unwrap();
            send_builder_note(app.clone(), &one).await.unwrap();
            // The same id with a changed text counts as sent.
            send_builder_note(app.clone(), &note(id, &sid, "Changed text."))
                .await
                .unwrap();
        }
        let messages = user_messages(&app, &sid).await;
        assert_eq!(messages.len(), 2, "{messages:?}");
        assert!(messages
            .iter()
            .all(|text| text.starts_with("[From the build auditor, not the user.")));
    }

    /// Issue 920: text the app writes may quote code that looks like a written-out password. It is
    /// delivered, while the same text from a person is refused.
    #[tokio::test]
    async fn the_secret_guard_leaves_messages_the_app_writes_alone() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let text = format!("Read this line: {}{}", "password: ", "Example12345x");
        let typed = crate::api::message_admission::send_message(
            app.clone(),
            sid.clone(),
            json!({"text": text, "client_message_id": "typed-1"}),
        )
        .await;
        assert_eq!(
            typed.err().map(|error| error.0),
            Some(axum::http::StatusCode::UNPROCESSABLE_ENTITY)
        );
        send_builder_note(app.clone(), &note("ver-secret", &sid, &text))
            .await
            .unwrap();
        super::send_launch_message(&app, "steward", &json!({"id": "run-1"}), &sid, &text)
            .await
            .unwrap();
        let messages = user_messages(&app, &sid).await;
        assert_eq!(messages.len(), 2, "{messages:?}");
        assert!(messages.iter().all(|message| message.contains(&text)));
    }

    #[tokio::test]
    async fn a_note_for_a_missing_chat_writes_nothing() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        send_builder_note(app.clone(), &note("ver-1", "no-such-chat", "Fix it."))
            .await
            .unwrap();
        assert!(app
            .store
            .get(&crate::key("session", "no-such-chat"))
            .await
            .unwrap()
            .is_none());
    }
}

#[cfg(test)]
mod later_tests {
    use super::{forget_streaks_after, later_due, later_reason, LATER_FOR};
    use axum::http::StatusCode;
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    const BUSY: Option<StatusCode> = Some(StatusCode::SERVICE_UNAVAILABLE);

    #[test]
    fn a_launch_failing_for_under_two_minutes_stays_quiet() {
        let mut stuck = HashMap::new();
        let start = Instant::now();
        for seconds in [0, 5, 60, 119] {
            assert!(!later_due(
                &mut stuck,
                "launch-1",
                BUSY,
                start + Duration::from_secs(seconds)
            ));
        }
    }

    #[test]
    fn a_launch_failing_for_two_minutes_is_reported_once() {
        let mut stuck = HashMap::new();
        let start = Instant::now();
        assert!(!later_due(&mut stuck, "launch-1", BUSY, start));
        assert!(later_due(&mut stuck, "launch-1", None, start + LATER_FOR));
        // The clock starts again, so the next poll does not report it a second time.
        assert!(!later_due(
            &mut stuck,
            "launch-1",
            BUSY,
            start + LATER_FOR + Duration::from_secs(5)
        ));
        // Each launch keeps its own clock.
        assert!(!later_due(&mut stuck, "launch-2", BUSY, start + LATER_FOR));
    }

    #[test]
    fn recovery_or_a_conflict_resets_the_clock() {
        let mut stuck = HashMap::new();
        let start = Instant::now();
        assert!(!later_due(&mut stuck, "launch-1", BUSY, start));
        // A started chat removes the entry (start_launch); a later failure starts afresh.
        stuck.remove("launch-1");
        assert!(!later_due(&mut stuck, "launch-1", BUSY, start + LATER_FOR));
        // A 409 is back-pressure: it clears the clock and never reports.
        let conflict = Some(StatusCode::CONFLICT);
        assert!(!later_due(
            &mut stuck,
            "launch-1",
            conflict,
            start + LATER_FOR * 2
        ));
        assert!(!stuck.contains_key("launch-1"));
        assert!(!later_due(
            &mut stuck,
            "launch-1",
            conflict,
            start + LATER_FOR * 9
        ));
    }

    #[test]
    fn a_failed_poll_forgets_every_streak_and_a_good_one_keeps_them() {
        // A failure at 0, then the broker is unreachable for 3 minutes: the next failure is
        // the first of a new streak, not two minutes of failing.
        let mut refused = HashMap::from([("launch-2".to_owned(), Instant::now())]);
        let mut stuck = HashMap::new();
        let start = Instant::now();
        assert!(!later_due(&mut stuck, "launch-1", BUSY, start));
        forget_streaks_after(&Ok::<(), ()>(()), &mut refused, &mut stuck);
        assert!(stuck.contains_key("launch-1") && refused.contains_key("launch-2"));
        forget_streaks_after(&Err::<(), _>("unavailable"), &mut refused, &mut stuck);
        assert!(stuck.is_empty() && refused.is_empty());
        assert!(!later_due(
            &mut stuck,
            "launch-1",
            BUSY,
            start + Duration::from_secs(180)
        ));
    }

    #[test]
    fn the_reason_names_the_step_and_status_only() {
        assert_eq!(
            later_reason(
                "sending the message",
                Some(StatusCode::INTERNAL_SERVER_ERROR)
            ),
            "the auditor's chat could not start for 2 minutes: sending the message kept failing \
             (500 Internal Server Error)"
        );
        assert!(later_reason("creating the chat", None).ends_with("(no answer)"));
    }
}
