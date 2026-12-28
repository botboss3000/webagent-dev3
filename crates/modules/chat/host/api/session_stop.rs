//! Two-stage chat stop. A run cancel stops only the conversation; a session stop also
//! ends the background work it leaves running and records it for the agent.
use super::*;
use crate::store::StoreRootExt;

const ACTIVE: [&str; 5] = [
    "queued",
    "running",
    "waiting_approval",
    "waiting_gate",
    "waiting_external",
];

/// Work a stop ends: also a run that waits for its payer's balance, which would go on by itself.
pub(super) fn active(run: &Value) -> bool {
    ACTIVE.contains(&status(run)) || webagent_engine::balance_wait::waiting_since(run).is_some()
}

/// Active runs in sub-agent conversations that `sid` spawned.
async fn child_runs(app: &App, sid: &str) -> Result<Vec<Value>> {
    let mut children = Vec::new();
    for receipt in app
        .store
        .list(&format!("receipt:agent_message:{sid}:"))
        .await?
    {
        if receipt["result"]["session_created"] == true {
            if let Some(id) = receipt["result"]["session_id"].as_str() {
                children.push(id.to_owned());
            }
        }
    }
    children.sort();
    children.dedup();
    let mut runs = Vec::new();
    for child in &children {
        runs.extend(
            app.store
                .active_runs_for(child)
                .await?
                .into_iter()
                .filter(|run| active(run) && run["session_id"] == child.as_str()),
        );
    }
    Ok(runs)
}

/// Open terminals and preview tunnels the worker holds for `sid`; unknown counts as none.
async fn worker_resources(app: &App, sid: &str) -> Value {
    if !app.tool_socket.exists() {
        return json!({});
    }
    let empty = json!({});
    let call = crate::tools::execute_trusted(
        "administrator_resources",
        &empty,
        sid,
        &app.tool_socket,
        None,
        CancellationToken::new(),
    );
    match tokio::time::timeout(Duration::from_secs(2), call).await {
        Ok(Ok(value)) if value["status"] == "success" => value["output"].clone(),
        _ => json!({}),
    }
}

/// Background work that survives a conversation stop, as `{kind,id,label}` rows.
pub(crate) async fn background_processes(app: &App, sid: &str) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    for task in app.store.background_scan(Some(sid)).await? {
        if matches!(task["status"].as_str(), Some("queued" | "running")) {
            let name = task["name"].as_str().unwrap_or("task");
            rows.push(json!({"kind":"background_task","id":task["id"],"label":format!("Background {name}")}));
        }
    }
    for run in child_runs(app, sid).await? {
        rows.push(
            json!({"kind":"sub_agent","id":run["session_id"],"label":"Sub-agent conversation"}),
        );
    }
    #[cfg(feature = "administrator")]
    let jobs = webagent_administration_host::watch::session_jobs(
        &crate::tools::administrator::Host(app),
        sid,
    )
    .await
    .unwrap_or(0);
    // Without the Administrator tier a session runs no broker jobs.
    #[cfg(not(feature = "administrator"))]
    let jobs = 0;
    for n in 0..jobs {
        rows.push(json!({"kind":"build","id":format!("build-{n}"),"label":"Build or host job"}));
    }
    if app
        .store
        .get(&format!("administrator_browser:{sid}"))
        .await?
        .is_some()
    {
        rows.push(json!({"kind":"browser","id":"browser","label":"Development browser login"}));
    }
    let worker = worker_resources(app, sid).await;
    for (kind, label) in [("terminals", "Terminal"), ("tunnels", "Preview tunnel")] {
        for n in 0..worker[kind].as_u64().unwrap_or(0) {
            rows.push(json!({"kind":kind,"id":format!("{kind}-{n}"),"label":label}));
        }
    }
    for automation in crate::modules::session_automations(app, sid).await? {
        let prompt: String = automation["prompt"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(60)
            .collect();
        rows.push(json!({"kind":"automation","id":automation["id"],"label":format!("Automation: {prompt}")}));
    }
    Ok(rows)
}

/// Cancel `sid`'s active runs and its sub-agent runs, and its queued or running background
/// tasks. With `keep_builds` a running broker job keeps building but goes quiet; returns those
/// tasks' ids.
async fn stop_runs_and_tasks(
    app: &App,
    sid: &str,
    request: &str,
    keep_builds: bool,
) -> Result<Vec<Value>, ApiError> {
    let mut runs: Vec<Value> = app
        .store
        .active_runs_for(sid)
        .await?
        .into_iter()
        .filter(|run| active(run) && run["session_id"] == sid)
        .collect();
    runs.extend(child_runs(app, sid).await?);
    for run in runs {
        let Some(rid) = run["id"].as_str() else {
            continue;
        };
        // A run that finished meanwhile reports a conflict; nothing remains to stop.
        let _ = crate::command(
            State(app.clone()),
            Path((rid.to_owned(), "cancel".into())),
            Json(json!({"client_request_id":format!("session-stop:{request}:{rid}")})),
        )
        .await;
    }
    let mut quiet = Vec::new();
    for mut task in app.store.background_scan(Some(sid)).await? {
        if matches!(task["status"].as_str(), Some("queued" | "running")) {
            let revision = task["revision"].as_u64().unwrap_or(0);
            if webagent_app_runs::stop_task(&mut task, keep_builds) {
                quiet.push(task["id"].clone());
            }
            // A lost race means the task already moved on; its executor rechecks authority.
            app.store.background_cas(&task, Some(revision)).await?;
        }
    }
    Ok(quiet)
}

// doc: message-policy#stop-and-undo
/// "Stop and undo": stop what keeps an undo from running (runs, sub-agent runs, background
/// tasks; a broker job keeps building quietly) and end any run left in recovery review, whose
/// interrupted write may or may not have happened. Automations, terminals and tunnels are left
/// alone. Returns the quiet broker tasks, which the undo then no longer waits for.
pub(crate) async fn stop_for_undo(
    app: &App,
    sid: &str,
    request: &str,
) -> Result<Vec<String>, ApiError> {
    let quiet = stop_runs_and_tasks(app, sid, request, true).await?;
    let recovering: Vec<Value> = app
        .store
        .active_runs_for(sid)
        .await?
        .into_iter()
        .filter(|run| run["session_id"] == sid && status(run) == "recovery")
        .collect();
    for run in recovering {
        let Some(rid) = run["id"].as_str() else {
            continue;
        };
        let _ = crate::command(
            State(app.clone()),
            Path((rid.to_owned(), "recovery".into())),
            Json(
                json!({"client_request_id":format!("undo-stop:{request}:{rid}"),
                "decision":"abandon"}),
            ),
        )
        .await;
    }
    Ok(quiet
        .iter()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect())
}

// doc: message-policy#stop
/// Stop everything `sid` runs: its runs, sub-agent runs, background tasks, automations and
/// persistent resources. Records what was stopped so the next message tells the agent.
pub(crate) async fn stop_session_work(
    app: &App,
    sid: &str,
    request: &str,
    keep_builds: bool,
) -> Result<(Vec<Value>, Vec<Value>), ApiError> {
    let mut processes = background_processes(app, sid).await?;
    let quiet = stop_runs_and_tasks(app, sid, request, keep_builds).await?;
    crate::modules::pause_session_automations(app, sid).await?;
    // The user's stop ends the conversation's work but not a broker job already running;
    // archiving or deleting the agent stops builds too.
    crate::phase3_api::stop_session_resources(app, sid, keep_builds).await?;
    // Running broker jobs were not stopped: report them as still building instead.
    let still_building = if keep_builds {
        crate::api::build_tasks::building(app, sid)
            .await
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    if keep_builds {
        processes.retain(|process| process["kind"] != "build" && !quiet.contains(&process["id"]));
    }
    // `session_id` lets permanent deletion remove this record with the conversation.
    let record = json!({"session_id":sid,"processes":processes,"still_building":still_building,
            "stopped_at":now(),"delivered":false});
    app.store
        .put(&format!("session_stopped:{sid}"), &record)
        .await?;
    app.store
        .event(sid, "session_stopped", &json!({"count":processes.len()}))
        .await?;
    crate::wake::notify_account(app, crate::wake::Kind::Run).await;
    Ok((processes, still_building))
}

/// One-time model note for the first message after a total stop.
pub(crate) fn stopped_note(record: &Value) -> String {
    let labels: Vec<&str> = record["processes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|process| process["label"].as_str())
        .collect();
    let stopped = if labels.is_empty() {
        "no background work".to_owned()
    } else {
        labels.join("; ")
    };
    let building: Vec<&str> = record["still_building"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|task| task["name"].as_str().or(task["task_id"].as_str()))
        .collect();
    let building = if building.is_empty() {
        String::new()
    } else {
        format!(
            " Broker tasks still building (not stopped, no further updates to you): {}.",
            building.join("; ")
        )
    };
    // Board notes that arrived while stopped wait here instead of starting a run.
    let notes: Vec<String> = record["board_notes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(crate::session_messaging::board_notice_text)
        .collect();
    let notes = if notes.is_empty() {
        String::new()
    } else {
        format!(
            "\n[Board notes left on your broker tasks while stopped (the senders were told the chat \
             was stopped):]\n{}",
            notes.join("\n\n")
        )
    };
    format!(
        "[Host note: the user fully stopped this conversation and its background work. \
         Stopped: {stopped}.{building} Do not restart any of it on your own. If the request \
         needs any of it, list what was stopped and ask the user which to restart.]{notes}"
    )
}

pub(crate) async fn background(State(app): State<App>, Path(sid): Path<String>) -> Api {
    if app.store.get(&key("session", &sid)).await?.is_none() {
        return Err(ApiError(StatusCode::NOT_FOUND, "Session not found".into()));
    }
    let processes = background_processes(&app, &sid).await?;
    Ok(Json(json!({"count":processes.len(),"processes":processes})))
}

// doc: message-policy#stop
/// Hold the outside agent of chat `sid`, whose record is `session`, and stop its work in every
/// chat. Nothing in a chat that no outside agent started, or for someone who only joined it:
/// their stop ends this chat's work, not the owner's agent everywhere. Held first, so nothing new starts
/// while its runs are stopped. The caller holds no App.gate.
pub(crate) async fn stop_client(app: &App, sid: &str, session: &Value) -> Result<(), ApiError> {
    let own = crate::shared_chat::actor(app) == app.store.current_user_id();
    if !own || !session["outside_agent"].is_object() {
        return Ok(());
    }
    let mut running = Vec::new();
    for view in app
        .store
        .session_runs_with_status(sid, webagent_app_runs::UNFINISHED)
        .await?
    {
        // Only the run says who asked for it; the list does not.
        if let Some(id) = view["id"].as_str() {
            let run = app.run_fields(id).await?;
            running.extend(run["outside"]["connection_id"].as_str().map(str::to_owned));
        }
    }
    let connections =
        webagent_outside_agents_host::stopped(&app.store, sid, session, running).await?;
    webagent_app_runs::stop_connection_runs(app, &connections, "Stopped by the person").await?;
    crate::wake::notify_account(app, crate::wake::Kind::Run).await;
    Ok(())
}

pub(crate) async fn stop(
    State(app): State<App>,
    Path(sid): Path<String>,
    Json(body): Json<Value>,
) -> Api {
    let request = required(&body, "client_request_id", 128)?;
    if let Some(session) = app.store.get(&key("session", &sid)).await? {
        stop_client(&app, &sid, &session).await?;
    }
    let (stopped, still_building) = stop_session_work(&app, &sid, request, true).await?;
    Ok(Json(
        json!({"stopped":stopped,"still_building":still_building,"count":0}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopped_note_lists_work_and_asks_before_restart() {
        let record = json!({"processes":[{"label":"Build or host job"},{"label":"Terminal"}]});
        let note = stopped_note(&record);
        assert!(note.contains("Stopped: Build or host job; Terminal."));
        assert!(note.contains("ask the user which to restart"));
        assert!(stopped_note(&json!({})).contains("Stopped: no background work."));
    }
}
