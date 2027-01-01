//! Message admission: the chat send endpoint and the shared preparation that turns a
//! request into a durable user message and its run. Panel answers, follow-ups, direct
//! messages and extension sends all admit through `prepare_message`/`send_message`.
use super::chat::{command, current_workflow_policy};
use super::{
    assembled_agent_instructions, attachments, bad, conflict, digest, json, key, memory,
    model_selection, now, outside_port, provider, public_run, required, session_agent_id, status,
    uploads, uuid, workflow, ApiError, App, Json, Path, State, StatusCode, Value,
};
use crate::model_selection::ModelSelectionStoreExt;
use crate::store::participation::ParticipationStoreExt;
use crate::store::session::FollowupQueueStoreExt;
use crate::store::storage_limits::StorageLimitsStoreExt;
use crate::store::StoreRootExt;
use crate::EngineAppExt;
use webagent_access::chat_people;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_app_models::ModelsAppExt;
use webagent_chat::controls::{Action, Viewer};
use webagent_chat_host_storage::SharedChatStore;
use webagent_engine::runtime::speakers;
use webagent_models::catalog_switch::refused_text;
use webagent_outside_agents::Connection;

/// Fields only the server sets: a panel answer (`/components/{cid}/answer`), the outside agent it
/// came through, and a compaction-only run (`/compact` on an idle chat).
const SERVER_FIELDS: [&str; 6] = [
    "component_id",
    "component_answer",
    "component_revision",
    "answered_through",
    "compaction_only",
    "outside",
];

pub(crate) async fn send(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> std::result::Result<(StatusCode, Json<Value>), ApiError> {
    if SERVER_FIELDS.iter().any(|field| body.get(field).is_some()) {
        return Err(bad("Answer panels through their answer endpoint"));
    }
    match send_message(app.clone(), id.clone(), body).await {
        Err(error) => Err(explain_blocked(&app, &id, error).await),
        sent => sent,
    }
}

/// [`send`] as the chat page's route: a refusal that tells its reader to add credit names the
/// page's button for it (`action`), since an error carries only its text.
pub(crate) async fn send_route(
    state: State<App>,
    path: Path<String>,
    body: Json<Value>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    match send(state, path, body).await {
        Err(ApiError(code, error)) if webagent_models::catalog_switch::offers_credit(&error) => {
            let refusal = json!({"error":error,"action":"add_credit"});
            (code, Json(refusal)).into_response()
        }
        answer => secret_response(answer),
    }
}

/// A send's answer as its route returns it: a secret guard refusal also carries its
/// `secret_guard` part (step, whether Send anyway is offered, the `secret_override` it sends).
pub(crate) fn secret_response(
    answer: std::result::Result<(StatusCode, Json<Value>), ApiError>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    match answer {
        Err(ApiError(code, error)) => match webagent_access::secret_guard::detail_of(&error) {
            Some(detail) => {
                (code, Json(json!({"error":error,"secret_guard":detail}))).into_response()
            }
            None => ApiError(code, error).into_response(),
        },
        sent => sent.into_response(),
    }
}

/// The agent's decrypted record, when it can be read.
async fn agent_metadata(app: &App, agent: &str) -> Option<Value> {
    let store = app.store.for_agent(agent).await.ok()?;
    let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
        .bind(agent)
        .fetch_one(&store.agent_pool)
        .await
        .ok()?;
    store.unseal_agent(&raw).ok()
}

/// The secret guard (docs/secret-guard.md) on a person's words in chat `sid`: the message
/// `texts` (its text and attached text files) and `body`'s `secret_override`. A refusal is HTTP
/// 422 with the guard's text, and nothing is stored. Texts without a match cost no lookup. An
/// unreadable agent record keeps the guard on with its defaults. An outside agent gets no Send
/// anyway: its person cannot see the warning.
async fn secret_check(
    app: &App,
    sid: &str,
    agent_id: &str,
    body: &Value,
    texts: &[&str],
    outside: bool,
) -> std::result::Result<(), ApiError> {
    use webagent_access::secret_guard as guard;
    if texts.iter().all(|text| guard::find(text).is_empty()) {
        return Ok(());
    }
    let mut settings = agent_metadata(app, agent_id)
        .await
        .map(|metadata| guard::Settings::from_metadata(&metadata))
        .unwrap_or_default();
    if outside {
        for level in guard::LEVELS {
            settings.send_anyway.insert(level.to_owned(), false);
        }
    }
    let access =
        crate::shared_chat::live_access(&app.store, crate::shared_chat::actor(app), sid, agent_id)
            .await?;
    let verdict = guard::admit(
        &settings,
        access.built_in_level(),
        texts.iter().copied(),
        body["secret_override"].as_str(),
    );
    match verdict {
        guard::Verdict::Send => Ok(()),
        guard::Verdict::Refuse {
            step,
            send_anyway,
            found,
        } => Err(ApiError(
            StatusCode::UNPROCESSABLE_ENTITY,
            guard::refusal(step, send_anyway, &found).0,
        )),
    }
}

/// What the chat user is told for a send refused by the agent's setup or limits.
fn blocked_summary(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "Agent unavailable" | "Agent access unavailable" => "You can't use this agent right now.",
        "Account run limit reached" => {
            "You have the most runs allowed going at once. Wait for one to finish."
        }
        crate::store::AGENT_USERS_FULL => {
            "This agent can't take on new people right now. Try again later."
        }
        crate::store::OWNER_RUNS_FULL => {
            "This agent's owner has as many runs going as their plan allows. Try again in a few minutes."
        }
        "Model unavailable"
        | "Text model required, or selected model is unavailable"
        | "System model assignment is invalid or unauthorized"
        | "Assigned model is no longer entitled or configured"
        | "Assigned provider connection is not authorized"
        | "Incoming-message review requires valid criteria and an authorized System model" => {
            "This agent can't reply right now."
        }
        _ => return None,
    })
}

/// The refusal text: the user's summary, the agent administrator's contact, and for agent
/// operators and installation administrators the original reason.
fn blocked_message(summary: &str, contact: Option<&str>, reason: Option<&str>) -> String {
    let contact = webagent_engine::runtime::failure::contact_administrator(contact);
    match reason {
        Some(reason) => format!("{summary} {contact} Administrator detail: {reason}."),
        None => format!("{summary} {contact}"),
    }
}

/// Rewrite a setup or limit refusal from the chat send button for its reader. Agents and
/// extensions that admit through `prepare_message` keep the original reason.
pub(super) async fn explain_blocked(app: &App, sid: &str, error: ApiError) -> ApiError {
    let summary = match blocked_summary(&error.1) {
        Some(summary) => summary.to_owned(),
        // A primary model removed from the Model Catalog is named to every reader.
        None if error.1.starts_with("Model \"") => format!("{}.", error.1),
        None => return error,
    };
    let Ok(agent) = session_agent_id(app, sid).await else {
        return error;
    };
    let admin = app
        .store
        .agent_authority(crate::shared_chat::actor(app), &agent)
        .await
        .is_ok_and(|rights| {
            rights["can_manage"] == true || rights["installation_administrator"] == true
        });
    let contact = admin_contact(app, &agent).await;
    let reason = admin.then_some(error.1.as_str());
    ApiError(
        error.0,
        blocked_message(&summary, contact.as_deref(), reason),
    )
}

/// The agent administrator's contact email (Identity → Profile), if one is set and readable.
async fn admin_contact(app: &App, agent: &str) -> Option<String> {
    let metadata = agent_metadata(app, agent).await?;
    metadata["admin_contact_email"]
        .as_str()
        .filter(|email| !email.is_empty())
        .map(str::to_owned)
}

/// One-time model note for the first message after the conversation's last run failed, or
/// stopped on an error, with no uncertain write (that has its own recovery hold). The run's
/// own failure never reaches the model, so without it the agent does not know its turn ended.
pub(crate) fn failed_run_note(run: &Value) -> Option<String> {
    let status = run["status"].as_str().unwrap_or_default();
    let error = run["error"].as_str().filter(|error| !error.is_empty());
    if run["uncertain"] == true || !(status == "failed" || (status == "stopped" && error.is_some()))
    {
        return None;
    }
    let reason = error.map_or(
        "no reason recorded",
        webagent_engine::runtime::failure::public_error,
    );
    Some(format!(
        "[Host note: your previous run ended before it finished ({status}: {reason}), and \
         nothing ran after it. Continue the task from where it stopped: check your task list, \
         the last tool results and any broker job or background call it started (their notices \
         arrive on their own), then carry on. Check a write whose result you did not see \
         before repeating it.]"
    ))
}

/// Admit one user message: queued behind live work, or as a new run. `body` may carry the
/// server-set fields of `SERVER_FIELDS`.
pub(crate) async fn send_message(
    app: App,
    id: String,
    body: Value,
) -> std::result::Result<(StatusCode, Json<Value>), ApiError> {
    send_message_from(app, id, body, None).await
}
/// [`send_message`] for a message the app writes itself (an auditor's or Steward's assignment, an
/// auditor's message to a builder, the request for a performance summary): never a stop command, and
/// the secret guard, which is for what people and outside agents send, does not check it. Never pass
/// it text a client sent.
pub(crate) async fn send_app_message(
    app: App,
    id: String,
    body: Value,
) -> std::result::Result<(StatusCode, Json<Value>), ApiError> {
    admit_message(app, id, body, None, true).await
}
/// [`send_message`], or with `outside` the ask of that connection's outside agent: its words are
/// never a stop command, and where a person's message would wait for its turn or be stored
/// without a run, nothing is stored (`busy: true`), nor after the person stopped it (`held`).
pub(super) async fn send_message_from(
    app: App,
    id: String,
    body: Value,
    outside: Option<&Connection>,
) -> std::result::Result<(StatusCode, Json<Value>), ApiError> {
    admit_message(app, id, body, outside, false).await
}

/// The one admission behind [`send_message_from`] and, with `from_app`, [`send_app_message`].
async fn admit_message(
    app: App,
    id: String,
    body: Value,
    outside: Option<&Connection>,
    from_app: bool,
) -> std::result::Result<(StatusCode, Json<Value>), ApiError> {
    let busy = || Ok((StatusCode::ACCEPTED, Json(outside_port::busy())));
    let text = body["text"]
        .as_str()
        .ok_or_else(|| bad("text is required"))?;
    if text.len() > 65536 {
        return Err(bad("text has invalid length"));
    }
    let request_id = required(&body, "client_message_id", 128)?;
    let generated = from_app
        || outside.is_some()
        || SERVER_FIELDS.iter().any(|field| body.get(field).is_some());
    if !generated {
        if let Some(stopped) = typed_stop(&app, &id, &body, text, request_id).await? {
            return Ok((StatusCode::ACCEPTED, Json(stopped)));
        }
    }
    // Shared mode: admissions run alongside each other, never alongside an exclusive holder of
    // the gate (chat deletion, run commands, settings and access writers keep exclusive mode).
    // The stripes of the chat's account and the sender's account then keep the checks that
    // count before they write (run queue, one answer per panel, notes once, member turn
    // limits, recorded below before the stripes are released) one admission at a time per
    // account, in arrival order, as the exclusive gate did (admission-lock design G1-G3).
    let waiting = webagent_chat::admission_metrics::GATE_WAIT.start();
    let _guard = app.gate.shared().await;
    drop(waiting);
    let waiting = webagent_chat::admission_metrics::STRIPE_WAIT.start();
    let _accounts = app
        .gate
        .accounts(app.store.current_user_id(), crate::shared_chat::actor(&app))
        .await;
    drop(waiting);
    // Declared after the holds, so it is dropped (and records) just before they are released.
    let _held = webagent_chat::admission_metrics::GATE_HOLD.start();
    let session = crate::shared_chat::active_session(&app.store, &id).await?;
    let agent_id = session["agent_id"]
        .as_str()
        .unwrap_or("shared_default")
        .to_owned();
    let receipt_key = format!(
        "receipt:message:{id}:{}:{request_id}",
        crate::shared_chat::actor(&app)
    );
    let legacy_receipt = if crate::shared_chat::actor(&app) == app.store.current_user_id() {
        app.store
            .get(&format!("receipt:message:{id}:{request_id}"))
            .await?
    } else {
        None
    };
    if app.store.storage_full().await? {
        return Err(ApiError(
            StatusCode::INSUFFICIENT_STORAGE,
            crate::api::storage_cleanup::STORAGE_FULL.into(),
        ));
    }
    if let Some(receipt) = app.store.get(&receipt_key).await?.or(legacy_receipt) {
        if receipt["digest"] != digest(&body) {
            return Err(conflict("Message identifier reused with different input"));
        }
        let mut result = receipt["result"].clone();
        if let Some(review_id) = result["review_id"].as_str() {
            if let Some(review) = app
                .store
                .get(&format!("manager_review:{review_id}"))
                .await?
            {
                result["admission"] = crate::manager::public(&review);
                result["run_id"] = result["admission"]["run_id"].clone();
            }
        }
        return Ok((StatusCode::ACCEPTED, Json(result)));
    }
    // The outside agent may be at work in another chat, or between two calls: its person's
    // typed stop holds it although nothing runs here.
    if !generated
        && session["outside_agent"].is_object()
        && crate::shared_chat::actor(&app) == app.store.current_user_id()
        && only_stop(&body, text)
    {
        drop((_held, _accounts, _guard));
        let stopped = stop_outside(&app, &id, &session, &receipt_key, &body).await?;
        return Ok((StatusCode::ACCEPTED, Json(stopped)));
    }
    // The secret guard, before anything changes: a refused message must not stop a paused run
    // or release the queue. Uploaded files are read here too, without claiming them.
    if !generated || outside.is_some() || body["component_answer"].is_object() {
        let uploaded = uploads::upload_texts(&app, &id, &agent_id, &body).await?;
        let texts: Vec<&str> = std::iter::once(text)
            .chain(
                body["attachments"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|file| file["text"].as_str()),
            )
            .chain(uploaded.iter().map(String::as_str))
            .collect();
        secret_check(&app, &id, &agent_id, &body, &texts, outside.is_some()).await?;
    }
    // A direct chat has no queue: its messages wait for the outside agent, not for a run.
    let legacy = !webagent_person_requests::messages::direct(&session)
        && !crate::shared_chat::uses_shared_queue(&app, &id).await?;
    if legacy {
        // Conditions that block every run refuse the message now rather than queue it
        // silently behind a hold the user cannot see.
        if app.shutoff().await? {
            return Err(conflict("Global shutoff is active"));
        }
        // The chat's own access (a hidden Designer chat lifts its owner), as the run gets.
        if !crate::shared_chat::live_access(&app.store, app.store.current_user_id(), &id, &agent_id)
            .await?
            .admitted()
        {
            return Err(ApiError(
                StatusCode::FORBIDDEN,
                "Agent access unavailable".into(),
            ));
        }
        if let Some(connection) = outside {
            if let Some(refused) = outside_port::refused(&app, connection, &id).await? {
                return Ok((StatusCode::ACCEPTED, Json(refused)));
            }
            // Messages held back here are the person's; an outside agent never sets them going.
            if crate::followup_queue::holds_messages(&app, &id).await? {
                return busy();
            }
        }
        let model = body.get("model_entry_id");
        limits_beside_wait(&app, &id, &agent_id, model).await?;
        supersede_stopped_runs(&app, &id, request_id, outside.is_some(), model).await?;
    }
    if legacy && crate::followup_queue::should_queue(&app, &id).await? {
        if outside.is_some() {
            return busy();
        }
        let result = crate::followup_queue::submit(&app, &id, &body).await?;
        return Ok((StatusCode::ACCEPTED, Json(result)));
    }
    let mut prepared = match prepare_message(&app, &id, &body, None).await {
        Ok(prepared) => prepared,
        Err(error)
            if legacy
                && matches!(
                    error.1.as_str(),
                    "Resolve the existing run first" | "Resolve the pending message review first"
                ) =>
        {
            if outside.is_some() {
                return busy();
            }
            return Ok((
                StatusCode::ACCEPTED,
                Json(crate::followup_queue::submit(&app, &id, &body).await?),
            ));
        }
        Err(error) => return Err(error),
    };
    match outside {
        Some(_) if prepared.kind == "human_message" => {
            return Ok((StatusCode::ACCEPTED, Json(prepared.result)));
        }
        Some(connection) => outside_port::stamp(&mut prepared, connection),
        None if !prepared.message["answered_through"].is_null() => {}
        None => mark_typed(&mut prepared),
    }
    let mut docs = prepared.docs;
    docs.push((
        receipt_key,
        json!({"digest":digest(&body),"result":prepared.result}),
    ));
    // When the sender owns the chat, its turn record is in this database: it commits with the
    // message, so no crash can leave the message admitted and the turn uncounted (design G5).
    // `record_admitted_turn` below then finds it and only prunes old records.
    if crate::shared_chat::actor(&app) == app.store.current_user_id() {
        if let Some(message_id) = prepared.message["run_id"].as_str() {
            docs.push(super::agent_members::turn_record(&agent_id, message_id));
        }
    }
    let result = match outside {
        Some(connection) => {
            let message = &prepared.message;
            outside_port::admit(&app, connection, docs, &id, prepared.kind, message).await?
        }
        None => app
            .store
            .admit_shared_message(docs, &id, prepared.kind, &prepared.message)
            .await
            .map_err(admission_error)?,
    };
    if outside.is_some() && (result["busy"] == true || result["held"].is_string()) {
        return Ok((StatusCode::ACCEPTED, Json(result)));
    }
    record_admitted_turn(&app, &agent_id, &prepared.message["run_id"]).await;
    crate::wake::notify_account(&app, crate::wake::Kind::Run).await;
    Ok((StatusCode::ACCEPTED, Json(result)))
}
// doc: message-policy#stop
/// True when a typed message is only a stop phrase such as "stop", "pause" or "hold on".
fn stop_phrase(text: &str) -> bool {
    let text = text
        .trim()
        .trim_end_matches(['.', '!'])
        .to_ascii_lowercase();
    let text = text.strip_prefix("please ").unwrap_or(&text);
    matches!(
        text,
        "stop"
            | "stop it"
            | "stop that"
            | "stop now"
            | "stop please"
            | "pause"
            | "hold on"
            | "wait"
            | "wait a moment"
            | "wait a second"
            | "cancel"
    )
}
/// Whether the message is a stop phrase and nothing else.
fn only_stop(body: &Value, text: &str) -> bool {
    let attached = body["attachment_ids"]
        .as_array()
        .is_some_and(|ids| !ids.is_empty());
    !attached && stop_phrase(text)
}
/// A stop typed in the chat of an outside agent: the Stop button's hold, without a message.
async fn stop_outside(
    app: &App,
    sid: &str,
    session: &Value,
    receipt_key: &str,
    body: &Value,
) -> std::result::Result<Value, ApiError> {
    super::session_stop::stop_client(app, sid, session).await?;
    let result = json!({"run_id":null,"stopped":"outside_agent"});
    app.store
        .put(receipt_key, &json!({"digest":digest(body),"result":result}))
        .await?;
    Ok(result)
}
/// A bare stop phrase typed while work is in flight stops that run without recording
/// a message or calling a model. Its message receipt makes retries return the same stop.
async fn typed_stop(
    app: &App,
    sid: &str,
    body: &Value,
    text: &str,
    request_id: &str,
) -> std::result::Result<Option<Value>, ApiError> {
    let receipt_key = format!(
        "receipt:message:{sid}:{}:{request_id}",
        crate::shared_chat::actor(app)
    );
    if !only_stop(body, text) || app.store.get(&receipt_key).await?.is_some() {
        return Ok(None);
    }
    let actor = crate::shared_chat::actor(app);
    let own = actor == app.store.current_user_id();
    let running = app
        .store
        .active_runs_for(sid)
        .await?
        .into_iter()
        .find(|run| {
            run["session_id"] == sid
                // Someone who joined stops only what they asked for; otherwise it is a message.
                && (own || run["requester_user_id"] == actor)
                && super::session_stop::active(run)
        });
    let Some(run_id) = running.as_ref().and_then(|run| run["id"].as_str()) else {
        // `send_message` holds the outside agent of the chat, if it has one.
        return Ok(None);
    };
    // Only the run says who asked for it; the list read above does not.
    if own && app.run_fields(run_id).await?["outside"].is_object() {
        return Ok(None);
    }
    let Json(run) = command(
        State(app.clone()),
        Path((run_id.to_owned(), "cancel".to_owned())),
        Json(json!({"client_request_id":format!("typed-stop-{request_id}")})),
    )
    .await?;
    let result = json!({"run_id":null,"stopped_run":run});
    app.store
        .put(
            &receipt_key,
            &json!({"digest":digest(body),"result":result}),
        )
        .await?;
    Ok(Some(result))
}
/// The message and daily limits, asked before a new message cancels a run that waits for its
/// payer's balance: a message they refuse leaves that run waiting.
async fn limits_beside_wait(
    app: &App,
    sid: &str,
    agent: &str,
    model: Option<&Value>,
) -> std::result::Result<(), ApiError> {
    let active = app.store.active_runs_for(sid).await?;
    if !active.iter().any(|run| {
        run["session_id"] == sid && webagent_engine::balance_wait::waiting_since(run).is_some()
    }) {
        return Ok(());
    }
    let actor = crate::shared_chat::actor(app);
    let access = crate::shared_chat::live_access(&app.store, actor, sid, agent).await?;
    message_limits(app, agent, &access).await?;
    let mut paid = false;
    if access.owner_catalog.charged {
        // A model that cannot be used is refused, with its own text, where the runs are cancelled.
        let plans = webagent_boundary::future(resume_model_plans(app, sid, agent, model));
        let Ok(plans) = plans.await else {
            return Ok(());
        };
        paid = webagent_engine::usage_ledger::paid_step(&plans, &access);
    }
    if !paid {
        within_daily_calls(app, &access).await?;
    }
    Ok(())
}
/// The message limits of the writer's level with this agent.
async fn message_limits(
    app: &App,
    agent: &str,
    access: &webagent_access::authority::LiveAccess,
) -> std::result::Result<(), ApiError> {
    crate::api::agent_members::enforce_turn_limits(
        app,
        crate::shared_chat::actor(app),
        agent,
        &access.agent_owner_id,
        &access.capability_level,
        &access.owner_totals(),
        access.owner_catalog.paying,
    )
    .await
}
/// A new message replaces paused or stopped work in its conversation, and is the user's
/// resume for a held queue once no work remains, so the message (and the queue behind
/// it) is delivered instead of waiting. Uncertain work still needs explicit recovery, and an
/// ask of an outside agent (`outside`) leaves paused work of the person's own as it is.
/// `model` is the message's own model choice, if it has one.
pub(crate) async fn supersede_stopped_runs(
    app: &App,
    sid: &str,
    request_id: &str,
    outside: bool,
    model: Option<&Value>,
) -> std::result::Result<(), ApiError> {
    let active = app.store.active_runs_for(sid).await?;
    let mut superseded = false;
    for view in &active {
        if view["session_id"] != sid
            || !matches!(status(&view), "paused" | "stopped")
            || view["uncertain"] == true
        {
            continue;
        }
        let Some(run_id) = view["id"].as_str() else {
            continue;
        };
        let mut run = app.run(run_id).await?;
        if !matches!(status(&run), "paused" | "stopped") || run["uncertain"] == true {
            continue;
        }
        let own = !webagent_engine::runtime::outside::started(&run);
        if outside && own && status(&run) == "paused" {
            continue;
        }
        // Cancelling is final, so not for a message the owner's catalog switch refuses: the run
        // stays ready to resume.
        if !superseded {
            let agent = run["agent_id"].as_str().unwrap_or("shared_default");
            let plans = resume_model_plans(app, sid, agent, model);
            let plans = webagent_boundary::future(plans).await;
            if let Err(error) = plans {
                if webagent_models::catalog_switch::refusal_text(&error.1).is_some() {
                    return Err(error);
                }
            }
        }
        run["status"] = json!("cancelled");
        run["component_pause"] = Value::Null;
        webagent_engine::balance_wait::clear(&mut run);
        run["superseded_by_message"] = json!(true);
        let result = public_run(&run);
        app.store
            .atomic_docs_event(vec![(key("run", run_id), run)], sid, "run_status", &result)
            .await?;
        superseded = true;
    }
    let queue = app.store.followup_queue(sid).await?;
    // The list read above still holds unless this request cancelled a run from it.
    let busy = if superseded {
        app.store
            .active_runs_for(sid)
            .await?
            .iter()
            .any(|r| r["session_id"] == sid)
    } else {
        active.iter().any(|r| r["session_id"] == sid)
    };
    if queue["held"] == true && !busy {
        let revision = queue["revision"].as_u64().unwrap_or(0);
        let request = format!("supersede:{request_id}");
        let body = json!({"client_request_id":request,"expected_revision":revision});
        app.store
            .followup_choice(sid, None, revision, &request, &body)
            .await
            .map_err(|error| conflict(&error.to_string()))?;
    }
    Ok(())
}
pub(crate) struct PreparedMessage {
    pub docs: Vec<(String, Value)>,
    pub kind: &'static str,
    pub message: Value,
    pub result: Value,
}

/// Auto-plus (docs/auto-plus.md, "Tasks"): a message the person typed in the chat starts a task
/// of its own. Only the message endpoint marks it. Automations, extensions, other agents and
/// direct messages admit through [`prepare_message`] without the mark and carry on the chat's
/// current task, so a firing never starts a fresh move budget.
fn mark_typed(prepared: &mut PreparedMessage) {
    let id = prepared.message["run_id"].clone();
    for (key, record) in &mut prepared.docs {
        if key.starts_with("run:") {
            record["auto_plus"]["typed_request"] = id.clone();
        } else if key.starts_with("manager_review:") {
            record["run"]["auto_plus"]["typed_request"] = id.clone();
        }
    }
}

pub(super) fn admission_error(error: anyhow::Error) -> ApiError {
    if crate::store::limit_refusal(&error) {
        conflict(&error.to_string())
    } else if error.to_string() == "Session already has an active run" {
        conflict("Resolve the existing run first")
    } else if matches!(
        error.to_string().as_str(),
        "Panel already answered" | "Panel changed; reload it before answering"
    ) {
        conflict(&error.to_string())
    } else if error.to_string() == "Panel not found" {
        ApiError(StatusCode::NOT_FOUND, "Panel not found".into())
    } else {
        ApiError::from(error)
    }
}
fn message_run_id(app: &App, sid: &str, body: &Value) -> String {
    let Some(request) = body["client_message_id"].as_str() else {
        return uuid();
    };
    use sha2::Digest;
    let hash=sha2::Sha256::digest(serde_json::to_vec(&json!({"actor":crate::shared_chat::actor(app),"owner":app.store.current_user_id(),"session":sid,"request":request,"body":digest(body)})).expect("JSON values always serialize"));
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash[..16]);
    uuid::Uuid::from_bytes(bytes).to_string()
}
pub(crate) async fn prepare_message(
    app: &App,
    id: &str,
    body: &Value,
    supplied_session: Option<&Value>,
) -> std::result::Result<PreparedMessage, ApiError> {
    prepare_message_inner(app, id, body, supplied_session, false, true, true).await
}
pub(crate) async fn prepare_followup(
    app: &App,
    id: &str,
    body: &Value,
) -> std::result::Result<PreparedMessage, ApiError> {
    prepare_message_inner(app, id, body, None, true, true, true).await
}
/// A background notice admitted like a follow-up. With `answers_request` it carries the person's
/// answer to a request of the agent (`webagent_person_requests`): it belongs to the message that
/// led to the request, so the message limits do not hold it back. Access, plan and daily usage
/// are still checked, and the run goes on with the steps of the run that asked. The server wrote
/// its text, so incoming-message review does not judge it.
pub(crate) async fn prepare_notice(
    app: &App,
    id: &str,
    body: &Value,
    answers_request: bool,
) -> std::result::Result<PreparedMessage, ApiError> {
    prepare_message_inner(app, id, body, None, true, !answers_request, false).await
}
/// The catalogue a chat's own model is chosen from, for this person's member level, and what that
/// level may use. A saved pick the level lost stays stored but does not apply, and its effort comes
/// down to the level's highest. A sub-agent's or auditor's chat keeps the whole catalogue.
async fn chat_models(
    app: &App,
    agent: &str,
    access: &webagent_access::authority::LiveAccess,
    catalog: &model_selection::Catalog,
    persons: bool,
    saved: &mut Option<Value>,
) -> std::result::Result<(model_selection::Catalog, webagent_models::levels::Allowed), ApiError> {
    if !persons {
        return Ok((catalog.clone(), Default::default()));
    }
    let allowed = crate::chat_config::level_models(&app.store, agent, access).await?;
    if let Some(saved) = saved.as_mut() {
        super::chat_controls::within_level(saved, &allowed);
    }
    Ok((
        crate::chat_config::narrowed(catalog, agent, &allowed),
        allowed,
    ))
}
/// Why a message cannot start on its model: the owner's catalog switch and a removed primary
/// model are named; other pin failures keep the generic text.
async fn pin_refusal(app: &App, error: &anyhow::Error) -> ApiError {
    if let Some(sentence) = refused_text(&app.store.access_repository(), error).await {
        return conflict(sentence);
    }
    let message = error.to_string();
    conflict(if message.starts_with("Model \"") {
        &message
    } else {
        "Assigned model is no longer entitled or configured"
    })
}

/// The model the acting person chose in this chat; `None` when they chose nothing.
async fn own_model_choice(app: &App, id: &str) -> anyhow::Result<Option<Value>> {
    let record = app
        .store
        .get(&format!("session_chat_controls:{id}"))
        .await?;
    Ok(record.and_then(|record| {
        chat_people::choices_of(
            &record,
            app.store.current_user_id(),
            crate::shared_chat::actor(app),
        )
    }))
}
/// What a resume of a chat would run on now, before its models are pinned.
struct Picked {
    access: webagent_access::authority::LiveAccess,
    catalog: model_selection::Catalog,
    saved_model: Option<Value>,
    mode: Value,
    plan: model_selection::SelectionPlan,
}
/// Why no model of the chat's current pick may answer now, as the payer's catalog switch says;
/// `None` when one may. The same pick as [`resume_model_plans`], whose refusal is only a
/// sentence.
pub(crate) async fn resume_blocked(
    app: &App,
    id: &str,
    agent_id: &str,
) -> anyhow::Result<Option<webagent_models::catalog_switch::CatalogBlocked>> {
    let mut plan = picked(app, id, agent_id, None)
        .await
        .map_err(|error| anyhow::anyhow!("{}", error.1))?
        .plan;
    let engine = app.engine();
    let pinned = engine.pin_model_plan_in(&mut plan, Some(id));
    match webagent_boundary::future(pinned).await {
        Ok(()) => Ok(None),
        Err(error) => match webagent_models::catalog_switch::CatalogBlocked::in_error(&error) {
            Some(blocked) => Ok(Some(blocked.clone())),
            None => Err(error),
        },
    }
}
/// The model plans a manual resume runs on: the session's current pick — the composer's saved
/// entry (`session_chat_controls`), else the chat's execution mode — resolved, entitled and
/// pinned exactly as a new message's admission pins it, so a model or effort change made
/// while the run was stopped applies when the user resumes. Nothing is written to the chat
/// or the model's context: the run just re-runs its message on the current models. `chosen` is
/// asked about instead of the saved entry, for a message that names its own.
pub(crate) async fn resume_model_plans(
    app: &App,
    id: &str,
    agent_id: &str,
    chosen: Option<&Value>,
) -> std::result::Result<Value, ApiError> {
    let Picked {
        access,
        catalog,
        saved_model,
        mode,
        mut plan,
    } = picked(app, id, agent_id, chosen).await?;
    // By this chat's own access, which the background passes are not scoped to: a hidden Designer
    // chat admits its person where the agent itself does not.
    let engine = app.engine();
    let pinned = engine.pin_model_plan_in(&mut plan, Some(id));
    if let Err(error) = webagent_boundary::future(pinned).await {
        return Err(pin_refusal(app, &error).await);
    }
    // Compaction is pinned beside the chat's plan; without a usable one the run pauses only when a
    // fold needs the Compaction model.
    // Run status is pinned the same way; without a usable one the closing status falls back.
    let run_status_plan = super::chat_controls::role_plan(
        app,
        &catalog,
        agent_id,
        model_selection::ModelRole::RunStatus,
    )
    .await
    .map(|mut plan| {
        plan.candidates.retain(|candidate| {
            candidate.platform.is_some()
                || access.model_allowed(&candidate.upstream_model, &candidate.connection_owner_id)
        });
        plan
    })
    .filter(|plan| !plan.candidates.is_empty());
    let compaction_plan = super::chat_controls::role_plan(
        app,
        &catalog,
        agent_id,
        model_selection::ModelRole::Compaction,
    )
    .await
    .map(|mut plan| {
        plan.candidates.retain(|candidate| {
            candidate.platform.is_some()
                || access.model_allowed(&candidate.upstream_model, &candidate.connection_owner_id)
        });
        plan
    })
    .filter(|plan| !plan.candidates.is_empty());
    let selection = provider::ProviderSelection {
        provider: plan.candidates[0].transport.provider_id(),
        model: plan.candidates[0].upstream_model.clone(),
    };
    Ok(json!({
        "selection_plan":plan,
        "compaction_selection_plan":compaction_plan,
        "run_status_selection_plan":run_status_plan,
        "provider_selection":selection.value(),
        // Role changes on the Models page after this revision apply at the next model call.
        "model_catalog_revision":catalog.revision,
        "chat_model_mode":mode,
        "chat_model_revision":saved_model
            .as_ref()
            .and_then(|v| v["revision"].as_u64())
            .unwrap_or(0),
        // The conversation's effort belongs to its saved entry, not a per-message override.
        "chat_effort":saved_model
            .as_ref()
            .map(|v| v["effort"].clone())
            .unwrap_or(Value::Null),
    }))
}
/// The chat's current pick, checked but not pinned (see [`resume_model_plans`]).
async fn picked(
    app: &App,
    id: &str,
    agent_id: &str,
    chosen: Option<&Value>,
) -> std::result::Result<Picked, ApiError> {
    let access =
        crate::shared_chat::live_access(&app.store, crate::shared_chat::actor(app), id, agent_id)
            .await
            .map_err(|_| ApiError(StatusCode::FORBIDDEN, "Agent unavailable".into()))?;
    if !access.admitted() {
        return Err(ApiError(StatusCode::FORBIDDEN, "Agent unavailable".into()));
    }
    // The agent owner's models, whoever chats (`agent_rosters`).
    let catalog = app.store.agent_model_catalog(agent_id).await?;
    let mut saved_model = own_model_choice(app, id).await?;
    let session = app
        .store
        .get(&key("session", id))
        .await?
        .unwrap_or_default();
    let held = crate::chat_config::chat(&app.store, agent_id)
        .await?
        .held(&Viewer::of(&access));
    if super::chat_sessions::persons_chat(&session) && !held.allows(Action::Model) {
        if let Some(saved) = saved_model.as_mut() {
            saved["entry_id"] = Value::Null;
            saved["effort"] = Value::Null;
        }
    }
    let persons = super::chat_sessions::persons_chat(&session);
    let (chat_catalog, _) =
        chat_models(app, agent_id, &access, &catalog, persons, &mut saved_model).await?;
    let selected = chosen
        .or_else(|| saved_model.as_ref().and_then(|saved| saved.get("entry_id")))
        .filter(|entry| !entry.is_null());
    // Without a composer pick, the chat's execution mode chooses the text model.
    let mode = match app.engine().session_mode(id).await {
        Ok(mode) => mode["execution_mode"].clone(),
        Err(_) => Value::Null,
    };
    let plan = match selected {
        Some(Value::String(entry)) => chat_catalog.resolve_custom(agent_id, entry),
        Some(_) => return Err(bad("Invalid custom model entry")),
        None => chat_catalog.resolve_mode(agent_id, mode.as_str()),
    }
    .map_err(|_| conflict("Text model required, or selected model is unavailable"))?;
    // Preserve the public forbidden response for live BYO entitlement denial.
    for candidate in &plan.candidates {
        if candidate.platform.is_none()
            && !access.model_allowed(&candidate.upstream_model, &candidate.connection_owner_id)
        {
            return Err(ApiError(StatusCode::FORBIDDEN, "Model unavailable".into()));
        }
    }
    Ok(Picked {
        access,
        catalog,
        saved_model,
        mode,
        plan,
    })
}
/// C5: refuses a message over the daily usage limits of the account level and of the agent, from
/// the usage ledger (the same check runs before each model turn).
async fn within_daily_calls(
    app: &App,
    access: &webagent_access::authority::LiveAccess,
) -> std::result::Result<(), ApiError> {
    match webagent_engine::usage_ledger::refusal(&app.store.app_pool, access).await? {
        Some(reason) => Err(ApiError(StatusCode::TOO_MANY_REQUESTS, reason)),
        None => Ok(()),
    }
}
fn prepare_message_inner<'a>(
    app: &'a App,
    id: &'a str,
    body: &'a Value,
    supplied_session: Option<&'a Value>,
    followup: bool,
    limited: bool,
    reviewable: bool,
) -> impl std::future::Future<Output = std::result::Result<PreparedMessage, ApiError>> + Send + 'a {
    webagent_boundary::future(prepare_message_inner_body(
        app,
        id,
        body,
        supplied_session,
        followup,
        limited,
        reviewable,
    ))
}
async fn prepare_message_inner_body(
    app: &App,
    id: &str,
    body: &Value,
    supplied_session: Option<&Value>,
    followup: bool,
    limited: bool,
    reviewable: bool,
) -> std::result::Result<PreparedMessage, ApiError> {
    let text = body["text"]
        .as_str()
        .ok_or_else(|| bad("text is required"))?;
    if app.shutoff().await? {
        return Err(conflict("Global shutoff is active"));
    }
    let session = match supplied_session {
        Some(value) => value.clone(),
        None => app
            .store
            .get(&key("session", id))
            .await?
            .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Session not found".into()))?,
    };
    if supplied_session.is_none() && session["status"] != "active" {
        return Err(ApiError(StatusCode::NOT_FOUND, "Session not found".into()));
    }
    let agent_id = session["agent_id"]
        .as_str()
        .unwrap_or("shared_default")
        .to_owned();
    crate::api::designer::admit(&agent_id, &session)?;
    let access =
        crate::shared_chat::live_access(&app.store, crate::shared_chat::actor(app), id, &agent_id)
            .await
            .map_err(|_| ApiError(StatusCode::FORBIDDEN, "Agent unavailable".into()))?;
    if !access.admitted() {
        return Err(ApiError(StatusCode::FORBIDDEN, "Agent unavailable".into()));
    }
    let writer = crate::shared_chat::actor(app);
    // Someone taken out between the request's own check and the gate writes nothing any more.
    if supplied_session.is_none()
        && writer != app.store.current_user_id()
        && session["operator_joined"][writer] != true
        && !app
            .store
            .shared_standing(id, writer)
            .await?
            .is_some_and(|(_, _, joined)| joined)
    {
        return Err(ApiError(StatusCode::FORBIDDEN, "Agent unavailable".into()));
    }
    let held = crate::chat_config::chat(&app.store, &agent_id)
        .await?
        .held(&Viewer::of(&access));
    let listed = |field: &str| {
        body.get(field)
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty())
    };
    if (listed("attachments") || listed("attachment_ids")) && !held.allows(Action::Attach) {
        return Err(crate::chat_config::refused(Action::Attach));
    }
    if body.get("model_entry_id").is_some_and(|id| !id.is_null()) && !held.allows(Action::Model) {
        return Err(crate::chat_config::refused(Action::Model));
    }
    let persons = super::chat_sessions::persons_chat(&session);
    if limited {
        message_limits(app, &agent_id, &access).await?;
    }
    // What the person types in a direct chat is for the outside agent: stored, no run, no model.
    let direct = !followup
        && supplied_session.is_none()
        && webagent_person_requests::messages::direct(&session);
    if direct && body["compaction_only"] == true {
        return Err(bad("This chat has nothing to compact"));
    }
    // Where the agent's payer is charged for catalog models, the model decides: checked again below.
    if direct || !access.owner_catalog.charged {
        within_daily_calls(app, &access).await?;
    }
    if direct {
        let run_id = message_run_id(app, id, body);
        let mut prepared = attachments::prepare(body.get("attachments"), id, &run_id)
            .map_err(|_| bad("Invalid attachments"))?;
        uploads::prepare_uploads(
            app,
            id,
            &agent_id,
            &run_id,
            body.get("attachment_ids"),
            &mut prepared,
        )
        .await?;
        let files: Vec<&str> = prepared.texts().collect();
        secret_check(
            app,
            id,
            &agent_id,
            body,
            &files,
            body["answered_through"].is_string(),
        )
        .await?;
        if text.trim().is_empty() && prepared.metadata.is_empty() {
            return Err(bad("Message text or attachments required"));
        }
        let mut message = json!({"role":"user","content":text,"run_id":run_id,"author_id":crate::shared_chat::actor(app)});
        let mut docs = prepared.records;
        docs.push((
            format!("message_attachments:{run_id}"),
            json!(prepared.metadata),
        ));
        let mut result = json!({"run_id":null,"attachments":prepared.metadata});
        // Only its own person's words reach the outside agent, not those of someone who joined.
        if crate::shared_chat::actor(app) == app.store.current_user_id() {
            message["to_outside_agent"] = json!(true);
            result["delivered_to"] = json!("outside_agent");
        }
        if let Some(panel) = body["component_id"].as_str() {
            let revision = body["component_revision"]
                .as_u64()
                .ok_or_else(|| bad("component_revision required"))?;
            let mut answered = app
                .store
                .base_component_answered(id, panel, revision, &body["component_answer"], &run_id)
                .await
                .map_err(|error| conflict(&error.to_string()))?;
            super::panel_answer::allow_answer(app, &answered.1).await?;
            super::panel_answer::mark_through(body, &mut message, &mut answered.1);
            docs.push(answered);
        }
        return Ok(PreparedMessage {
            docs,
            kind: "human_message",
            message,
            result,
        });
    }
    // Whoever asks for a run: in a direct chat (docs/outside-agents.md) no model ever works.
    if webagent_person_requests::messages::direct(&session) {
        return Err(conflict(
            "An outside agent uses the tools itself in this chat; the app's agent does not run here",
        ));
    }
    // Counted from the run index (only parked runs' views are decrypted): the account's live runs (old stopped, paused or
    // recovery runs do not count) and pending reviews.
    let (active, active_in_session) = app.store.admission_counts(&id).await?;
    let reviews = app.store.count("manager_pending:").await?;
    let session_busy = active_in_session
        || app
            .store
            .get(&format!("manager_pending:{id}"))
            .await?
            .is_some()
        || session["message_queue"]
            .as_array()
            .is_some_and(|queue| !queue.is_empty());
    // Follow-ups queue behind this conversation; independent admissions retain the existing ceilings.
    if !followup && !session_busy {
        if active + reviews >= app.runtime.read().await.scheduler.max_unresolved_runs {
            return Err(conflict("Run queue is full"));
        }
    }
    let staff_exempt = crate::manager::staff_exempt(app, &agent_id, &access).await;
    // A compaction-only run carries no request for the agent; `/compact` had its focus reviewed.
    let mut manager = if !reviewable || staff_exempt || body["compaction_only"] == true {
        None
    } else {
        crate::manager::prepare(&app, &agent_id)
            .await
            .map_err(|error| crate::manager::not_ready(&error))?
    };
    let review_was_off =
        reviewable && !staff_exempt && body["compaction_only"] != true && manager.is_none();
    let workflow_policy = current_workflow_policy(&app).await?;
    let input: Vec<Value> = if crate::shared_chat::actor(app) != app.store.current_user_id()
        && supplied_session.is_none()
    {
        app.store
            .shared_model_context(id, crate::shared_chat::actor(app))
            .await?
    } else {
        Vec::new()
    };
    let run_id = message_run_id(app, id, body);
    // Attachment text is saved with this message, but remains untrusted user data
    // when the loop later hydrates context for the model.
    let mut prepared = attachments::prepare(body.get("attachments"), &id, &run_id)
        .map_err(|_| bad("Invalid or unsupported attachments"))?;
    uploads::prepare_uploads(
        &app,
        &id,
        &agent_id,
        &run_id,
        body.get("attachment_ids"),
        &mut prepared,
    )
    .await?;
    let files: Vec<&str> = prepared.texts().collect();
    secret_check(
        app,
        id,
        &agent_id,
        body,
        &files,
        body["answered_through"].is_string(),
    )
    .await?;
    if text.trim().is_empty() && prepared.metadata.is_empty() {
        return Err(bad("Message text or attachments required"));
    }
    if let Some(manager) = &mut manager {
        let most = webagent_manager::limits::of(manager).message_chars;
        if text.chars().count() > most as usize {
            return Err(bad(&format!(
                "Your message is too long: send at most {most} characters"
            )));
        }
        crate::manager::admit_attachments(manager, &mut prepared).map_err(|text| bad(&text))?;
    }
    let mut message = json!({"role":"user","content":text,"run_id":run_id,"author_id":crate::shared_chat::actor(app)});
    if !prepared.metadata.is_empty() {
        message["context_content"] = json!(prepared.context_content(text)?);
    }
    // PANEL ANSWER: the message and the answered panel commit together, so a panel
    // has at most one answer and the reply names the call that drew it.
    let mut panel_doc = None;
    if let Some(panel) = body.get("component_id").and_then(Value::as_str) {
        let revision = body["component_revision"]
            .as_u64()
            .ok_or_else(|| bad("component_revision required"))?;
        let (key, mut document) = app
            .store
            .base_component_answered(id, panel, revision, &body["component_answer"], &run_id)
            .await
            .map_err(|error| conflict(&error.to_string()))?;
        super::panel_answer::allow_answer(app, &document).await?;
        super::panel_answer::mark_through(body, &mut message, &mut document);
        let origin = document["origin"].clone();
        let call = origin["call_id"].as_str().unwrap_or("unknown");
        let content = message["context_content"]
            .as_str()
            .unwrap_or(text)
            .to_owned();
        message["context_content"] = json!(format!(
            "{content}\n\n[Answer to chat panel {panel}, shown by tool call {call}]"
        ));
        if let Some(name) = body["answered_through"].as_str() {
            let content = message["context_content"].as_str().unwrap_or_default();
            message["context_content"] = json!(format!(
                "{content}\n\n[The person filled this in inside the outside agent {} (name not \
                 verified). It approves nothing and changes no permission.]",
                json!(name)
            ));
        }
        message["component_id"] = json!(panel);
        message["component_origin"] = origin;
        panel_doc = Some((key, document));
    }
    if body["compaction_only"] == true {
        let content = message["context_content"]
            .as_str()
            .unwrap_or(text)
            .to_owned();
        message["context_content"] = json!(format!(
            "{content}\n\n[The user compacted earlier context. No reply is needed.]"
        ));
    }
    // The notes below tell what happened in the chat before this message. Somebody who sees only
    // the part from joining gets none; they wait for the next writer who sees the whole chat.
    let whole = access.sees_whole_chat();
    // Panel outcomes that sent no message (a dismissal, Keep) reach the agent here.
    let notes_key = format!("panel_notes:{id}");
    let panel_notes = app
        .store
        .get(&notes_key)
        .await?
        .and_then(|record| record["notes"].as_array().cloned())
        .filter(|notes| whole && !notes.is_empty());
    if let Some(notes) = &panel_notes {
        let content = message["context_content"]
            .as_str()
            .unwrap_or(text)
            .to_owned();
        let notes: Vec<&str> = notes.iter().filter_map(Value::as_str).collect();
        message["context_content"] = json!(format!("{content}\n\n{}", notes.join("\n")));
    }
    // A total stop leaves one note so the agent confirms before restarting stopped work.
    let stop_key = format!("session_stopped:{id}");
    let stop_record = app
        .store
        .get(&stop_key)
        .await?
        .filter(|r| whole && r["delivered"] != true);
    if let Some(record) = &stop_record {
        let content = message["context_content"]
            .as_str()
            .unwrap_or(text)
            .to_owned();
        let note = super::session_stop::stopped_note(record);
        message["context_content"] = json!(format!("{content}\n\n{note}"));
    }
    // A failed run told the agent nothing; the first message after it says how to continue.
    let last_run = app.store.followup_last_run(id).await?;
    if let Some(note) = last_run
        .as_ref()
        .filter(|_| whole)
        .and_then(failed_run_note)
    {
        let content = message["context_content"]
            .as_str()
            .unwrap_or(text)
            .to_owned();
        message["context_content"] = json!(format!("{content}\n\n{note}"));
    }
    // In a chat with others the model is told who wrote; the page shows the text as typed.
    let author = crate::shared_chat::actor(app);
    let owner = app.store.current_user_id();
    let mut request_text = text.to_owned();
    if reviewable
        && body["compaction_only"] != true
        && (author != owner || chat_people::others_involved(&session))
    {
        let recorded = chat_people::speaker(&session, author);
        let role = match recorded {
            _ if author == owner => chat_people::OWNER,
            Some((_, role)) => role,
            None if session["operator_joined"][author] == true => chat_people::STAFF,
            None => chat_people::PARTICIPANT,
        };
        let name = match recorded {
            _ if manager.is_some() => speakers::VISITOR.to_owned(),
            Some((name, _)) if name != author => name.to_owned(),
            _ => crate::store::shared_chat::shown_name(&app.store, author).await?,
        };
        let content = message["context_content"].as_str().unwrap_or(text);
        let guest = chat_people::is_guest(&session, author);
        message["context_content"] = json!(speakers::label(content, &name, role, guest));
        request_text = speakers::label(text, &name, role, guest);
    }
    let stop_delivery = stop_record.map(|mut record| {
        record["delivered"] = json!(true);
        (stop_key, record)
    });
    let agent_store = app.store.for_agent(&agent_id).await?;
    // The agent owner's models, whoever chats (`agent_rosters`).
    let catalog = app.store.agent_model_catalog(&agent_id).await?;
    // The requested entry is a call-scoped override; it never appoints Standard.
    if body.get("model_role").is_some() && body["model_role"] != "standard" {
        return Err(bad("Chat supports only the Standard role"));
    }
    let mut saved_model = own_model_choice(app, id).await?;
    // A pick saved before the Model control was taken away stays stored but does not apply.
    let model_fixed = persons && !held.allows(Action::Model);
    if let Some(saved) = saved_model.as_mut().filter(|_| model_fixed) {
        saved["entry_id"] = Value::Null;
        saved["effort"] = Value::Null;
    }
    let (chat_catalog, _) =
        chat_models(app, &agent_id, &access, &catalog, persons, &mut saved_model).await?;
    let selected = body.get("model_entry_id").or_else(|| {
        saved_model
            .as_ref()
            .and_then(|saved| saved.get("entry_id"))
            .filter(|entry| !entry.is_null())
    });
    // Without a composer pick, the chat's execution mode chooses the text model. A session
    // created by this same admission (a direct message, a delegation) has no readable mode
    // yet: it starts on the Text model and the first model call moves it to its mode's model.
    let mut mode_reset = None;
    let owner = app.store.current_user_id();
    let person = crate::shared_chat::actor(app);
    let mode = match app.engine().session_mode(&id).await {
        // Someone without the Mode control works in the agent's default mode, so a mode they left
        // in the chat goes back to it with their message.
        // A hidden Designer session's mode is its task, set by the server and not left there by the person.
        Ok(mode) if persons && session["designer_hidden"] != true && !held.allows(Action::Mode) => {
            let default = super::chat_sessions::default_mode(app, &agent_id).await?["id"].clone();
            // While others are in the chat a stored Auto works as Ask (`chosen_mode`).
            let stored = if mode["chosen_mode"].is_string() {
                &mode["chosen_mode"]
            } else {
                &mode["execution_mode"]
            };
            let works_in = if *stored == default {
                mode["execution_mode"].clone()
            } else if mode["shared"] == true && default == "auto" {
                json!("ask")
            } else {
                default.clone()
            };
            let unsaved = person != owner && mode["revision"] == 0;
            if *stored != default || unsaved {
                mode_reset = Some((default, mode["revision"].as_u64().unwrap_or(0) + 1));
            }
            works_in
        }
        // Another person's first message keeps the mode they start in as their own, so a later
        // change of the agent's default does not move them.
        Ok(mode) if persons && person != owner && mode["revision"] == 0 => {
            let stored = if mode["chosen_mode"].is_string() {
                &mode["chosen_mode"]
            } else {
                &mode["execution_mode"]
            };
            mode_reset = Some((stored.clone(), 1));
            mode["execution_mode"].clone()
        }
        Ok(mode) => mode["execution_mode"].clone(),
        Err(_) => Value::Null,
    };
    let mode_reset = match mode_reset {
        Some((chosen, revision)) => {
            let mode_key = key("session_mode", id);
            let record = app.store.get(&mode_key).await?;
            let choice = json!({"execution_mode":chosen,"revision":revision});
            let record = chat_people::choices_put(
                record.as_ref(),
                crate::default_session_mode(),
                owner,
                person,
                choice,
            );
            Some((mode_key, record))
        }
        None => None,
    };
    let mut plan = Some(
        match selected {
            Some(Value::String(entry)) => chat_catalog.resolve_custom(&agent_id, entry),
            Some(_) => return Err(bad("Invalid custom model entry")),
            None => chat_catalog.resolve_mode(&agent_id, mode.as_str()),
        }
        .map_err(|_| conflict("Text model required, or selected model is unavailable"))?,
    );
    // Preserve the public forbidden response for live BYO entitlement denial.
    for candidate in plan.iter().flat_map(|p| &p.candidates) {
        if candidate.platform.is_none()
            && !access.model_allowed(&candidate.upstream_model, &candidate.connection_owner_id)
        {
            return Err(ApiError(StatusCode::FORBIDDEN, "Model unavailable".into()));
        }
    }
    if let Some(plan) = plan.as_mut() {
        if let Err(error) = app.pin_model_plan(plan).await {
            return Err(pin_refusal(app, &error).await);
        }
    }
    let paid = |c| webagent_engine::usage_ledger::paid(c, &access);
    if access.owner_catalog.charged && !plan.iter().flat_map(|p| p.candidates.first()).any(paid) {
        within_daily_calls(app, &access).await?;
    }
    // Compaction is pinned beside the chat's plan, keeping only the models this caller may use. Without
    // a usable one the run still starts; it pauses only when a fold needs the Compaction model.
    // Run status is pinned the same way; without a usable one the closing status falls back.
    let run_status_plan = super::chat_controls::role_plan(
        app,
        &catalog,
        &agent_id,
        model_selection::ModelRole::RunStatus,
    )
    .await
    .map(|mut plan| {
        plan.candidates.retain(|candidate| {
            candidate.platform.is_some()
                || access.model_allowed(&candidate.upstream_model, &candidate.connection_owner_id)
        });
        plan
    })
    .filter(|plan| !plan.candidates.is_empty());
    let compaction_plan = super::chat_controls::role_plan(
        app,
        &catalog,
        &agent_id,
        model_selection::ModelRole::Compaction,
    )
    .await
    .map(|mut plan| {
        plan.candidates.retain(|candidate| {
            candidate.platform.is_some()
                || access.model_allowed(&candidate.upstream_model, &candidate.connection_owner_id)
        });
        plan
    })
    .filter(|plan| !plan.candidates.is_empty());
    let selection = match &plan {
        Some(plan) => provider::ProviderSelection {
            provider: plan.candidates[0].transport.provider_id(),
            model: plan.candidates[0].upstream_model.clone(),
        },
        None => {
            let mut agent_app = app.clone();
            agent_app.store = agent_store.clone();
            agent_app.selection().await?
        }
    };
    // Without a plan the legacy selection has no connection owner: the catalog rule applies.
    let selection_owner = plan
        .as_ref()
        .map_or("", |p| p.candidates[0].connection_owner_id.as_str());
    if plan
        .as_ref()
        .is_none_or(|p| p.candidates[0].platform.is_none())
        && !access.model_allowed(&selection.model, selection_owner)
    {
        return Err(ApiError(StatusCode::FORBIDDEN, "Model unavailable".into()));
    }
    let credential_ref = plan
        .as_ref()
        .map(|p| p.candidates[0].credential_ref.as_str())
        .unwrap_or("provider_tokens");
    if plan
        .as_ref()
        .is_none_or(|p| p.candidates[0].platform.is_none())
        && app
            .store
            .model_credential(&catalog.owner_id, credential_ref)
            .await?
            .is_none()
    {
        return Err(conflict("Assigned provider connection is not authorized"));
    }
    let instructions = assembled_agent_instructions(&agent_store, &agent_id).await?;
    let mut run = json!({"agent_id":agent_id,"selection_plan":plan,"failover_state":model_selection::FailoverState::default(),"instructions":instructions,"provider_selection":selection.value(),"id":run_id,"session_id":id,"status":"queued","phase":"model","context_hydration_pending":true,"input":input,"calls":[],"call_index":0,"loaded_abilities":[],"ability_catalog_version":app.abilities.version(),
        "turns":0,"attempt":0,"pending":null,"generation":"","uncertain":false,"error":null,"created_at":now(),"updated_at":now()});
    run["requester_user_id"] = json!(crate::shared_chat::actor(app));
    if manager.is_some() {
        // Their name is unreviewed text: the agent reads "the person" (`local_time::remember`).
        run["requester_name"] = json!("");
    } else if review_was_off {
        run[webagent_store_host::review_late::MARK] = json!(true);
    }
    // A hidden Chat designer run: the page shows only the Designer's proposal, so no status, note or suggestions
    // call follows its reply (docs/designer-agent.md "Cost").
    if session["designer_hidden"] == true {
        run["designer_hidden"] = json!(true);
    }
    if model_fixed {
        run["chat_model_fixed"] = json!(true);
    }
    if !message["answered_through"].is_null() {
        run["answered_through"] = message["answered_through"].clone();
    }
    // The sender's browser zone for this run only (the engine checks it and treats a bad one as
    // unknown); never written to an account.
    if let Some(zone) = body["time_zone"].as_str().filter(|zone| zone.len() <= 64) {
        run["message_time_zone"] = json!(zone);
    }
    // The run status call summarises against this request, not the hydrated input's last item.
    run["request_text"] = json!(request_text);
    // Auto-plus (docs/auto-plus.md): an auditor chat never counts, since a move up mid-audit
    // would change the model the broker recorded for it. Only the chat's message endpoint marks
    // a message as typed ([`mark_typed`]).
    if session["audit_id"].is_string() || session["audit_builder_session_id"].is_string() {
        run["auto_plus"] = json!({"audit": true});
    }
    if body["compaction_only"] == true {
        run["compaction_only"] = json!(true);
    }
    // The role cursors survive recovery without changing one another on failover.
    run["compaction_selection_plan"] = json!(compaction_plan);
    run["compaction_failover_state"] = json!(model_selection::FailoverState::default());
    run["run_status_selection_plan"] = json!(run_status_plan);
    run["run_status_failover_state"] = json!(model_selection::FailoverState::default());
    // Role changes on the Models page after this revision apply at the next model call.
    run["model_catalog_revision"] = json!(catalog.revision);
    run["chat_model_mode"] = mode;
    run["attachments"] = json!(prepared.metadata.clone());
    run["chat_model_revision"] = json!(saved_model
        .as_ref()
        .and_then(|v| v["revision"].as_u64())
        .unwrap_or(0));
    // The conversation's effort belongs to its saved entry, not a per-message override.
    run["chat_effort"] = if body.get("model_entry_id").is_none() {
        saved_model
            .as_ref()
            .map(|v| v["effort"].clone())
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    // Freeze memory at admission; later edits cannot rewrite queued context.
    run["memory_context"] = if crate::shared_chat::actor(app) == app.store.current_user_id() {
        json!(memory::snapshot(
            app.store.list(&format!("memory:{id}:")).await?
        )?)
    } else {
        Value::Null
    };
    workflow::record(
        &mut run,
        &workflow_policy,
        &workflow::Input::Admission {
            request_digest: digest(&body),
        },
        workflow::Decision::Pass,
    )?;
    workflow::record(
        &mut run,
        &workflow_policy,
        &workflow::Input::AttachmentPreparation {
            attachment_count: prepared.metadata.len(),
        },
        workflow::Decision::Pass,
    )?;
    if let Some(manager) = manager {
        // What this message uses up, given back if it is refused (`store-host/src/review_outcome.rs`).
        let mut restores = json!({"notes":panel_notes,"stop":stop_delivery.is_some()});
        if let Some((key, answered)) = &panel_doc {
            let before = app
                .store
                .base_component(id, answered["id"].as_str().unwrap_or(""))
                .await?
                .ok_or_else(|| conflict("Panel not found"))?;
            restores["panel"] = json!({"key":key,"lifecycle":before["artifact"]["lifecycle"]});
            restores["form"] = json!(webagent_person_requests::requests::answered_form(answered));
        }
        // The reviewer sees what the visitor attached, not the lines the app adds for the agent.
        let attached = (!prepared.metadata.is_empty())
            .then(|| prepared.context_content(""))
            .transpose()?;
        let record = json!({"restores":restores,"attachment_context":attached,"id":run_id,"session_id":id,"agent_id":agent_id,
            "status":"pending_review","generation":"","deadline":0,"verdict":null,"error":null,
            "settings":manager["settings"],"settings_revision":manager["settings_revision"],"selection_plan":manager["selection_plan"],
            "failover_state":manager["failover_state"],"decision_plan":manager["decision_plan"],
            "pictures":manager["pictures"],"unseen_attachments":manager["unseen_attachments"],"message":message,"run":run,
            "created_at":now(),"updated_at":now()});
        let result = json!({"run_id":null,"review_id":run_id,"admission":crate::manager::public(&record),"attachments":prepared.metadata});
        let mut docs = prepared.records;
        docs.push((
            format!("message_attachments:{run_id}"),
            json!(prepared.metadata),
        ));
        docs.push((format!("manager_review:{run_id}"), record));
        docs.push((format!("manager_pending:{id}"), json!({"id":run_id})));
        docs.extend(mode_reset);
        docs.extend(stop_delivery);
        docs.extend(panel_doc);
        if panel_notes.is_some() {
            docs.push((notes_key, json!({"notes":[]})));
        }
        return Ok(PreparedMessage {
            docs,
            kind: "manager_submission",
            message,
            result,
        });
    }
    let result = json!({"run_id":run_id,"attachments":prepared.metadata});
    let mut docs = prepared.records;
    docs.push((
        format!("message_attachments:{run_id}"),
        json!(prepared.metadata),
    ));
    docs.push((key("run", &run_id), run));
    docs.extend(mode_reset);
    docs.extend(stop_delivery);
    docs.extend(panel_doc);
    if panel_notes.is_some() {
        docs.push((notes_key, json!({"notes":[]})));
    }
    Ok(PreparedMessage {
        docs,
        kind: "message",
        message,
        result,
    })
}

/// Logs an admitted user message for per-level limits. The message is already
/// durable, so a logging failure is reported rather than failing the send.
pub(crate) async fn record_admitted_turn(app: &App, agent: &str, message_id: &Value) {
    let Some(message_id) = message_id.as_str() else {
        return;
    };
    if let Err(error) = super::agent_members::record_turn(app, agent, message_id).await {
        tracing::warn!("Message limit log unavailable: {error:#}");
    }
}

#[cfg(test)]
mod failed_run_note_tests {
    use super::failed_run_note;
    use serde_json::json;

    /// After a failed run (session f77e6ec7, 12-02) the next message tells the agent how to
    /// go on; completed, cancelled, running and uncertain runs add nothing.
    #[test]
    fn only_a_failed_or_error_stopped_run_leaves_a_note() {
        let failed = json!({"status":"failed",
            "error":"Provider completed without a final reply; verify the selected model"});
        let note = failed_run_note(&failed).unwrap();
        assert!(note.contains("(failed: This agent needs its administrator's attention)"));
        assert!(note.contains("Continue the task from where it stopped"));
        assert!(!note.contains("verify the selected model"));
        let stopped = json!({"status":"stopped","error":"The model is unreachable"});
        assert!(failed_run_note(&stopped)
            .unwrap()
            .contains("(stopped: The model is unreachable)"));
        for quiet in [
            json!({"status":"completed"}),
            json!({"status":"cancelled","error":"Cancelled by user"}),
            json!({"status":"running"}),
            json!({"status":"stopped"}),
            json!({"status":"failed","uncertain":true,"error":"Tool outcome unknown"}),
        ] {
            assert_eq!(failed_run_note(&quiet), None, "{quiet}");
        }
    }
}

#[cfg(test)]
mod mark_typed_tests {
    use super::{mark_typed, PreparedMessage};
    use serde_json::json;

    /// The run, or the run a manager review holds, gets the mark; other records do not, and an
    /// auditor chat's mark stays.
    #[test]
    fn the_run_and_a_held_run_are_marked() {
        let mut prepared = PreparedMessage {
            docs: vec![
                (
                    "run:r1".into(),
                    json!({"id":"r1","auto_plus":{"audit":true}}),
                ),
                ("manager_review:r1".into(), json!({"run":{"id":"r1"}})),
                ("manager_pending:s1".into(), json!({"id":"r1"})),
            ],
            kind: "message",
            message: json!({"run_id":"r1"}),
            result: json!({}),
        };
        mark_typed(&mut prepared);
        assert_eq!(
            prepared.docs[0].1["auto_plus"],
            json!({"audit":true,"typed_request":"r1"})
        );
        assert_eq!(
            prepared.docs[1].1["run"]["auto_plus"]["typed_request"],
            "r1"
        );
        assert_eq!(prepared.docs[2].1, json!({"id":"r1"}));
    }
}

#[cfg(test)]
mod blocked_tests {
    use super::{blocked_message, blocked_summary};

    /// Chat users get the next step and the contact; operators also get the reason.
    #[test]
    fn setup_refusals_split_user_and_operator_text() {
        let reason = "Assigned provider connection is not authorized";
        let summary = blocked_summary(reason).unwrap();
        assert_eq!(
            blocked_message(summary, Some("ops@example.com"), None),
            "This agent can't reply right now. Contact the administrator at ops@example.com."
        );
        assert_eq!(
            blocked_message(summary, None, Some(reason)),
            "This agent can't reply right now. Contact the administrator. Administrator \
             detail: Assigned provider connection is not authorized."
        );
        assert!(blocked_summary("Resolve the existing run first").is_none());
    }
}

#[cfg(test)]
mod admission_error_tests {
    use super::admission_error;
    use axum::http::StatusCode;
    use sqlx::Connection;

    /// Long chat fault (12-02): the admission write's database errors are only logged with
    /// their database kind; the send route answers them as before. A pool timeout stays a
    /// 503 asking for a retry.
    #[test]
    fn a_pool_timeout_is_still_answered_503_retry() {
        let error = anyhow::Error::from(sqlx::Error::PoolTimedOut);
        crate::store::participation::note_admission_database_error(&error);
        let answer = admission_error(error);
        assert_eq!(answer.0, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(answer.1, "The server is busy; retry in a few seconds");
    }

    /// A database that stays locked (a real SQLite BUSY) stays a 500.
    #[tokio::test]
    async fn a_locked_database_is_still_answered_500() {
        let root = tempfile::tempdir().unwrap();
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(root.path().join("locked.db"))
            .create_if_missing(true)
            .busy_timeout(std::time::Duration::ZERO);
        let mut holder = sqlx::SqliteConnection::connect_with(&options)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE t(x)")
            .execute(&mut holder)
            .await
            .unwrap();
        let mut sender = sqlx::SqliteConnection::connect_with(&options)
            .await
            .unwrap();
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut holder)
            .await
            .unwrap();
        let busy = sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut sender)
            .await
            .unwrap_err();
        assert!(busy.to_string().contains("database is locked"), "{busy}");
        let error = anyhow::Error::from(busy);
        crate::store::participation::note_admission_database_error(&error);
        let answer = admission_error(error);
        assert_eq!(answer.0, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(answer.1, "Operation failed; check development logs");
    }
}
