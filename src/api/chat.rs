//! HTTP handlers for chat operations.
use super::{
    access, append_tool, bad, conflict, digest, json, key, loop_runtime, marker, memory,
    model_selection, now, parallel_batch, public_run, required, scanned_user_ids, session_agent_id,
    status, terminal, tools, user_app, workflow, Api, ApiError, App, Duration, Event, HashMap,
    HeaderMap, Infallible, Json, KeepAlive, Path, Query, Result, Sse, State, StatusCode,
    SystemTime, Uuid, Value, UNIX_EPOCH,
};
use crate::store::participation::ParticipationStoreExt;
use crate::store::session::ChatSessionStoreExt;
use crate::store::session::FollowupQueueStoreExt;
use crate::store::session::MainNotesStoreExt;
use crate::store::StoreRootExt;
use webagent_access::chat_people::HistoryFrom;
use webagent_accounts_host::AccountsStore;
pub(crate) async fn workflow_policy_get(State(app): State<App>) -> Api {
    let policy = current_workflow_policy(&app).await?;
    Ok(Json(json!({"policy":policy,"revision":policy.revision()?})))
}
pub(crate) async fn workflow_policy_set(State(app): State<App>, Json(body): Json<Value>) -> Api {
    let _guard = app.gate.lock().await;
    let policy = workflow::Policy::resolve(Some(&body))
        .map_err(|_| bad("Invalid workflow policy, unsupported module, or ceiling exceeded"))?;
    let mut snapshot = app.runtime.write().await;
    let mut next = loop_runtime::Config::read(&app.runtime_path)?;
    next.apply_policy(&policy);
    crate::loop_runtime::save(&app, &next).await?;
    *snapshot = next;
    Ok(Json(json!({"policy":policy,"revision":policy.revision()?})))
}
pub(crate) async fn current_workflow_policy(app: &App) -> Result<workflow::Policy> {
    loop_runtime::Config::read(&app.runtime_path)?.policy()
}

pub(super) use super::message_admission::admission_error;
pub(crate) use super::message_admission::{
    prepare_followup, prepare_message, prepare_notice, record_admitted_turn, send, send_message,
    send_route, PreparedMessage,
};
// Memory writes require a completed run in this same session. The API owns
// the decision; neither model text nor a Python tool can save memory directly.
pub(crate) async fn memory_list(State(app): State<App>, Path(sid): Path<String>) -> Api {
    let notes = app.store.list(&format!("memory:{sid}:")).await?;
    Ok(Json(json!({"memories":notes})))
}
pub(crate) async fn memory_save(
    State(app): State<App>,
    Path(sid): Path<String>,
    Json(body): Json<Value>,
) -> std::result::Result<(StatusCode, Json<Value>), ApiError> {
    let source = required(&body, "source_run_id", 64)?;
    let id = required(&body, "client_memory_id", 64)?;
    let text = required(&body, "text", 1024)?;
    // A saved memory reaches every later run. Before the gate, which the review takes itself; a
    // repeated save of the same memory is not reviewed again.
    if app
        .store
        .get(&format!("memory:{sid}:{id}"))
        .await?
        .is_none()
    {
        crate::manager::admit_text(&app, &sid, text).await?;
    }
    let _guard = app.gate.lock().await;
    let created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| bad("System clock unavailable"))?
        .as_millis() as u64;
    let record = memory::record(&sid, source, id, text, created_at)
        .map_err(|_| bad("Invalid memory input"))?;
    let run = app
        .run(source)
        .await
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Source run not found".into()))?;
    if run["session_id"] != sid {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "Source run not found".into(),
        ));
    }
    if status(&run) != "completed" {
        return Err(conflict("Source run must be completed"));
    }
    let key = format!("memory:{sid}:{id}");
    if let Some(existing) = app.store.get(&key).await? {
        if existing["text"] != text || existing["source_run_id"] != source {
            return Err(conflict("Memory identifier reused with different input"));
        }
        return Ok((StatusCode::OK, Json(existing)));
    }
    if app.store.list(&format!("memory:{sid}:")).await?.len() >= memory::MAX_COUNT {
        return Err(conflict("Session memory limit reached"));
    }
    app.store.put(&key, &record).await?;
    Ok((StatusCode::CREATED, Json(record)))
}
pub(crate) async fn memory_delete(
    State(app): State<App>,
    Path((sid, id)): Path<(String, String)>,
) -> Api {
    if Uuid::parse_str(&id).is_err() {
        return Err(ApiError(StatusCode::NOT_FOUND, "Memory not found".into()));
    }
    let key = format!("memory:{sid}:{id}");
    let record = app
        .store
        .get(&key)
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Memory not found".into()))?;
    if record["session_id"] != sid {
        return Err(ApiError(StatusCode::NOT_FOUND, "Memory not found".into()));
    }
    app.store.delete(&key).await?;
    Ok(Json(json!({"deleted":true})))
}
/// The app's chat-file digest, memoised for two seconds so many open streams on the same tick
/// hash the files once. Reading them is a stat each (see `web_config::load_live`), not a query.
fn look_digest() -> Option<String> {
    static MEMO: std::sync::Mutex<Option<(std::time::Instant, String)>> =
        std::sync::Mutex::new(None);
    if let Ok(memo) = MEMO.lock() {
        if let Some((at, digest)) = memo.as_ref() {
            if at.elapsed() < Duration::from_secs(2) {
                return Some(digest.clone());
            }
        }
    }
    let digest = webagent_chat::controls::look_digest().ok()?;
    if let Ok(mut memo) = MEMO.lock() {
        *memo = Some((std::time::Instant::now(), digest.clone()));
    }
    Some(digest)
}

/// A committed web overlay revision this agent's look stands at, as the writer left it in
/// `/runtime/control/look/<agent>`; `None` when nothing has been saved since the last release.
fn look_revision(agent: &str) -> Option<i64> {
    let path = webagent_configuration::paths::runtime()
        .join(webagent_chat::agent_config::look_file(agent));
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// How often an open event stream re-runs its full session, access and login check and
/// refreshes the session summary when nothing new arrives. New events always get a fresh
/// check before they are sent.
const STREAM_RECHECK_SECONDS: u64 = 3;
/// After this long without new events or summary changes the stream probes more slowly.
const STREAM_QUIET_SECONDS: u64 = 30;
const STREAM_BUSY_PROBE: Duration = Duration::from_millis(200);
const STREAM_QUIET_PROBE: Duration = Duration::from_secs(1);
pub(crate) async fn events(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    axum::Extension(auth_doc): axum::Extension<Value>,
    Query(params): Query<HashMap<String, String>>,
) -> std::result::Result<
    Sse<impl futures_util::Stream<Item = std::result::Result<Event, Infallible>>>,
    ApiError,
> {
    let opening = app
        .store
        .get(&key("session", &id))
        .await?
        .filter(|s| s["status"] == "active")
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Session not found".into()))?;
    let slot = crate::request_limits::stream_slot(auth_doc["_user_id"].as_str().unwrap_or(""))
        .ok_or_else(|| {
            ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "Too many open live views; close some tabs".into(),
            )
        })?;
    let execution_epoch = opening["execution_epoch"].as_u64().unwrap_or(0);
    let after = params
        .get("after")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0)
        .max(0)
        .max(
            headers
                .get("last-event-id")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0),
        );
    let auth_key = auth_doc["_auth_key"].as_str().unwrap_or("").to_owned();
    let expires = auth_doc["expires"].as_u64().unwrap_or(0);
    // No reader identity: fail closed (an empty id is refused by the access checks below).
    let user_id = auth_doc["_user_id"].as_str().unwrap_or("").to_owned();
    let generation = auth_doc["generation"].clone();
    let agent_id = session_agent_id(&app, &id).await?;
    let access_revision = crate::shared_chat::live_access(&app.store, &user_id, &id, &agent_id)
        .await
        .map_err(|_| ApiError(StatusCode::FORBIDDEN, "Agent unavailable".into()))?
        .revision;
    let resolved = crate::shared_chat::resolve(&app, &id, &user_id)
        .await
        .map_err(|_| ApiError(StatusCode::FORBIDDEN, "Session unavailable".into()))?;
    // The part of the chat this reader sees; the stream ends when it changes.
    let history = app
        .chat_access
        .as_ref()
        .map_or(resolved.history, |access| access.history);
    // What this chat painted when the stream opened, and how often a repaint may be paced. The
    // database is read once here, not on every tick.
    let look = crate::chat_config::look(&app.store, &agent_id).await.ok();
    let look_version_at_open = look
        .as_ref()
        .and_then(|look| look["version"].as_str())
        .unwrap_or_default()
        .to_owned();
    let look_revision_at_open = look
        .as_ref()
        .and_then(|look| look["revision"].as_i64())
        .unwrap_or(0);
    let look_enabled = look
        .as_ref()
        .and_then(|look| look["live_update"]["enabled"].as_bool())
        .unwrap_or(true);
    let stream = futures_util::stream::unfold(
        (
            app,
            id,
            after,
            Vec::<Value>::new(),
            now(),
            auth_key,
            expires,
            0u64,
            user_id,
            generation,
            agent_id,
            access_revision,
            None::<String>,
            0u64,
            now(),
            look_version_at_open,
            look_revision_at_open,
            look_enabled,
        ),
        move |(
            app,
            id,
            mut cursor,
            mut queue,
            start,
            auth_key,
            expires,
            mut checked,
            user_id,
            generation,
            agent_id,
            access_revision,
            mut metadata_revision,
            mut metadata_checked,
            mut active_at,
            mut last_look,
            look_revision_at_open,
            look_enabled,
        )| async move {
            loop {
                if now() - start > 3600 || app.stop.is_cancelled() || now() >= expires {
                    return None;
                }
                // The full check (session, access, login, account) runs every
                // STREAM_RECHECK_SECONDS and always before newly fetched events are sent;
                // the 200 ms probe between checks reads only the event log.
                if now() >= checked.saturating_add(STREAM_RECHECK_SECONDS) {
                    if !app
                        .store
                        .get(&key("session", &id))
                        .await
                        .is_ok_and(|session| {
                            session.is_some_and(|s| {
                                s["status"] == "active"
                                    && s["execution_epoch"].as_u64().unwrap_or(0) == execution_epoch
                            })
                        })
                    {
                        return None;
                    }
                    if !crate::shared_chat::resolve(&app, &id, &user_id)
                        .await
                        .is_ok_and(|access| access.history == history)
                    {
                        return None;
                    }
                    let doc = if auth_key.starts_with(webagent_outside_agents_host::PAGE_KEY) {
                        webagent_outside_agents_host::page_record(&app.store, &auth_key).await
                    } else if auth_key.starts_with("auth:") {
                        // The sign-in this stream was opened under, read again from Accounts.
                        app.store
                            .accounts_repository()
                            .sign_in_record(&auth_key)
                            .await
                            .ok()
                            .flatten()
                    } else {
                        // A website widget's credential.
                        app.store.get(&auth_key).await.ok().flatten()
                    };
                    let account = app.store.account_by_id(&user_id).await.ok().flatten();
                    let access =
                        crate::shared_chat::live_access(&app.store, &user_id, &id, &agent_id)
                            .await
                            .ok();
                    let valid = doc.as_ref().is_some_and(|doc| {
                        doc["generation"] == generation
                            && doc["expires"].as_u64().unwrap_or(0) > now()
                    }) && (if let Some(doc) =
                        doc.as_ref().filter(|d| d.get("agent_id").is_some())
                    {
                        super::embed::credential_valid(&app, doc).await
                    } else {
                        true
                    }) && account.as_ref().is_some_and(|account| {
                        account["generation"] == generation
                            && account["is_approved"] == true
                            && access::Principal::from_account(account)
                                .is_ok_and(|principal| principal.active())
                    }) && access.as_ref().is_some_and(|access| {
                        access.admitted() && access.revision == access_revision
                    });
                    if !valid {
                        return None;
                    }
                    checked = now();
                }
                if !queue.is_empty() {
                    let item = queue.remove(0);
                    cursor = item["seq"].as_i64().unwrap_or(cursor);
                    let event = Event::default()
                        .id(cursor.to_string())
                        .data(item.to_string());
                    return Some((
                        Ok(event),
                        (
                            app,
                            id,
                            cursor,
                            queue,
                            start,
                            auth_key,
                            expires,
                            checked,
                            user_id,
                            generation,
                            agent_id,
                            access_revision,
                            metadata_revision,
                            metadata_checked,
                            active_at,
                            last_look,
                            look_revision_at_open,
                            look_enabled,
                        ),
                    ));
                }
                queue = stream_batch(&app, &id, cursor, &user_id, &agent_id).await?;
                if !queue.is_empty() {
                    // Re-run the full check before sending, then refresh the summary soon after.
                    checked = 0;
                    metadata_checked = 0;
                    active_at = now();
                    continue;
                }
                if now() >= metadata_checked.saturating_add(STREAM_RECHECK_SECONDS) {
                    metadata_checked = now();
                    let summary = crate::shared_chat::session_row(&app, &id).await.ok()?;
                    let session = app.store.get(&key("session", &id)).await.ok()??;
                    let participation = webagent_chat::shared::participation_state(&session);
                    // Only a chat somebody joined has a People panel, and only its number goes out.
                    let people = if session["people"].is_null() {
                        Value::Null
                    } else {
                        let last = match history {
                            HistoryFrom::Nothing => 0,
                            _ => crate::store::people_messages::last_seq(&app.store, &id)
                                .await
                                .ok()?,
                        };
                        json!({"revision":session["people"]["revision"],"last_seq":last})
                    };
                    let help = webagent_chat::help::shown(
                        &session,
                        crate::shared_chat::actor(&app) == app.store.current_user_id(),
                    );
                    // Messages taken back since: a page showing them marks them.
                    let withdrawn = session[webagent_chat::session::WITHDRAWN].clone();
                    let queue_state = super::chat_sessions::reader_queue(&app, &id).await.ok()?;
                    // Private notes revisions refresh the dedicated element without adding transcript messages.
                    let notes_revision = if opening_main_owner(&app, &id, &user_id).await {
                        app.store
                            .for_agent(&agent_id)
                            .await
                            .ok()?
                            .main_chat_state()
                            .await
                            .ok()?["revision"]
                            .clone()
                    } else {
                        Value::Null
                    };
                    let component_revision = app.store.base_component_revision(&id).await.ok()?;
                    let app_view = tools::core_app_control::projection(&app, &id).await.ok()?;
                    let app_view_revision = app_view["revision"].as_u64().unwrap_or(0);
                    // Only administrators see activity groups, so only their streams are
                    // pushed activity changes; members get no extra events during a run.
                    let administrator = app
                        .store
                        .account_by_id(&user_id)
                        .await
                        .ok()
                        .flatten()
                        .is_some_and(|account| {
                            access::Principal::from_account(&account)
                                .is_ok_and(|principal| principal.administrator())
                        });
                    let activity_seq = if administrator {
                        json!(app.store.activity_seq(&id).await.ok()?)
                    } else {
                        Value::Null
                    };
                    // A look change gets its own frame. The writer leaves the committed web
                    // revision in the shared folder; the app digest is a stat-cached file read,
                    // so this costs no query while nothing changes.
                    if look_enabled {
                        if let Some(digest) = look_digest() {
                            let revision =
                                look_revision(&agent_id).unwrap_or(look_revision_at_open);
                            let version =
                                webagent_chat::agent_config::look_version(&digest, revision);
                            if version != last_look {
                                let scope = if revision != look_revision_at_open {
                                    "agent"
                                } else {
                                    "app"
                                };
                                last_look = version.clone();
                                let event = Event::default().event("config_updated").data(
                                    json!({"look_version": version, "scope": scope}).to_string(),
                                );
                                return Some((
                                    Ok(event),
                                    (
                                        app,
                                        id,
                                        cursor,
                                        queue,
                                        start,
                                        auth_key,
                                        expires,
                                        checked,
                                        user_id,
                                        generation,
                                        agent_id,
                                        access_revision,
                                        metadata_revision,
                                        metadata_checked,
                                        active_at,
                                        last_look,
                                        look_revision_at_open,
                                        look_enabled,
                                    ),
                                ));
                            }
                        }
                    }
                    // Flag fields are part of the digest so a settled run or a dismissal is
                    // pushed to the open session's dropdown row.
                    let revision = digest(&json!([
                        component_revision,
                        app_view_revision,
                        summary["metadata_revision"],
                        summary["flag"],
                        summary["flag_run_id"],
                        summary["flag_dismissed"],
                        summary["notification"],
                        participation["revision"],
                        participation["generation"],
                        people,
                        help,
                        withdrawn,
                        queue_state["queue_state"]["revision"],
                        notes_revision,
                        activity_seq
                    ]));
                    if metadata_revision.as_ref() != Some(&revision) {
                        if now() > checked {
                            // A changed summary is sent only after a full check this second.
                            checked = 0;
                            metadata_checked = 0;
                            continue;
                        }
                        metadata_revision = Some(revision);
                        active_at = now();
                        // Metadata events deliberately carry no SSE ID: event-log
                        // sequence numbers are not public chat sequence numbers.
                        let event = Event::default().event("session_updated")
                            .data(json!({"component_revision":component_revision,"app_view_revision":app_view_revision,"session":summary,"participation":participation,"people":people,"help":help,"withdrawn":withdrawn,"queue":queue_state["queue"],"queue_state":queue_state["queue_state"],"main_notes_revision":notes_revision,"activity_seq":activity_seq,"can_manage_queue":crate::shared_chat::actor(&app)==app.store.current_user_id()}).to_string());
                        return Some((
                            Ok(event),
                            (
                                app,
                                id,
                                cursor,
                                queue,
                                start,
                                auth_key,
                                expires,
                                checked,
                                user_id,
                                generation,
                                agent_id,
                                access_revision,
                                metadata_revision,
                                metadata_checked,
                                active_at,
                                last_look,
                                look_revision_at_open,
                                look_enabled,
                            ),
                        ));
                    }
                }
                if queue.is_empty() {
                    // Probe quickly while the conversation is busy, slowly once it is quiet.
                    let quiet = now().saturating_sub(active_at) >= STREAM_QUIET_SECONDS;
                    tokio::time::sleep(if quiet {
                        STREAM_QUIET_PROBE
                    } else {
                        STREAM_BUSY_PROBE
                    })
                    .await;
                }
            }
        },
    );
    // The slot lives as long as the stream, so a closed tab frees it.
    let stream = futures_util::StreamExt::map(stream, move |event| {
        let _slot = &slot;
        event
    });
    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}
pub(crate) async fn control(State(app): State<App>, Json(body): Json<Value>) -> Api {
    let req = required(&body, "client_request_id", 128)?;
    let shutoff = body["shutoff"]
        .as_bool()
        .ok_or_else(|| bad("shutoff must be boolean"))?;
    let _guard = app.gate.lock().await;
    let receipt_key = format!("receipt:control:{req}");
    if let Some(r) = app.store.get(&receipt_key).await? {
        if r["digest"] != digest(&body) {
            return Err(conflict("Identifier reused"));
        }
        return Ok(Json(r["result"].clone()));
    }
    // Fail closed: enabling marker precedes commit, disabling follows commit.
    if shutoff {
        marker(&app, true)?;
    }
    let result = json!({"shutoff":shutoff});
    app.store
        .atomic_docs_event(
            vec![
                ("control".into(), result.clone()),
                (receipt_key, json!({"digest":digest(&body),"result":result})),
            ],
            "",
            "control_changed",
            &result,
        )
        .await?;
    if !shutoff {
        marker(&app, false)?;
    } else {
        for token in app.active.lock().await.values() {
            token.cancel();
        }
        for user in scanned_user_ids(&app, None).await? {
            let Some(user_app) = user_app(&app, &user).await else {
                continue;
            };
            // No window: old stopped or paused runs cannot hide a live one from the shutoff.
            for view in user_app
                .store
                .runs_with_status(&["queued", "running", "waiting_external"])
                .await?
            {
                if matches!(status(&view), "queued" | "running" | "waiting_external") {
                    let Some(id) = view["id"].as_str() else {
                        continue;
                    };
                    let mut run = user_app.run(id).await?;
                    run["status"] = json!("stopped");
                    run["error"] = json!("Stopped by global shutoff");
                    let single = run["pending"]["state"] == "executing"
                        && !tools::is_read(run["pending"]["name"].as_str().unwrap_or(""))
                        && run["pending"]["external_job"]["kind"] != "v3_build";
                    if single || parallel_batch::executing_write(&run) {
                        // Only high-risk parallel writes stay uncertain; see mark_uncertain_writes.
                        let review = parallel_batch::mark_uncertain_writes(&mut run);
                        run["uncertain"] = json!(single || review);
                    }
                    user_app.save_override(&mut run).await?;
                }
            }
        }
    }
    Ok(Json(result))
}
pub(crate) async fn command(
    State(app): State<App>,
    Path((id, action)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Api {
    // The agent reads a typed result of an interrupted call, so it is reviewed like a message.
    if action == "recovery" && body["decision"] == "accept" {
        let output = required(&body, "output", 1_048_576)?;
        let run = app
            .run_fields(&id)
            .await
            .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Run not found".into()))?;
        let sid = run["session_id"].as_str().unwrap_or("");
        let said = format!("My answer to what an interrupted action of the agent did: {output}");
        crate::manager::admit_text(&app, sid, &said).await?;
    }
    let (row, whose) = run_command(&app, &id, &action, &body, false).await?;
    // The owner stopped another person's run while an action of it was under way: that person may
    // be gone, so nobody could review it and it would hold the chat. The run ends; the action's
    // unknown outcome stays recorded on it.
    if action == "cancel" && whose == Whose::Theirs && row["status"] == "recovery" {
        let end = json!({"client_request_id":"stopped-by-owner","decision":"abandon"});
        let (row, _) = run_command(&app, &id, "recovery", &end, true).await?;
        return Ok(Json(row));
    }
    Ok(Json(row))
}
/// Stops `run_id` with the chat owner's right, whoever asked for it, so that nothing of it is
/// left waiting for someone. `app` acts on the chat owner's store.
pub(crate) async fn stop_run_as_owner(
    app: &App,
    run_id: &str,
) -> std::result::Result<Value, ApiError> {
    let mut owner = app.clone();
    owner.chat_actor = None;
    owner.chat_access = None;
    let Json(run) = command(
        State(owner),
        Path((run_id.to_owned(), "cancel".to_owned())),
        Json(json!({"client_request_id":"stopped-by-owner"})),
    )
    .await?;
    Ok(run)
}
/// Whether the run a command acts on was asked for by the person acting.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Whose {
    Own,
    Theirs,
}
/// [`command`] without its follow-up: the run as this reader sees it, and whose it is.
/// `for_requester` lets the owner end another person's run in that person's place.
async fn run_command(
    app: &App,
    id: &str,
    action: &str,
    body: &Value,
    for_requester: bool,
) -> std::result::Result<(Value, Whose), ApiError> {
    let req = required(body, "client_request_id", 128)?;
    let _guard = app.gate.lock().await;
    // LONG-RUN S1/S2: only looked at (who may act), so the shared copy, or the run without its
    // history; the run this command changes is read in full below.
    let stored = app
        .run_fields(id)
        .await
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Run not found".into()))?;
    let actor = crate::shared_chat::actor(app);
    let owner = app.store.current_user_id();
    let whose = if stored["requester_user_id"].as_str().unwrap_or(owner) == actor {
        Whose::Own
    } else {
        Whose::Theirs
    };
    if action == "cancel" && whose == Whose::Theirs && actor != owner {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Only the chat owner or the person who asked can stop this".into(),
        ));
    }
    let requester = stored
        .pointer("/pending/authorization/owner_user_id")
        .and_then(Value::as_str)
        .or_else(|| stored["requester_user_id"].as_str())
        .unwrap_or(owner);
    if matches!(action, "resume" | "recovery") && requester != actor && !for_requester {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Only the requesting user can reconcile or resume their run".into(),
        ));
    }
    let receipt_key = format!("receipt:run:{id}:{action}:{actor}:{req}");
    if let Some(r) = app.store.get(&receipt_key).await? {
        if r["digest"] != digest(body) {
            return Err(conflict("Identifier reused"));
        }
        let mut views = vec![r["result"].clone()];
        crate::shared_projection::runs(app, &mut views).await?;
        return Ok((views.remove(0), whose));
    }
    let mut run = app
        .run(id)
        .await
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Run not found".into()))?;
    if let Some(expected) = body.get("expected_run_revision") {
        if expected.as_u64().is_none() || expected != &run["run_revision"] {
            return Err(conflict("Run changed; no control applied"));
        }
    }
    let generation_live = app.store.participation_allows_run(&run).await?;
    if !generation_live
        && (action == "resume" || (action == "recovery" && body["decision"] == "retry"))
    {
        return Err(conflict(
            "Participation changed; send fresh instructions rather than restarting withdrawn work",
        ));
    }
    match action {
        // doc: message-policy#stop
        "cancel" => {
            // Storage fences finished runs; report the race instead of a storage failure.
            if terminal(status(&run)) {
                return Err(conflict("Run already finished"));
            }
            webagent_engine::balance_wait::clear(&mut run);
            run["component_pause"] = Value::Null;
            if let Some(token) = app.active.lock().await.get(id) {
                token.cancel();
            }
            if !terminal(status(&run)) {
                if run["pending"]["external_job"]["kind"] == "v3_build" {
                    run["status"] = json!("cancelled");
                } else if (run["pending"]["state"] == "executing"
                    && !tools::is_read(run["pending"]["name"].as_str().unwrap_or("")))
                    || (parallel_batch::executing_write(&run)
                        && parallel_batch::mark_uncertain_writes(&mut run))
                {
                    parallel_batch::mark_uncertain_writes(&mut run);
                    run["status"] = json!("recovery");
                    run["uncertain"] = json!(true);
                } else {
                    run["status"] = json!("cancelled");
                }
                run["error"] = json!("Cancelled by user");
                // Stop only this conversation; background work runs until a session stop.
                run["stopped_by"] = json!("user");
            }
        }
        "resume" => {
            if webagent_engine::runtime::outside::call(&run) {
                return Err(conflict("Ask the outside agent to send this call again."));
            }
            if app.shutoff().await? {
                return Err(conflict("Clear global shutoff first"));
            }
            if run["uncertain"] == true {
                return Err(conflict("Review the uncertain tool outcome first"));
            }
            if !matches!(status(&run), "stopped" | "paused" | "failed") {
                return Err(conflict("Run cannot be resumed"));
            }
            let run_sid = run["session_id"].as_str().unwrap_or_default();
            if app.store.active_runs_for(run_sid).await?.iter().any(|r| {
                r["id"] != id && r["session_id"] == run["session_id"] && !terminal(status(r))
            }) {
                return Err(conflict("Another run owns this conversation"));
            }
            // A person's Resume ends a usage-limit wait without a "continued by itself"
            // notification; the automatic resume at the day's turn (`limit-resume-…`) keeps it.
            // So does the pass that continues runs waiting for their payer's balance
            // (`balance-resume-…`), which names the wait it is for: one that is over, answered
            // by a person or replaced by a newer one, is never continued.
            if let Some(wait) = webagent_engine::balance_wait::requested(req) {
                let open = webagent_engine::balance_wait::waiting(&run).map(|mark| mark.wait);
                if wait.is_none() || open != wait {
                    return Err(conflict("The run no longer waits for this"));
                }
                webagent_engine::balance_wait::resumed(&mut run);
            } else if !req.starts_with("limit-resume-") {
                webagent_engine::balance_wait::clear(&mut run);
            }
            if run["provider_recovery"]["version"] == 1
                && run["provider_recovery"]["safe_to_resume"] == true
            {
                let mut state: model_selection::FailoverState =
                    serde_json::from_value(run["failover_state"].clone())
                        .map_err(|_| conflict("Provider recovery state is invalid"))?;
                if state.response_started || state.uncertain_tool_effect {
                    return Err(conflict("Provider response cannot be safely replayed"));
                }
                // Keep the pinned candidate and failover history. Only a human
                // resume grants another bounded attempt on this connection.
                state.retries = 0;
                run["failover_state"] = serde_json::to_value(state).map_err(anyhow::Error::from)?;
                run["provider_recovery"] = Value::Null;
                // The per-call attempt limit counts the spent retries too; resume starts it again.
                run["attempt"] = json!(0);
            }
            // A human resume runs the same message on the session's current model pick, pinned
            // again exactly as a new message's admission would pin it: a model or effort change
            // made while the run was stopped applies, and nothing about the resume enters the
            // chat or the model's context. The endpoint's own checks (ownership, uncertainty,
            // state, the session's other runs) have already passed at this point.
            let plans = super::message_admission::resume_model_plans(
                app,
                run["session_id"].as_str().unwrap_or_default(),
                run["agent_id"].as_str().unwrap_or("shared_default"),
                None,
            )
            .await;
            let plans = match plans {
                // The tools of an answer already received run whatever the owner's catalog
                // switch says: the run keeps its plans, and its next model call is refused.
                Err(error)
                    if run["phase"] == "tools"
                        && webagent_models::catalog_switch::refusal_text(&error.1).is_some() =>
                {
                    None
                }
                plans => Some(plans?),
            };
            if let Some(plans) = plans {
                for field in [
                    "selection_plan",
                    "compaction_selection_plan",
                    "provider_selection",
                    "model_catalog_revision",
                    "chat_model_mode",
                    "chat_model_revision",
                    "chat_effort",
                ] {
                    run[field] = plans[field].clone();
                }
                // The fresh plans also reset every retry budget this run had spent.
                let fresh = serde_json::to_value(model_selection::FailoverState::default())
                    .map_err(anyhow::Error::from)?;
                run["failover_state"] = fresh.clone();
                run["compaction_failover_state"] = fresh;
            }
            run["offline_resumes"] = json!(0);
            run["auto_resumes"] = json!(0);
            // The resumed run starts on the session's current pick; the backup alias the last
            // attempt ended on does not override it.
            run["backup_stick_checked"] = json!(true);
            run["provider_retry_at"] = Value::Null;
            run["component_pause"] = Value::Null;
            let external = run["pending"]["external_job"]["kind"] == "v3_build";
            run["status"] = json!(if external {
                "waiting_external"
            } else {
                "queued"
            });
            run["error"] = Value::Null;
            run["attempt"] = json!(0);
            run["turns"] = json!(0);
            // Continuing starts a new time budget as well as new steps (run limits).
            if let Some(map) = run.as_object_mut() {
                map.remove("clock_started");
            }
            if run["pending"]["state"] == "executing" && !external {
                run["pending"]["state"] = json!("requested");
            }
            if let Some(items) = run["batch"].as_array_mut() {
                for item in items {
                    if item["state"] == "executing"
                        && tools::is_read(item["pending"]["name"].as_str().unwrap_or(""))
                    {
                        item["state"] = json!("requested");
                    }
                }
            }
        }
        "recovery" => {
            if run["uncertain"] != true {
                return Err(conflict("Run does not require recovery review"));
            }
            // A stop or restart can leave parallel calls recorded as executing. Sort them
            // now: reads run again, low-risk writes settle as outcome unknown, and only
            // high-risk writes stay for review.
            let mut settled_all = false;
            if run["batch"].is_array() && !app.active.lock().await.contains_key(id) {
                if let Some(items) = run["batch"].as_array_mut() {
                    for item in items {
                        if item["state"] == "executing"
                            && tools::is_read(item["pending"]["name"].as_str().unwrap_or(""))
                        {
                            item["state"] = json!("requested");
                        }
                    }
                }
                settled_all = !parallel_batch::mark_uncertain_writes(&mut run)
                    && body["decision"] != "abandon";
            }
            if settled_all {
                if app.shutoff().await? {
                    return Err(conflict("Clear global shutoff first"));
                }
                run["uncertain"] = json!(false);
                run["status"] = json!("queued");
                run["pending"] = Value::Null;
                run["error"] = Value::Null;
            } else if run["batch"].is_array() {
                // RECOVERY-PER-CALL: the reviewer names the uncertain call when
                // more than one write was in flight. No other call is retried.
                let uncertain = run["batch"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .filter(|(_, item)| item["state"] == "uncertain")
                    .map(|(idx, _)| idx)
                    .collect::<Vec<_>>();
                // Abandoning ends the whole run, so it names no call.
                let idx = if body["decision"] == "abandon" {
                    0
                } else if let Some(call_id) = body["call_id"].as_str() {
                    uncertain
                        .iter()
                        .copied()
                        .find(|idx| run["batch"][*idx]["pending"]["call_id"] == call_id)
                        .ok_or_else(|| bad("Unknown uncertain call ID"))?
                } else if uncertain.len() == 1 {
                    uncertain[0]
                } else {
                    return Err(bad("Specify call_id for uncertain parallel writes"));
                };
                match body["decision"].as_str() {
                    Some("abandon") => {
                        run["status"] = json!("cancelled");
                        run["uncertain"] = json!(false);
                        run["recovery_abandoned"] = json!(true);
                    }
                    Some("retry") => {
                        if app.shutoff().await? {
                            return Err(conflict("Clear global shutoff first"));
                        }
                        // A retry is a new authorization attempt with a new ID.
                        run["batch"][idx]["state"] = json!("new");
                        run["batch"][idx]["pending"] = Value::Null;
                        run["batch"][idx]["result"] = Value::Null;
                    }
                    Some("accept") => {
                        let output = required(body, "output", 1048576)?;
                        run["batch"][idx]["result"] =
                            json!({"status":"reconciled","output":output});
                        run["batch"][idx]["state"] = json!("done");
                    }
                    _ => return Err(bad("Choose retry, accept, or abandon")),
                }
                if body["decision"] != "abandon" {
                    run["uncertain"] = json!(parallel_batch::uncertain_count(&run) > 0);
                    run["status"] = json!(if run["uncertain"] == true {
                        "recovery"
                    } else if app.shutoff().await? {
                        "stopped"
                    } else {
                        "queued"
                    });
                }
                run["pending"] = Value::Null;
            } else {
                match body["decision"].as_str() {
                    Some("abandon") => {
                        run["status"] = json!("cancelled");
                        run["uncertain"] = json!(false);
                        run["recovery_abandoned"] = json!(true);
                    }
                    Some("retry") => {
                        if app.shutoff().await? {
                            return Err(conflict("Clear global shutoff first"));
                        }
                        run["pending"]["state"] = json!("requested");
                        run["pending"]["decision"] = Value::Null;
                        run["status"] = json!("queued");
                        run["uncertain"] = json!(false);
                    }
                    Some("accept") => {
                        let output = required(body, "output", 1048576)?;
                        append_tool(&mut run, &json!({"status":"reconciled","output":output}))?;
                        run["status"] = json!(if app.shutoff().await? {
                            "stopped"
                        } else {
                            "queued"
                        });
                        run["uncertain"] = json!(false);
                    }
                    _ => return Err(bad("Choose retry, accept, or abandon")),
                }
            }
        }
        _ => return Err(ApiError(StatusCode::NOT_FOUND, "Unknown run action".into())),
    }
    if action == "recovery" && !generation_live && !terminal(status(&run)) {
        // Reconciliation records known outcomes but never revives withdrawn work.
        run["status"] = json!(if run["uncertain"] == true {
            "recovery"
        } else {
            "stopped"
        });
    }
    // Admission-lock R6, reserve before reopen: a run going again (resumed, retried or its
    // outcome accepted) takes its slot back in `app.db` before it is saved as going, so every
    // admission that counts after this sees it; without the limits' check, so a resume is
    // never refused (the run waits its turn at claim). If this fails nothing is written: the
    // run stays as it was and the same action can be sent again.
    if matches!(action, "resume" | "recovery")
        && matches!(status(&run), "queued" | "waiting_external")
    {
        app.store.retake_requester_slot(&run).await?;
        // The person's earlier Stop is over: what ends this run from here on is not that Stop.
        if let Some(fields) = run.as_object_mut() {
            fields.remove("stopped_by");
        }
    }
    let result = public_run(&run);
    let resolved = action == "recovery" && status(&run) != "recovery";
    let documents = vec![
        (key("run", id), run),
        (receipt_key, json!({"digest":digest(body),"result":result})),
    ];
    let session = result["session_id"]
        .as_str()
        .expect("decision results carry their session");
    // Resuming a failed run deliberately revives it: revision, generation and lease fences
    // still apply, but the finished-run fence is lifted for this one command.
    let written = if action == "resume" {
        app.store
            .atomic_docs_event_override(documents, session, "run_status", &result)
            .await
    } else {
        app.store
            .atomic_docs_event(documents, session, "run_status", &result)
            .await
    };
    if let Err(error) = written {
        if action == "resume" {
            // A failed run may no longer be resumable (its session or participation moved on).
            // Name that instead of reporting an anonymous storage fault; the log keeps the cause.
            tracing::error!(run = %id, error = %format!("{error:#}"), "Run resume failed");
            return Err(
                if error
                    .to_string()
                    .to_ascii_lowercase()
                    .contains("participation")
                {
                    conflict(
                    "The conversation's participation changed; send a new message instead of resuming",
                )
                } else {
                    conflict("The run could not be resumed; send a new message to continue")
                },
            );
        }
        return Err(error.into());
    }
    if resolved {
        // The reviewer's decision resolves the uncertain write that held the queue.
        if let Some(sid) = result["session_id"].as_str() {
            app.store
                .followup_release_hold(sid, crate::followup_queue::RECOVERY_HOLD)
                .await?;
        }
    }
    let mut views = vec![result];
    crate::shared_projection::runs(app, &mut views).await?;
    Ok((views.remove(0), whose))
}
/// The next live-stream batch after `cursor`, projected for `reader` exactly as the chat read
/// is (`reader_messages`, which also drops operator-only notice details), with the reader's
/// authority read fresh for every non-empty batch. `None` ends the stream.
async fn stream_batch(
    app: &App,
    id: &str,
    cursor: i64,
    reader: &str,
    agent: &str,
) -> Option<Vec<Value>> {
    // The database never answers below the reader's part of the chat, whatever cursor is asked.
    let cursor = cursor.max(crate::shared_chat::earliest(app) - 1);
    let mut batch = app.store.chat_events(id, cursor).await.ok()?;
    if !batch.is_empty() {
        super::chat_sessions::reader_messages(app, reader, agent, &mut batch)
            .await
            .ok()?;
    }
    Some(batch)
}
#[cfg(test)]
mod stream_notice_detail_tests {
    use super::*;
    use webagent_access_host_storage::AccessRepositoryStore;

    // The live stream's own batch leaves out a notice's full cause for a member and keeps it
    // for the agent's owner.
    #[tokio::test]
    async fn a_stream_batch_drops_a_notice_detail_for_a_member() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let account = json!({"user_id":"member","username":"member","role":"user","tier_id":"free","status":"active","access_revision":1,"generation":"fixture","is_approved":true});
        sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES(?,?,?)")
            .bind("member")
            .bind("member")
            .bind(app.store.seal(&account).unwrap())
            .execute(&app.store.app_pool)
            .await
            .unwrap();
        app.store
            .access_repository()
            .manage_agent_member(
                "admin",
                "member",
                "shared_default",
                Some("member"),
                false,
                0,
            )
            .await
            .unwrap();
        let sid = crate::runtime_tests::conversation(&app).await;
        sqlx::query(
            "INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,?,'r','notice',?,?)",
        )
        .bind("notice-row")
        .bind(&sid)
        .bind(app.store.seal(&json!({"text":"needs attention","detail":"full cause"})).unwrap())
        .bind(now() as i64)
        .execute(&app.store.pool)
        .await
        .unwrap();
        let notice = |batch: Vec<Value>| {
            batch
                .into_iter()
                .find(|row| row["role"] == "notice")
                .unwrap()
        };
        let member = notice(
            stream_batch(&app, &sid, 0, "member", "shared_default")
                .await
                .unwrap(),
        );
        assert_eq!(member["content"]["text"], "needs attention");
        assert!(member["content"].get("detail").is_none());
        let owner = notice(
            stream_batch(&app, &sid, 0, "admin", "shared_default")
                .await
                .unwrap(),
        );
        assert_eq!(owner["content"]["detail"], "full cause");
    }
}
#[cfg(test)]
mod shared_command_projection_tests {
    use super::*;
    /// Admission-lock R6 at the resume route: the slot is taken back before the run is saved
    /// as going; if that fails nothing is written (the run stays paused) and the same action
    /// succeeds when sent again; after it returns the run's slot is held, so an admission for
    /// the same requester counts it.
    #[tokio::test]
    async fn a_resume_takes_the_slot_back_first_and_a_failed_retake_writes_nothing() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let rid = crate::runtime_tests::queued(&app, &sid).await;
        let mut run = app.run(&rid).await.unwrap();
        run["status"] = json!("paused");
        app.store.put(&key("run", &rid), &run).await.unwrap();
        app.store.reconcile_requester_slots().await.unwrap();
        let released = || {
            let (rid, app) = (&rid, &app);
            async move {
                sqlx::query_scalar::<_, i64>(
                    "SELECT released FROM requester_run_slots WHERE run_id=?",
                )
                .bind(&rid)
                .fetch_one(&app.store.app_pool)
                .await
                .unwrap()
            }
        };
        assert_eq!(released().await, 2, "set aside while paused");
        crate::store::FAIL_RETAKE
            .lock()
            .unwrap()
            .insert(rid.clone());
        let error = command(
            State(app.clone()),
            Path((rid.clone(), "resume".into())),
            Json(json!({"client_request_id":"resume-1"})),
        )
        .await
        .unwrap_err();
        assert_eq!(error.0, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(app.run(&rid).await.unwrap()["status"], "paused");
        assert_eq!(released().await, 2);
        crate::store::FAIL_RETAKE.lock().unwrap().remove(&rid);
        let _ = command(
            State(app.clone()),
            Path((rid.clone(), "resume".into())),
            Json(json!({"client_request_id":"resume-2"})),
        )
        .await
        .unwrap();
        assert_eq!(app.run(&rid).await.unwrap()["status"], "queued");
        assert_eq!(
            released().await,
            0,
            "held again: counted by the next admission"
        );
    }
    #[tokio::test]
    async fn another_persons_run_is_stopped_by_the_owner_only_and_resumed_by_nobody_else() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let rid = crate::runtime_tests::queued(&app, &sid).await;
        let mut run = app.run(&rid).await.unwrap();
        run["requester_user_id"] = json!("alice");
        run["status"] = json!("paused");
        run["pending"] = json!({"id":"private-panel","state":"waiting","arguments":{"private":"owner-only"},"authorization":{"owner_user_id":"alice"}});
        app.store.put(&key("run", &rid), &run).await.unwrap();
        let mut bob = app.clone();
        bob.chat_actor = Some("bob".into());
        let error = command(
            State(bob.clone()),
            Path((rid.clone(), "resume".into())),
            Json(json!({"client_request_id":"resume"})),
        )
        .await
        .unwrap_err();
        assert_eq!(error.0, StatusCode::FORBIDDEN);
        let stop = |app: App| {
            command(
                State(app),
                Path((rid.clone(), "cancel".into())),
                Json(json!({"client_request_id":"stop"})),
            )
        };
        assert_eq!(stop(bob).await.unwrap_err().0, StatusCode::FORBIDDEN);
        assert_eq!(app.run(&rid).await.unwrap()["status"], "paused");
        for _ in 0..2 {
            let Json(result) = stop(app.clone()).await.unwrap();
            assert_eq!(result["status"], "cancelled");
            assert_eq!(result["can_decide"], false);
            assert!(result["pending"].is_null());
            assert!(!result.to_string().contains("owner-only"));
        }
    }
}

// Staff who did not join must not learn even the existence or revision of private Main Notes.
async fn opening_main_owner(app: &App, sid: &str, user: &str) -> bool {
    user == app.store.current_user_id()
        && app
            .store
            .get(&key("session", sid))
            .await
            .ok()
            .flatten()
            .is_some_and(|s| s["main_chat"] == true)
}
