use super::build_tasks;
use super::config;
use super::models::ModelRecords;
use super::ports::{
    AgentPolicy, ChatAuthority, ContextDiagnostics, CredentialBindings, FollowupQueue,
    InstallationAccess, MainGuidance, ModelDiagnostics, ModuleBindings, NativePolicy, PromptSlots,
    ProviderUsage, RunObservation, RunPresentation, ScopedStorage, SkillSources, StartupPolicy,
};
use super::Runtime;
use crate::context::abilities::Catalog;
use crate::ports::{AdmissionEffects, ChatEffects, NotificationEffects, ToolJournal, UsageEffects};
use crate::repository::RunLease;
use crate::tools;
use crate::{now, status};
use anyhow::bail;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// What a board note's delivery reports for a builder chat that is not active: an archived or
/// deleted chat parks its broker task for good, any other inactive chat leaves it unattended.
fn inactive_outcome(status: &Value) -> &'static str {
    match status.as_str() {
        Some("archived") => "archived",
        Some("deleted") => "deleted",
        _ => "inactive",
    }
}

#[cfg(test)]
mod inactive_outcome_tests {
    use super::inactive_outcome;
    use serde_json::json;

    #[test]
    fn archived_and_deleted_chats_are_reported_by_name() {
        assert_eq!(inactive_outcome(&json!("archived")), "archived");
        assert_eq!(inactive_outcome(&json!("deleted")), "deleted");
        assert_eq!(inactive_outcome(&json!("paused")), "inactive");
        assert_eq!(inactive_outcome(&json!(null)), "inactive");
    }
}

impl<
        S: ScopedStorage
            + ModelRecords
            + ToolJournal
            + ChatEffects
            + AdmissionEffects
            + NotificationEffects
            + UsageEffects
            + RunObservation
            + RunPresentation,
        C: config::SchemaCatalog,
        B: Catalog,
        A: super::actions::Actions<S> + Clone + PartialEq,
        H: ChatAuthority<S>,
        M: ModuleBindings<S>,
        X: AgentPolicy<S>
            + NativePolicy
            + CredentialBindings<S>
            + SkillSources<S>
            + PromptSlots<S>
            + MainGuidance<S>
            + ModelDiagnostics<S>
            + InstallationAccess<S>
            + ContextDiagnostics<S>
            + ProviderUsage
            + StartupPolicy<S>
            + FollowupQueue<S>
            + super::native::NativeDispatch<S, C, B, H::Binding>,
    > Runtime<S, C, B, A, H, M, X>
{
    // Reopen unfinished runs after interruption; hold uncertain writes for review.

    pub fn reconcile_late_tool_result(run: &mut Value, result: Result<Value>) -> Result<bool> {
        if run["uncertain"] != true {
            return Ok(false);
        }
        let value = match result {
            Ok(value)
                if !matches!(
                    value["status"].as_str(),
                    Some("cancelled" | "timeout" | "uncertain")
                ) =>
            {
                value
            }
            _ => return Ok(false),
        };
        Self::append_tool(run, &value)?;
        run["uncertain"] = json!(false);
        if status(run) == "recovery" {
            run["status"] = json!(if run["error"] == "Cancelled by user" {
                "cancelled"
            } else {
                "stopped"
            });
        }
        Ok(true)
    }

    fn pending_build_finish(run: &Value) -> bool {
        matches!(
            run["pending"]["name"].as_str(),
            Some("v3_build_work" | "build_work")
        ) && run["pending"]["arguments"]["action"] == "finish"
            && run["pending"]["state"] == "executing"
    }
    /// A pending broker call whose job the run is waiting on: a finish, a queued check, a
    /// `wait` that follows a job an earlier call returned early from, or a `decide`.
    fn pending_build_job(run: &Value) -> bool {
        matches!(
            run["pending"]["name"].as_str(),
            Some("v3_build_work" | "build_work")
        ) && matches!(
            run["pending"]["arguments"]["action"].as_str(),
            Some("finish" | "check" | "wait" | "decide")
        ) && run["pending"]["state"] == "executing"
    }
    pub fn attach_external_build_result(run: &mut Value, result: &Value) -> Result<()> {
        if status(run) != "waiting_external"
            || !Self::pending_build_job(run)
            || run["pending"]["external_job"]["kind"] != "v3_build"
        {
            bail!("No pending external build result");
        }
        // The job's end counts for Auto-plus while the pending call still names it.
        super::auto_plus::observe_job_end(run, result);
        Self::append_tool(run, result)?;
        run["status"] = json!("queued");
        run["error"] = Value::Null;
        Ok(())
    }
    /// Record one poll of a build-waiting run's job for the Broker chip and act on it. An
    /// alert (stalled, broker unreadable) posts one chat line and returns the waiting
    /// call early, so the agent decides; a job that ends without completing posts a line,
    /// and its end becomes the call's result.
    async fn follow_build(app: &Self, run: &mut Value, poll: Result<BuildPoll>) -> Result<()> {
        let rid = run["id"].as_str().unwrap_or_default().to_owned();
        let sid = run["session_id"].as_str().unwrap_or_default().to_owned();
        let now = now();
        match poll {
            Ok(BuildPoll::Waiting(None)) => Ok(()),
            Ok(BuildPoll::Waiting(Some(progress))) => {
                let Some(job_id) = progress["job_id"].as_str().map(str::to_owned) else {
                    return Ok(());
                };
                let seen = run.clone();
                let (alert, resumed, task, unnamed) =
                    build_tasks::update(app.store.records(), &sid, |record| {
                        let job = job_entry(record, &seen, &job_id, now);
                        let resumed = build_tasks::broker_answered(job);
                        build_tasks::snapshot(job, &progress, now);
                        let alert = build_tasks::alert(job, &progress);
                        let task = build_tasks::task_of(record, &job_id);
                        let unnamed = task
                            .as_deref()
                            .is_some_and(|task| !build_tasks::named(record, task));
                        build_tasks::trim(record);
                        (alert, resumed, task, unnamed)
                    })
                    .await?;
                if let Some(task) = task.as_deref().filter(|_| unnamed) {
                    let summary = tokio::time::timeout(
                        Duration::from_secs(3),
                        Self::task_summary(app, run, task),
                    )
                    .await;
                    if let Ok(Ok(Some(summary))) = summary {
                        build_tasks::update(app.store.records(), &sid, |record| {
                            build_tasks::name_task(record, task, &summary);
                        })
                        .await?;
                    }
                }
                if let Some(text) = resumed {
                    Self::build_line(app, run, &job_id, "resumed", &text).await?;
                }
                if let Some((reason, text)) = alert {
                    Self::build_line(app, run, &job_id, reason.as_str(), &text).await?;
                    let result =
                        build_tasks::early_result(&reason, &text, &job_id, task.as_deref());
                    Self::return_build_result(app, run, &result).await?;
                }
                Ok(())
            }
            Ok(BuildPoll::Done(result)) => {
                let output = &result["output"];
                if let Some(job_id) = output["job_id"].as_str() {
                    let seen = run.clone();
                    build_tasks::update(app.store.records(), &sid, |record| {
                        let job = job_entry(record, &seen, job_id, now);
                        build_tasks::broker_answered(job);
                        if output["stages"].is_object() {
                            build_tasks::snapshot(job, &output["stages"], now);
                        }
                        job["status"] = output["status"].clone();
                        build_tasks::trim(record);
                    })
                    .await?;
                    if let Some(text) = build_tasks::ended_line(output) {
                        Self::build_line(app, run, job_id, "ended", &text).await?;
                    }
                }
                Self::return_build_result(app, run, &result).await
            }
            Err(error) => {
                tracing::warn!(run_id=%rid,"Build receipt reconciliation deferred: {error}");
                let Some(job_id) = run["pending"]["external_job"]["job_id"]
                    .as_str()
                    .map(str::to_owned)
                else {
                    return Ok(());
                };
                let seen = run.clone();
                let (alert, task) = build_tasks::update(app.store.records(), &sid, |record| {
                    let alert = build_tasks::broker_failed(job_entry(record, &seen, &job_id, now));
                    (alert, build_tasks::task_of(record, &job_id))
                })
                .await?;
                if let Some((reason, text)) = alert {
                    Self::build_line(app, run, &job_id, reason.as_str(), &text).await?;
                    let result =
                        build_tasks::early_result(&reason, &text, &job_id, task.as_deref());
                    Self::return_build_result(app, run, &result).await?;
                }
                Ok(())
            }
        }
    }
    /// A user message arrived during a build wait: give the build call a stand-in result
    /// and continue the run; the job is followed as a detached task and its result
    /// delivered later. False when no task could be recorded (the wait continues).
    async fn detach_build(app: &Self, run: &mut Value) -> Result<bool> {
        let pending = run["pending"].clone();
        let args = pending["arguments"].clone();
        let Some(task_id) = app
            .background_detach_record(run, &args, pending.clone())
            .await?
        else {
            return Ok(false);
        };
        let name = pending["name"]
            .as_str()
            .unwrap_or("v3_build_work")
            .to_owned();
        let call_id = pending["call_id"].as_str().unwrap_or("").to_owned();
        tools::retry_guard::mark_running(run, &name, &args, &call_id, &task_id, &A::retry(&name));
        let job = pending["external_job"]["job_id"]
            .as_str()
            .unwrap_or("unknown");
        let result = json!({"status":"running","call_id":task_id,"output":format!(
            "Build job {job} is still running as background call {task_id}: the user sent a \
             message, so you can answer it now. You get a background notice when the job \
             ends or a stage stalls. Do not submit this build again.")});
        Self::append_tool(run, &result)?;
        run["status"] = json!("queued");
        run["error"] = Value::Null;
        let rid = run["id"].as_str().unwrap_or_default().to_owned();
        app.store
            .save_run_override(
                run,
                "tool_result",
                &json!({"run_id":rid,"name":name,"result":result}),
            )
            .await?;
        Ok(true)
    }
    /// Follow background build tasks: keep the Broker chip current, report a stalled
    /// stage, and report the job's end as a background notice that wakes the agent. After a
    /// session stop the task is quiet: the chip still updates but no notice is sent.
    /// Called without the loop's lock: each build poll (a broker socket call, up to 3 s) runs
    /// unlocked and only the writes it leads to take the lock, since the Broker chip record
    /// (`build_tasks::update`) and `stage_background_notice` (its once-only check and the
    /// friction list the run step's `improvement_flush` also writes) read and then write
    /// without a revision check. A claim wait may send an edit to the broker again, so it
    /// keeps the lock for its whole follow, as before.
    async fn follow_detached_builds(app: &Self) -> Result<()> {
        let tasks = app.store.background_scan(None).await?;
        let newest = newest_claim_waits(&tasks);
        for mut task in tasks {
            if task["detached"] != true
                || task["status"] != "running"
                || !task["external_pending"].is_object()
            {
                continue;
            }
            let sid = task["session_id"].as_str().unwrap_or_default().to_owned();
            let follow = json!({"id":task["run_id"],"session_id":sid,
                "pending":task["external_pending"]});
            if let Some(broker_id) = follow["pending"]["external_job"]["claims_for"].as_str() {
                // Only the newest wait of a task sends its edit: an older one would put back
                // the edit a newer refused edit replaced at the broker.
                let key = (sid.clone(), broker_id.to_owned());
                let _guard = app.handles.gate.lock().await;
                if newest.get(&key).map(String::as_str) != task["id"].as_str() {
                    let result = json!({"status":"success","output":{"status":"superseded",
                        "broker_id":broker_id,"message":"A newer wait follows this task."}});
                    Self::end_claim_wait(app, &mut task, &sid, result, false).await?;
                    continue;
                }
                Self::follow_claim_wait(app, &mut task, &follow).await?;
                continue;
            }
            let poll =
                tokio::time::timeout(Duration::from_secs(3), Self::build_result(app, &follow))
                    .await;
            let _guard = app.handles.gate.lock().await;
            let now = now();
            match poll {
                Ok(Ok(BuildPoll::Waiting(Some(progress)))) => {
                    let Some(job_id) = progress["job_id"].as_str().map(str::to_owned) else {
                        continue;
                    };
                    let (alert, job_task) =
                        build_tasks::update(app.store.records(), &sid, |record| {
                            let job = job_entry(record, &follow, &job_id, now);
                            build_tasks::broker_answered(job);
                            build_tasks::snapshot(job, &progress, now);
                            let alert = build_tasks::alert(job, &progress);
                            let job_task = build_tasks::task_of(record, &job_id);
                            build_tasks::trim(record);
                            (alert, job_task)
                        })
                        .await?;
                    if let Some((reason, text)) = alert.filter(|_| task["quiet"] != true) {
                        let reason = reason.as_str();
                        app.stage_background_notice(
                            &sid,
                            &format!("build:{job_id}:{reason}:{now}"),
                            json!({"source":"build","title":job_title(&follow),"task":job_task,
                            "status":reason,"job_id":job_id,"run_id":task["run_id"],"reply":text}),
                        )
                        .await?;
                    }
                }
                Ok(Ok(BuildPoll::Done(result))) => {
                    let output = &result["output"];
                    let job_id = output["job_id"].as_str().unwrap_or("unknown").to_owned();
                    let job_task = build_tasks::update(app.store.records(), &sid, |record| {
                        let job = job_entry(record, &follow, &job_id, now);
                        build_tasks::broker_answered(job);
                        if output["stages"].is_object() {
                            build_tasks::snapshot(job, &output["stages"], now);
                        }
                        job["status"] = output["status"].clone();
                        let job_task = build_tasks::task_of(record, &job_id);
                        build_tasks::trim(record);
                        job_task
                    })
                    .await?;
                    let reply = build_tasks::ended_line(output)
                        .unwrap_or_else(|| ended_summary(output, &job_id));
                    let revision = task["revision"].as_u64().unwrap_or(0);
                    task["result"] = result.clone();
                    task["status"] = json!("completed");
                    task["completed_at"] = json!(now);
                    task["lease_until"] = json!(0);
                    task["delivery_run_id"] = json!("background_notice");
                    if !app.store.background_cas(&task, Some(revision)).await? {
                        continue;
                    }
                    app.store
                        .background_delivered(&task, "background_notice")
                        .await?;
                    crate::send_future(super::auto_plus::job_ended(
                        app.store.records(),
                        &task,
                        &follow["pending"],
                        &result,
                    ))
                    .await;
                    if task["quiet"] == true {
                        continue;
                    }
                    let key = format!("build:{job_id}:ended");
                    let notice = json!({
                        "source": "build",
                        "title": job_title(&follow),
                        "task": job_task,
                        "status": output["status"].as_str().unwrap_or("ended"),
                        "job_id": job_id,
                        "run_id": task["run_id"],
                        "task_id": task["id"],
                        "reply": reply,
                        "next": next_step(&follow, output),
                        "result": result,
                    });
                    app.stage_background_notice(&sid, &key, notice).await?;
                }
                _ => {}
            }
        }
        Ok(())
    }
    /// Show board notes on app-owned broker tasks in their owning chats, once each. An
    /// active chat gets a background notice (at most `WAKES_PER_HOUR` wakes; later notes
    /// wait); a chat the user stopped keeps the note for its next message; a stopped,
    /// inactive or deleted chat is reported back so the board answers the sender. The board
    /// calls and the account lookups run outside the loop's lock; each note's writes hold it.
    async fn follow_board(app: &Self) -> Result<()> {
        use super::board_delivery as board;
        let Ok(waiting) = board::call(&json!({"action":"undelivered","user":"app"})).await else {
            return Ok(()); // The board service is optional: it may be down or not installed.
        };
        let notes = waiting["notes"].as_array().cloned().unwrap_or_default();
        if notes.is_empty() {
            return Ok(());
        }
        let now = now();
        let mut marks = Vec::new();
        let mut woken = std::collections::BTreeSet::new();
        // Every account, read only when a chat is not where the shared database points.
        let mut every: Option<Vec<String>> = None;
        for note in &notes {
            let (Some(id), Some(sid)) = (note["id"].as_str(), note["owner_session"].as_str())
            else {
                continue;
            };
            // The owning chat may be in any account, whichever loop serves it: look in the
            // accounts the shared database names for it first, and in the others only when it
            // is not there (a chat older than its run slots).
            let named = match app.store.session_accounts(sid).await {
                Ok(named) => named,
                Err(error) => {
                    tracing::warn!(%error, "Chat accounts unreadable; looking in every account");
                    Vec::new()
                }
            };
            let mut owner = Self::session_in(app, &named, sid).await?;
            if owner.is_none() {
                if every.is_none() {
                    every = Some(app.store.all_user_ids().await?);
                }
                let rest: Vec<String> = every
                    .iter()
                    .flatten()
                    .filter(|user| !named.contains(user))
                    .cloned()
                    .collect();
                owner = Self::session_in(app, &rest, sid).await?;
            }
            // Taken after the lookup above opened the accounts (see `open_then_lock`).
            let _guard = app.handles.gate.lock().await;
            let outcome = match owner {
                None => "gone",
                Some((_, session)) if session["status"] != "active" => {
                    inactive_outcome(&session["status"])
                }
                Some((view, _)) => {
                    let stop_key = format!("session_stopped:{sid}");
                    let stopped = view
                        .store
                        .get(&stop_key)
                        .await?
                        .filter(|r| r["delivered"] != true);
                    if let Some(mut record) = stopped {
                        board::hold(&mut record, note);
                        view.store.put(&stop_key, &record).await?;
                        "stopped"
                    } else {
                        // One wake per chat per pass: its notices go out as one message.
                        if !woken.contains(sid) {
                            let wakes_key = crate::key("board_wakes", sid);
                            let mut wakes = view
                                .store
                                .get(&wakes_key)
                                .await?
                                .unwrap_or_else(|| json!({}));
                            if !board::allow(&mut wakes, now) {
                                continue;
                            }
                            view.store.put(&wakes_key, &wakes).await?;
                            woken.insert(sid.to_owned());
                        }
                        view.stage_background_notice(
                            sid,
                            &format!("board:{id}"),
                            board::notice(note),
                        )
                        .await?;
                        "delivered"
                    }
                }
            };
            marks.push(json!({"id":id,"outcome":outcome}));
        }
        if !marks.is_empty() {
            board::call(&json!({"action":"delivered","user":"app","notes":marks})).await?;
        }
        Ok(())
    }
    /// The first of `users` whose account stores chat `sid`, with the chat; an unreadable
    /// account is skipped.
    async fn session_in(app: &Self, users: &[String], sid: &str) -> Result<Option<(Self, Value)>> {
        for user in users {
            let Ok(view) = app.for_user_view(user).await else {
                continue;
            };
            if let Some(session) = view.store.get(&crate::key("session", sid)).await? {
                return Ok(Some((view, session)));
            }
        }
        Ok(None)
    }
    /// Follow one background claim wait; its end is a background notice that wakes the agent.
    async fn follow_claim_wait(app: &Self, task: &mut Value, follow: &Value) -> Result<()> {
        let poll =
            tokio::time::timeout(Duration::from_secs(5), Self::build_result(app, follow)).await;
        let result = match poll {
            Ok(Ok(BuildPoll::Done(result))) => result,
            Ok(Ok(BuildPoll::Waiting(_))) => return Ok(()),
            Ok(Err(error)) => {
                tracing::warn!(task = %task["id"], "claim wait poll failed: {error:#}");
                return Ok(());
            }
            Err(_) => {
                tracing::warn!(task = %task["id"], "claim wait poll timed out");
                return Ok(());
            }
        };
        let sid = follow["session_id"].as_str().unwrap_or_default();
        Self::end_claim_wait(app, task, sid, result, true).await
    }
    /// Complete a claim wait with `result`; with `notify` (and the session not stopped) its
    /// end is a background notice that wakes the agent.
    async fn end_claim_wait(
        app: &Self,
        task: &mut Value,
        sid: &str,
        result: Value,
        notify: bool,
    ) -> Result<()> {
        let output = &result["output"];
        let broker_id = output["broker_id"].as_str().unwrap_or("task");
        let revision = task["revision"].as_u64().unwrap_or(0);
        task["result"] = result.clone();
        task["status"] = json!("completed");
        task["completed_at"] = json!(now());
        task["lease_until"] = json!(0);
        task["delivery_run_id"] = json!("background_notice");
        if !app.store.background_cas(task, Some(revision)).await? {
            return Ok(());
        }
        app.store
            .background_delivered(task, "background_notice")
            .await?;
        if !notify || task["quiet"] == true {
            return Ok(());
        }
        let status = output["status"].as_str().unwrap_or("ended");
        app.stage_background_notice(sid, &format!("claims:{broker_id}:{status}:{}", now()),
            json!({"source":"build","title":"claim wait","task":broker_id,"status":status,
            "run_id":task["run_id"],"task_id":task["id"],"reply":output["message"],"result":result}))
            .await
    }
    /// Post one build chat line, keyed by job, kind and time so each is posted once.
    async fn build_line(
        app: &Self,
        run: &mut Value,
        job_id: &str,
        kind: &str,
        text: &str,
    ) -> Result<()> {
        let rid = run["id"].as_str().unwrap_or_default().to_owned();
        let short = job_id.get(..8).unwrap_or(job_id);
        let message_id = format!("working:{rid}:build:{short}:{kind}:{}", now());
        app.store
            .save_run_override_observed(
                run,
                "working_message",
                &json!({"id":message_id,"text":text}),
            )
            .await
    }
    /// Give the waiting build call its result and queue the run so the agent continues.
    async fn return_build_result(app: &Self, run: &mut Value, result: &Value) -> Result<()> {
        let rid = run["id"].as_str().unwrap_or_default().to_owned();
        Self::attach_external_build_result(run, result)?;
        app.store
            .save_run_override(
                run,
                "tool_result",
                &json!({"run_id":rid,"name":"v3_build_work","result":result}),
            )
            .await
    }
    /// The trusted identity and socket a build-waiting run reads its broker job with.
    async fn broker_identity(app: &Self, run: &Value) -> Result<(Value, std::path::PathBuf)> {
        let sid = run["session_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Missing session"))?;
        let rid = run["id"].as_str().ok_or_else(|| anyhow!("Missing run"))?;
        let finish = run["pending"]["arguments"]["action"] == "finish";
        let authority = match (run["pending"]["name"] == "build_work", finish) {
            (true, false) => "build_work",
            (true, true) => "build_work_finish",
            (false, false) => "v3_build_work",
            (false, true) => "v3_build_work_finish",
        };
        let fingerprint = app
            .native
            .host_fingerprint(app.native_view(), sid, rid, authority)
            .await?;
        let trusted = json!({"user_id":app.store.current_user_id(),"session_id":sid,
        "lease_until":now()+30,"access_fingerprint":fingerprint});
        Ok((trusted, app.native.recovery_build_socket(app.native_view())))
    }
    /// The session IDs the broker lists as blocking this session's own tasks. The broker
    /// names a blocker's session only when its task belongs to the same user; any failure
    /// gives an empty list, so the critical guard's hold stays.
    pub(super) async fn blocking_sessions(app: &Self, run: &Value) -> Vec<String> {
        let Some(sid) = run["session_id"].as_str() else {
            return Vec::new();
        };
        let Ok((trusted, socket)) = Self::broker_identity(app, run).await else {
            return Vec::new();
        };
        let Ok(read) = crate::tools::transport::execute_host_trusted(
            "build_work",
            &json!({"action":"reservations"}),
            sid,
            &socket,
            Some(trusted),
            CancellationToken::new(),
        )
        .await
        else {
            return Vec::new();
        };
        if read["status"] != "success" {
            return Vec::new();
        }
        read["output"]["tasks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["owned_by_caller"] == true)
            .flat_map(|row| row["linked_sessions"].as_array().into_iter().flatten())
            .filter_map(|s| s.as_str().map(str::to_owned))
            .collect()
    }
    /// The broker summary of one of the run's tasks, for the Broker chip's task name.
    async fn task_summary(app: &Self, run: &Value, task: &str) -> Result<Option<String>> {
        let sid = run["session_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Missing session"))?;
        let (trusted, socket) = Self::broker_identity(app, run).await?;
        let status = crate::tools::transport::execute_host_trusted(
            "v3_build_work",
            &json!({"action":"status","task_id":task}),
            sid,
            &socket,
            Some(trusted),
            CancellationToken::new(),
        )
        .await?;
        Ok(status["output"]["own"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["task_id"] == task))
            .and_then(|item| item["summary"].as_str().map(str::to_owned)))
    }
    async fn build_result(app: &Self, run: &Value) -> Result<BuildPoll> {
        let sid = run["session_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Missing session"))?;
        if let Some(task) = run["pending"]["external_job"]["claims_for"].as_str() {
            return Self::claim_result(app, run, sid, task).await;
        }
        let task = finish_task(run);
        let (trusted, socket_path) = Self::broker_identity(app, run).await?;
        let socket = &socket_path;
        let mut job_id = run["pending"]["external_job"]["job_id"]
            .as_str()
            .map(str::to_owned);
        if job_id.is_none() {
            // The broker may have admitted finish just before the loop stopped.
            // Resolve its task receipt; never submit another finish.
            let task = task.ok_or_else(|| anyhow!("Missing build task"))?;
            let status = crate::tools::transport::execute_host_trusted(
                "v3_build_work",
                &json!({"action":"status","task_id":task}),
                sid,
                socket,
                Some(trusted.clone()),
                CancellationToken::new(),
            )
            .await?;
            if status["status"] != "success" {
                bail!("Build task receipt unavailable");
            }
            let item = status["output"]["own"]
                .as_array()
                .and_then(|items| items.iter().find(|item| item["task_id"] == task));
            let Some(item) = item else {
                return Ok(BuildPoll::Done(json!({"status":"error","output":{
                "task_id":task,"status":"not_submitted","reason":"Task receipt unavailable; no build was submitted"}})));
            };
            if item["inputs_sha256"] != run["pending"]["arguments"]["expected_inputs_sha256"]
                && item["status"] == "closed"
            {
                bail!("Build task digest changed");
            }
            job_id = item["job_id"].as_str().map(str::to_owned);
            if job_id.is_none() && item["status"] == "open" {
                return Ok(BuildPoll::Done(json!({"status":"error","output":{
                "task_id":task,"status":"not_submitted","reason":not_submitted_reason(item,
                    run["pending"]["external_job"]["no_reply"] == true),
                "release_attempts":if run["pending"]["external_job"]["no_reply"] == true {
                    Value::Null } else { item["release_attempts"].clone() }}})));
            }
            if job_id.is_none() {
                return Ok(BuildPoll::Waiting(None));
            }
        }
        let Some(job_id) = job_id else {
            return Ok(BuildPoll::Waiting(None));
        };
        let response = crate::tools::transport::execute_host_trusted(
            "v3_worker_job",
            &json!({"job_id":job_id}),
            sid,
            socket,
            Some(trusted.clone()),
            CancellationToken::new(),
        )
        .await?;
        if response["status"] != "success" {
            bail!("Build job receipt unavailable");
        }
        let job = &response["output"];
        let state = job["status"].as_str().unwrap_or("");
        // Stage timings only; a missing table never holds back the result.
        let progress = crate::tools::transport::execute_host_trusted(
            "v3_build_progress",
            &json!({"job_id":job_id}),
            sid,
            socket,
            Some(trusted.clone()),
            CancellationToken::new(),
        )
        .await
        .ok()
        .filter(|reply| reply["status"] == "success")
        .map(|reply| reply["output"].clone());
        let terminal = matches!(
            state,
            "completed"
                | "failed"
                | "stale"
                | "cancelled"
                | "uncertain"
                | "interrupted"
                | "needs_decision"
        );
        // The broker commits a completed release and frees its claims right after it
        // finishes; wait briefly so the result carries that commit.
        let closing = state == "completed"
            && job["operation"] != "check"
            && job["rebuild_closeout"].is_null()
            && job["finished_at"]
                .as_f64()
                .is_some_and(|at| (now() as f64) - at < CLOSEOUT_WAIT_SECONDS);
        if !terminal || closing {
            return Ok(BuildPoll::Waiting(progress));
        }
        let mut output = ended_output(task, &job_id, state, job, progress);
        if state == "completed" && job["operation"] != "check" {
            // Only the status action lists the hints to answer; without it the notice goes out as it is.
            let status = crate::tools::transport::execute_host_trusted(
                "build_work",
                &json!({"action":"status","job_id":job_id}),
                sid,
                socket,
                Some(trusted.clone()),
                CancellationToken::new(),
            )
            .await;
            if let Ok(status) = status {
                output["lessons_to_answer"] = status["output"]["lessons_to_answer"].clone();
            }
        }
        if state == "completed" {
            let health = crate::tools::transport::execute_host_trusted(
                "v3_build_status",
                &json!({}),
                sid,
                socket,
                Some(trusted),
                CancellationToken::new(),
            )
            .await?;
            if health["status"] != "success" {
                return Ok(BuildPoll::Waiting(None));
            }
            let containers = &health["output"]["containers"];
            output["containers"] = containers.clone();
            output["verified_healthy"] = json!(["api", "loop"]
                .iter()
                .all(|role| containers[*role]["state"] == "running"
                    && containers[*role]["health"] == "healthy"));
        }
        Ok(BuildPoll::Done(json!({"status":"success","output":output})))
    }
    /// One poll of a task queued for claims. The broker never grants a queued request on
    /// its own, so this asks again once a minute, which also renews the request before the
    /// broker would orphan it. Done when granted, when the task closes or after two hours.
    async fn claim_result(app: &Self, run: &Value, sid: &str, task: &str) -> Result<BuildPoll> {
        let (trusted, socket) = Self::broker_identity(app, run).await?;
        let call = |args: Value| {
            let trusted = trusted.clone();
            let socket = socket.clone();
            async move {
                crate::tools::transport::execute_host_trusted(
                    // Claim actions are served only under the unified build_work name.
                    "build_work",
                    &args,
                    sid,
                    &socket,
                    Some(trusted),
                    CancellationToken::new(),
                )
                .await
            }
        };
        let done = |status: &str, message: String| {
            Ok(BuildPoll::Done(
                json!({"status":"success","output":{"status":status,
                "broker_id":task,"message":message}}),
            ))
        };
        let read = call(json!({"action":"reservations","task_id":task})).await?;
        if read["status"] != "success" {
            bail!("Task reservations unavailable");
        }
        let row = read["output"]["tasks"].as_array().and_then(|rows| {
            rows.iter()
                .find(|row| row["label"] == task && row["owned_by_caller"] == true)
                .cloned()
        });
        let Some(row) = row else {
            return done(
                "closed",
                format!("Task {task} closed or was abandoned while it waited for claims."),
            );
        };
        let requested: Vec<&str> = row["requested"]
            .as_array()
            .map(|q| q.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let replay = Some(&run["pending"]["external_job"]["replay"])
            .filter(|edit| matches!(edit["name"].as_str(), Some("file_edit" | "file_write")));
        if requested.is_empty() {
            if let Some(edit) = replay {
                // Granted by another call, or applied by a send whose reply was lost: the same
                // request returns its receipt, or says why it cannot apply now. A replay that
                // is still queued means another path is blocked; never report the whole request
                // as granted.
                let reply = Self::replay(app, run, sid, edit).await;
                let outcome = replayed(&reply);
                if outcome == Replayed::Queued {
                    return Ok(BuildPoll::Waiting(None));
                }
                return Ok(BuildPoll::Done(granted(task, edit, &outcome)));
            }
            return done("claims_granted", format!("Task {task} now holds its claims. Repeat the call that was refused (a check or finish: run it again); edits already in your draft are kept."));
        }
        let progress = claim_progress(&row);
        let waited = now().saturating_sub(
            run["pending"]["external_job"]["submitted_at"]
                .as_u64()
                .unwrap_or(0),
        );
        if waited > CLAIM_WAIT_SECONDS {
            return done("still_queued", format!("Task {task} is still queued for claims after 2 hours; reservations with this task_id lists blocked_by. Tell the user who blocks it; board notes are free text, the blocked_by list is the broker's state.{progress}"));
        }
        // A task orphaned while it waited goes back to waiting; the next poll retries.
        if row["state"] == "orphaned" {
            let reply = call(json!({"action":"recover","task_id":task,
                "expected_revision":row["revision"],"expected_epoch":row["epoch"],
                "request_id":format!("claim-wait-recover-{task}-{}", row["revision"])}))
            .await?;
            tracing::info!(task, status = %reply["status"], "claim wait recovered an orphaned task");
            if reply["status"] == "success" {
                return Ok(BuildPoll::Waiting(None));
            }
        }
        if !claim_retry_due(&row, now() as f64) {
            return Ok(BuildPoll::Waiting(None));
        }
        // Sending the refused edit again also renews the request; at the task's turn the
        // broker applies it onto current source when it still fits.
        if let Some(edit) = replay {
            let reply = Self::replay(app, run, sid, edit).await;
            tracing::info!(task, status = %reply["status"], "claim wait sent the queued edit again");
            match replayed(&reply) {
                outcome @ (Replayed::Applied(_) | Replayed::NoLongerFits(..)) => {
                    return Ok(BuildPoll::Done(granted(task, edit, &outcome)));
                }
                // Still queued, or refused before the grant (for example the task changed
                // since): retry the reservation below, which takes a claim freed meanwhile;
                // once granted the edit is sent once more.
                Replayed::Queued | Replayed::NotApplied(_) => {}
            }
        }
        let revision = &row["revision"];
        let paths: Vec<&str> = requested
            .iter()
            .filter_map(|scope| scope.strip_prefix("path:"))
            .collect();
        // Retrying the reservation also renews the request; module-only requests renew only.
        let mut ask = json!({"task_id":task,"expected_revision":revision,
            "expected_epoch":row["epoch"],"request_id":format!("claim-wait-{task}-{revision}")});
        if paths.is_empty() {
            ask["action"] = json!("heartbeat");
        } else {
            ask["action"] = json!("reserve");
            ask["paths"] = json!(paths);
        }
        let reply = call(ask).await?;
        tracing::info!(task, status = %reply["status"], acquired = %reply["output"]["acquired"],
            "claim wait retried the reservation");
        if reply["output"]["acquired"] == true {
            if let Some(edit) = replay {
                // Send the queued edit in this same poll, so the agent wakes as soon as the
                // claims are won; a still-blocked or refused send is retried next poll.
                let reply = Self::replay(app, run, sid, edit).await;
                return Ok(match replayed(&reply) {
                    outcome @ (Replayed::Applied(_) | Replayed::NoLongerFits(..)) => {
                        BuildPoll::Done(granted(task, edit, &outcome))
                    }
                    Replayed::Queued | Replayed::NotApplied(_) => BuildPoll::Waiting(None),
                });
            }
            return done("claims_granted", format!("Task {task} now holds its claims. Repeat the call that was refused (a check or finish: run it again); edits already in your draft are kept."));
        }
        if reply["status"] == "success" || reply["output"]["kind"] == "ownership_conflict" {
            return Ok(BuildPoll::Waiting(None));
        }
        let reason = reply["output"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| reply["output"].to_string());
        done(
            "refused",
            format!(
                "The broker refused the queued request for {task}: {}",
                reason.chars().take(300).collect::<String>()
            ),
        )
    }
    /// Send a claim wait's refused file edit again through its own tool path; an admission
    /// or transport failure reads as a refusal (nothing applied).
    async fn replay(app: &Self, run: &Value, sid: &str, edit: &Value) -> Value {
        let rid = run["id"].as_str().unwrap_or_default();
        let name = edit["name"].as_str().unwrap_or_default();
        let pending = edit["pending_id"].as_str().unwrap_or_default();
        app.native
            .replay_file_edit(
                app.native_view(),
                sid,
                rid,
                name,
                &edit["arguments"],
                pending,
            )
            .await
            .unwrap_or_else(|error| json!({"status":"failed","output":format!("{error:#}")}))
    }
    /// A planned restart's mark (`restart-cause.json` in the control directory, loop k's
    /// `restart-cause-k.json`): written by the loop on SIGTERM, or first by the broker with its
    /// deploy job and owning session (other loops copy that one into their own). Startup
    /// recovery deletes it, so a later crash is never mistaken for a planned restart.
    fn restart_cause(app: &Self) -> Option<Value> {
        let path = app.handles.control_dir.join(restart_cause_name());
        serde_json::from_slice::<Value>(&std::fs::read(path).ok()?)
            .ok()
            .filter(Value::is_object)
    }
    /// Window during which a cancellation-caused context pause is still reclaimed.
    const CANCELLED_PAUSE_RECLAIM_SECS: i64 = 24 * 60 * 60;
    /// Runs paused only because their context preparation was cancelled by a
    /// restart (before cancellation was distinguished from context faults).
    /// Preparation precedes any model dispatch or tool effect, and a new chat
    /// message supersedes paused runs, so a surviving one is a safe resume point.
    pub fn cancelled_context_pause(run: &Value, now: i64) -> bool {
        status(run) == "paused"
            && run["component_pause"].is_null()
            && run["uncertain"] != true
            && run["pending"]["state"] != "executing"
            && !super::batch::executing_write::<A>(run)
            && run["error"].as_str().is_some_and(|error| {
                error.starts_with("Context preparation failed at ")
                    && error.ends_with(": Engine call cancelled")
            })
            && run["updated_at"]
                .as_i64()
                .is_some_and(|at| now - at <= Self::CANCELLED_PAUSE_RECLAIM_SECS)
    }
    // After a restart, put safe unfinished work back in the queue. An interrupted
    // external write is held for review because its effect may already have happened.
    // The loop's process-wide lock is held per account, taken after the account is open, so a
    // pool with no free account-database slot never stops the other runs' steps while this
    // pass waits. LOOP-GATE-G2: and only for an account with something to take back
    // ([`recovery_needed`], read without the lock; the decisions are made again under it):
    // taking the lock for every account queued the pass behind run steps once per account,
    // and at a few hundred busy accounts it outlasted the watchdog (tester, 11-27).
    pub async fn recover(app: &Self, startup: bool) -> Result<()> {
        Self::recover_with(app, startup, None).await
    }
    /// [`Self::recover`], reporting progress to the loop's watchdog after every account, so a
    /// long pass over many accounts is not taken for a stalled dispatcher (one account that
    /// never finishes still is).
    pub async fn recover_with(
        app: &Self,
        startup: bool,
        progress: Option<&super::watchdog::Progress>,
    ) -> Result<()> {
        // Only boot recovery obeys the optional resume control. Uncertain effects
        // are always classified, and ordinary lease recovery retains its behavior.
        let resume = if !startup {
            true
        } else {
            match app.native.startup_resume(app.store.records()).await {
                Ok(enabled) => enabled,
                Err(_) => {
                    tracing::error!("Startup resume configuration unavailable; safe interrupted runs remain stopped");
                    false
                }
            }
        };
        // Which loop processes are alive, read once when a running run is first met: start-up
        // counts only other loops (this index's previous process is gone, whatever its row
        // says); a periodic pass also counts this process itself.
        let mut live: Option<Vec<String>> = None;
        let own = crate::partition::own().unwrap_or_default();
        for user in app.user_ids(startup).await? {
            let user_app = match app.for_user_view(&user).await {
                Ok(view) => view,
                Err(error) => {
                    tracing::warn!(%error, "Account skipped: its storage could not be opened");
                    continue;
                }
            };
            // Exactly the statuses `recovery_needed` and the loop below act on, with no
            // window: old stopped or paused runs cannot hide a run that needs taking back.
            let recoverable: &[&str] = if startup {
                &["paused", "running", "waiting_external"]
            } else {
                &["running", "waiting_external"]
            };
            let runs = user_app.store.runs_with_status(recoverable).await?;
            let tasks = user_app.store.background_scan(None).await?;
            let mine: std::collections::HashSet<String> = if startup {
                std::collections::HashSet::new()
            } else {
                app.active.lock().await.keys().cloned().collect()
            };
            let needed = recovery_needed(&runs, &tasks, startup, &mine);
            // Build polls are broker socket calls (up to 3 s each): made here, before the lock,
            // and used under it only for a run that is still waiting on the same job.
            let mut polls = std::collections::HashMap::new();
            for view in runs
                .iter()
                .filter(|view| status(view) == "waiting_external")
            {
                let Some(id) = view["id"].as_str() else {
                    continue;
                };
                let Ok(run) = user_app.run(id).await else {
                    continue;
                };
                let Some(key) = poll_key(&run) else {
                    continue;
                };
                let poll = tokio::time::timeout(
                    Duration::from_secs(3),
                    Self::build_result(&user_app, &run),
                )
                .await
                .unwrap_or_else(|_| Err(anyhow!("Broker read timed out")));
                polls.insert(id.to_owned(), (key, poll));
            }
            // Built here, run only under the lock inside `account_turn` (futures are lazy).
            let work = async {
                for view in user_app.store.runs_with_status(recoverable).await? {
                    let Some(id) = view["id"].as_str() else {
                        continue;
                    };
                    if startup && status(&view) == "paused" {
                        let mut run = user_app.run(id).await?;
                        if !Self::cancelled_context_pause(&run, now() as i64) {
                            continue;
                        }
                        if !resume
                            || app.shutoff().await?
                            || !user_app.run_model_authorized(&run).await
                            || !user_app
                                .chat
                                .run_chat_exists(user_app.store.records(), &run)
                                .await?
                        {
                            continue;
                        }
                        run["status"] = json!("queued");
                        run["error"] = json!("Recovered after interruption");
                        // Admission-lock R6: the slot first, then the run as going. A failure
                        // fails this start-up recovery, so the loop process starts again and
                        // tries again; the run stays paused meanwhile.
                        crate::send_future(crate::ports::AdmissionEffects::retake_requester_slot(
                            user_app.store.records(),
                            &run,
                        ))
                        .await?;
                        user_app.save_override(&mut run).await?;
                        continue;
                    }
                    if !matches!(status(&view), "running" | "waiting_external")
                        || (!startup && app.active.lock().await.contains_key(id))
                    {
                        continue;
                    }
                    // A `running` run is taken back only when its lease lapsed or the loop holding it
                    // is not a live member: a loop renews its runs' leases every 5 s, so a run another
                    // live loop is executing is left alone. A failed read skips it until next pass.
                    if status(&view) == "running" {
                        let lease = match user_app.store.run_lease(id).await {
                            Ok(lease) => lease,
                            Err(error) => {
                                tracing::warn!(run_id = %id, %error, "Run lease unreadable; recovery retries next pass");
                                continue;
                            }
                        };
                        if live.is_none() {
                            let except = startup.then_some(own.index);
                            match app.store.live_loop_owners(except).await {
                                Ok(mut owners) => {
                                    if !startup {
                                        owners.extend(crate::partition::member_owner());
                                    }
                                    live = Some(owners);
                                }
                                Err(error) => {
                                    tracing::warn!(%error, "Loop members unreadable; recovery retries next pass");
                                    continue;
                                }
                            }
                        }
                        if !lease_lost(&lease, now() as i64, live.as_deref().unwrap_or_default()) {
                            continue;
                        }
                    }
                    let mut run = user_app.run(id).await?;
                    if status(&run) == "waiting_external"
                        || (status(&run) == "running" && Self::pending_build_finish(&run))
                    {
                        if status(&run) == "running" {
                            run["pending"]["external_job"] = json!({"kind":"v3_build",
                    "task_id":run["pending"]["arguments"]["task_id"],
                    "expected_inputs_sha256":run["pending"]["arguments"]["expected_inputs_sha256"],
                    "submitted_at":now()});
                            run["status"] = json!("waiting_external");
                            run["error"] = Value::Null;
                            user_app.save_override(&mut run).await?;
                        }
                        // Following the job only reads its receipt, so a model that is not yet
                        // authorized (as just after a deploy restarts this loop) does not stop it;
                        // the scheduler re-checks the model before the run continues.
                        let stop = if !resume {
                            Some("startup resume disabled")
                        } else if app.shutoff().await? {
                            Some("shutoff")
                        } else {
                            None
                        };
                        if let Some(reason) = stop {
                            tracing::warn!(run_id = %id, reason, "Build-waiting run stopped at recovery");
                            run["status"] = json!("stopped");
                            run["error"] = json!("Build result awaits authorized resume");
                            user_app.save_override(&mut run).await?;
                            continue;
                        }
                        if status(&run) == "waiting_external"
                            && user_app.message_pending(&run).await.unwrap_or(false)
                            && Self::detach_build(&user_app, &mut run).await?
                        {
                            continue;
                        }
                        // A claim wait may send an edit to the broker again: polled here, under the
                        // lock, as before. A build wait uses the poll made before the lock, only
                        // when the run re-read under the lock still waits on that job; otherwise
                        // the next pass (at most one recovery interval later) polls afresh.
                        let poll = if poll_key(&run).is_none() {
                            tokio::time::timeout(
                                Duration::from_secs(3),
                                Self::build_result(&user_app, &run),
                            )
                            .await
                            .unwrap_or_else(|_| Err(anyhow!("Broker read timed out")))
                        } else {
                            match prefetched_poll(&mut polls, id, &run) {
                                Some(poll) => poll,
                                None => continue,
                            }
                        };
                        Self::follow_build(&user_app, &mut run, poll).await?;
                        continue;
                    }
                    if status(&run) != "running" {
                        continue;
                    }
                    // An unreadable answer is no refusal (#605): like an unreadable lease, it
                    // leaves the run as it is for the next pass.
                    let allowed = match user_app.run_model_grant(&run).await {
                        Ok(allowed) => allowed,
                        // Start-up resume switched off stops the run whatever its access.
                        Err(_) if !resume => false,
                        Err(error) => {
                            tracing::warn!(run_id = %id, %error, "Run access unreadable; recovery retries next pass");
                            continue;
                        }
                    };
                    if (run["pending"]["state"] == "executing"
                        && !A::is_read(run["pending"]["name"].as_str().unwrap_or("")))
                        || super::batch::executing_write::<A>(&run)
                    {
                        user_app
                            .actions
                            .interrupt_run(user_app.store.records(), &run)
                            .await?;
                        // A restart cut off a write: the agent gets a result naming the cause
                        // and asking it to check for a partial effect; the repeat guard
                        // remembers the call. No write waits for a review card.
                        match Self::restart_cause(app) {
                            Some(cause) => {
                                run["restart_interruption"] = json!({"kind":"runtime_restart","cause":cause,"recorded_at":now()});
                            }
                            None if run["restart_interruption"].is_null() => {
                                run["restart_interruption"] =
                                    json!({"kind":"unexpected_restart","recorded_at":now()});
                            }
                            None => {}
                        }
                        super::batch::settle_cut_off_writes::<A>(&mut run);
                        // The look-ups beside those writes run again; left executing, no step
                        // would start or finish them and the run would never move on.
                        super::batch::requeue_cut_off_reads::<A>(&mut run);
                        let review = false;
                        let name = run["pending"]["name"].as_str().unwrap_or("").to_owned();
                        let permitted = resume
                            && !app.shutoff().await?
                            && allowed
                            && user_app
                                .chat
                                .run_chat_exists(user_app.store.records(), &run)
                                .await?;
                        // The worker keeps the job's outcome: the run's next step asks it
                        // (W1 part B) instead of settling the call as unknown here, under the gate.
                        let resumed = permitted && super::resume::mark::<A>(&mut run);
                        if run["pending"]["state"] == "executing" && !A::is_read(&name) && !resumed
                        {
                            let retry = A::retry(&name);
                            let call_id =
                                run["pending"]["call_id"].as_str().unwrap_or("").to_owned();
                            let args = run["pending"]["arguments"].clone();
                            tools::retry_guard::record(
                                &mut run, &name, &args, &call_id, None, &retry,
                            );
                            let result = super::batch::cut_off_result(&run, &retry);
                            Self::append_tool(&mut run, &result)?;
                        }
                        run["status"] = json!("recovery");
                        run["uncertain"] = json!(true);
                        run["error"] = json!("Tool outcome is uncertain after interruption");
                        if !review {
                            run["uncertain"] = json!(false);
                            run["status"] = json!(if permitted { "queued" } else { "stopped" });
                            run["error"] = Value::Null;
                        } else if user_app
                            .actions
                            .recover_results(user_app.store.records(), &mut run)
                            .await?
                        {
                            run["uncertain"] = json!(false);
                            let permitted = resume
                                && !app.shutoff().await?
                                && user_app.run_model_authorized(&run).await
                                && user_app
                                    .chat
                                    .run_chat_exists(user_app.store.records(), &run)
                                    .await?;
                            run["status"] = json!(if permitted { "queued" } else { "stopped" });
                            run["error"] = json!(
                                "Recovered committed action result without replaying its effect"
                            );
                        }
                    } else {
                        run["status"] = json!(if !resume || app.shutoff().await? || !allowed {
                            "stopped"
                        } else {
                            "queued"
                        });
                        if run["pending"]["state"] == "executing" {
                            run["pending"]["state"] = json!("requested");
                        }
                        super::batch::requeue_cut_off_reads::<A>(&mut run);
                        // Keep a recorded failure visible while the run retries. A clean
                        // resume clears the pause note, so the restart leaves no trace.
                        if !resume {
                            run["error"] = json!(
                                "Automatic startup resume is disabled; explicit resume required"
                            );
                        } else if !run["error"]
                            .as_str()
                            .is_some_and(|e| e.starts_with("Retrying"))
                        {
                            run["error"] = Value::Null;
                        }
                        // #440: a run whose person is refused does not end here just because its
                        // lease lapsed: the same rule as the scheduler decides. A passing refusal
                        // keeps it queued until it has lasted the configured time; a lasting one
                        // stops it with its plain text. A model that is not allowed for another
                        // reason keeps the stop above; access that cannot be read, nothing.
                        if resume && !allowed && !app.shutoff().await? {
                            let access = user_app
                                .chat
                                .live_access(
                                    user_app.store.records(),
                                    run["requester_user_id"]
                                        .as_str()
                                        .unwrap_or(user_app.store.current_user_id()),
                                    run["session_id"].as_str().unwrap_or(""),
                                    run["agent_id"].as_str().unwrap_or("shared_default"),
                                )
                                .await;
                            let refusal = match access {
                                Ok(access) => access.refusal,
                                Err(error) if super::access_unreadable(&error) => {
                                    tracing::warn!(run_id = %id, %error, "Run access unreadable; recovery retries next pass");
                                    continue;
                                }
                                Err(_) => None,
                            };
                            if let Some(refusal) = refusal {
                                let expiry = app
                                    .runtime
                                    .read()
                                    .await
                                    .scheduler
                                    .refused_run_expiry_seconds;
                                match super::failure::refused_run(
                                    refusal,
                                    run["refused_since"].as_u64(),
                                    crate::now(),
                                    expiry,
                                ) {
                                    super::failure::RefusedRun::Stop(text) => {
                                        run["status"] = json!("stopped");
                                        run["error"] = json!(text);
                                    }
                                    super::failure::RefusedRun::Wait { since } => {
                                        run["status"] = json!("queued");
                                        run["refused_since"] = json!(since);
                                    }
                                }
                            }
                        }
                    }
                    user_app.save_override(&mut run).await?;
                }
                Ok::<(), anyhow::Error>(())
            };
            account_turn(&app.handles.gate, progress, needed, work).await?;
            if startup {
                Self::finish_cut_off_closings(&user_app).await;
            }
            // Detached tasks take the lock only around their writes (see the function).
            if needed {
                Self::follow_detached_builds(&user_app).await?;
            }
        }
        // With several loops, the run places of a loop that is gone (killed, still restarting)
        // go back now rather than when that loop starts again.
        // One DELETE of other processes' rows (this process only adds rows it holds itself, and
        // other loops run the same statement without this process's lock), so no lock.
        if !startup && own.loops > 1 {
            let released = match app.store.live_loop_owners(None).await {
                Ok(mut live) => {
                    live.extend(crate::partition::member_owner());
                    app.store.release_places_of_gone_loops(&live).await
                }
                Err(error) => Err(error),
            };
            if let Err(error) = released {
                tracing::warn!(%error, "Run places of gone loops not given back; next pass");
            }
        }
        // Board notes are delivered once for the installation, by loop 0.
        if own.index == 0 {
            if let Err(error) = Self::follow_board(app).await {
                tracing::warn!("Board note delivery deferred: {error:#}");
            }
        }
        if startup {
            let _ = std::fs::remove_file(app.handles.control_dir.join(restart_cause_name()));
        }
        Ok(())
    }

    /// Start-up only: a reply published just before the loop stopped can be left with its
    /// status (flag and note) pending, because the status task died with the loop and nothing
    /// else resumes it. Each such run among the account's newest completed runs gets the
    /// fallback status once it is [`CLOSING_GRACE_SECS`] old, by when a status task still
    /// running in another loop has passed its own deadline; the record-once save keeps a
    /// status that arrived first. Failures are logged; the run keeps its pending note.
    async fn finish_cut_off_closings(app: &Self) {
        let views = match app.store.recent_completed_runs(CLOSING_SCAN).await {
            Ok(views) => views,
            Err(error) => {
                tracing::warn!(%error, "Pending run statuses not checked");
                return;
            }
        };
        for view in views
            .into_iter()
            .filter(|view| view["closing_pending"] == true)
        {
            let Some(id) = view["id"].as_str().map(str::to_owned) else {
                continue;
            };
            let wait = closing_wait(view["updated_at"].as_u64().unwrap_or(0), now());
            let app = app.clone();
            tokio::spawn(async move {
                tokio::time::sleep(wait).await;
                let finished = match app.run(&id).await {
                    Ok(run) if crate::repository::closing_left_pending(&run) => {
                        Self::finish_cut_off_closing(&app, &run).await
                    }
                    Ok(_) => Ok(()),
                    Err(error) => Err(error),
                };
                if let Err(error) = finished {
                    tracing::warn!(run_id = %id, "Pending run status not finished: {error:#}");
                }
            });
        }
    }
}

/// How many of an account's newest completed runs start-up checks for a pending status: a
/// restart cuts off only the replies published just before it.
const CLOSING_SCAN: i64 = 20;
/// Age a pending status must reach before start-up records the fallback: past the status
/// task's 60 s deadline, with margin.
/// None in tests, which wait for it.
const CLOSING_GRACE_SECS: u64 = if cfg!(feature = "test-support") {
    0
} else {
    120
};

/// How long to wait before finishing a status pending since `updated_at` (seconds), at `now`.
fn closing_wait(updated_at: u64, now: u64) -> Duration {
    Duration::from_secs((updated_at + CLOSING_GRACE_SECS).saturating_sub(now))
}

/// LOOP-GATE-G2: whether recovery has anything to look at in one account, from its active runs
/// and background tasks read without the loop's lock: at start-up a paused run (a reclaimable
/// context pause) or any running or build-waiting run; on a periodic pass a build-waiting run or
/// a running run this process is not executing (`mine`); and any detached task following a
/// build. Every decision is made again under the lock; this only skips accounts with none.
pub(crate) fn recovery_needed(
    runs: &[Value],
    tasks: &[Value],
    startup: bool,
    mine: &std::collections::HashSet<String>,
) -> bool {
    let run_needs = runs.iter().any(|view| {
        let id = view["id"].as_str().unwrap_or_default();
        match status(view) {
            "paused" => startup,
            "waiting_external" => true,
            "running" => startup || !mine.contains(id),
            _ => false,
        }
    });
    run_needs
        || tasks.iter().any(|task| {
            task["detached"] == true
                && task["status"] == "running"
                && task["external_pending"].is_object()
        })
}

/// LOOP-GATE-G2: one account's turn in a recovery pass. With `needed`, take the loop's lock,
/// run `work` (the account's recovery, made entirely under the lock) and let the lock go before
/// the next account; without, leave the lock alone. Either way tell the watchdog the pass moved.
pub(crate) async fn account_turn(
    gate: &webagent_gate::Gate,
    progress: Option<&super::watchdog::Progress>,
    needed: bool,
    work: impl std::future::Future<Output = Result<()>>,
) -> Result<()> {
    if needed {
        let _guard = gate.lock().await;
        work.await?;
    }
    if let Some(progress) = progress {
        progress.at(super::watchdog::Stage::Recovery);
    }
    Ok(())
}

/// LOOP-GATE-SLOT: opening an account can wait up to `connect_wait_ms` for a free
/// account-database slot. Open it first and only then take the loop's process-wide lock
/// (`gate`), so a full pool delays this account alone, never every other run's steps (build
/// protocol C4). The caller keeps the guard for that account's work.
pub(crate) async fn open_then_lock<'g, V>(
    open: impl std::future::Future<Output = V>,
    gate: &'g webagent_gate::Gate,
) -> (V, webagent_gate::Exclusive<'g>) {
    let opened = open.await;
    (opened, gate.lock().await)
}

/// Why a finish left an open task with no job id, and the one safe next step.
/// The broker creates the job and closes the task together, so an open task with no job
/// means this finish created nothing; with no broker reply the broker was unreachable.
fn not_submitted_reason(item: &Value, no_reply: bool) -> String {
    if no_reply {
        return "The broker was unreachable or restarting and never answered this finish; \
                no job was created and nothing was built. Wait a minute, then finish again \
                with the same expected_inputs_sha256."
            .to_owned();
    }
    let attempts = item["release_attempts"].as_array().map_or(0, Vec::len);
    if attempts == 0 {
        "Nothing was built: status shows no release attempt. Finish again with the same \
         expected_inputs_sha256; no new job was created."
            .to_owned()
    } else {
        "Nothing new was built: status shows an earlier release attempt. Inspect it with \
         build_work status and job_id before deciding whether to finish again; never retry \
         an uncertain attempt."
            .to_owned()
    }
}

/// A claim wait's partial grant: requested paths it holds and paths still blocked.
fn claim_progress(row: &Value) -> String {
    let entries: Vec<&Value> = row["requested_status"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    if entries.is_empty() {
        return String::new();
    }
    let granted: Vec<&str> = entries
        .iter()
        .filter(|entry| entry["granted"] == true)
        .filter_map(|entry| entry["scope"].as_str())
        .collect();
    let blocked: Vec<String> = entries
        .iter()
        .filter(|entry| entry["granted"] != true)
        .filter_map(|entry| {
            let scope = entry["scope"].as_str()?;
            let by: Vec<&str> = entry["blocked_by"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|blocker| blocker["task"].as_str())
                .collect();
            Some(if by.is_empty() {
                scope.to_owned()
            } else {
                format!("{scope} ({})", by.join(", "))
            })
        })
        .collect();
    format!(
        " Granted: {}. Still blocked: {}.",
        if granted.is_empty() {
            "none".to_owned()
        } else {
            granted.join(", ")
        },
        if blocked.is_empty() {
            "none".to_owned()
        } else {
            blocked.join(", ")
        }
    )
}

/// A short name for a background broker job's notice row: the check kind or "Release build".
fn job_title(follow: &Value) -> String {
    let args = &follow["pending"]["arguments"];
    match args["action"].as_str() {
        Some("check") => format!("check {}", args["check"].as_str().unwrap_or(""))
            .trim()
            .to_owned(),
        Some("finish") => "release build".to_owned(),
        _ => "job".to_owned(),
    }
}

/// The ended job's result as the agent receives it. It carries the broker's `next_step` (the
/// reopen call after a failed release, the evidence the build audit still needs after an
/// audited one), the failing tests and line that the failure notice tells the agent to read,
/// and any build-lessons hints with their one-line flag reminder.
fn ended_output(
    task: Option<&str>,
    job_id: &str,
    state: &str,
    job: &Value,
    progress: Option<Value>,
) -> Value {
    let mut output = json!({"task_id":task,"job_id":job_id,"status":state,
    "phase":job["phase"],"reason":job["reason"],"log":job["log"],"synchronization":job["synchronization"],
    "stages":progress,"closeout":job["rebuild_closeout"]});
    // `failure_kind` tells the agent's next step (`next_step`) and Auto-plus counting
    // (docs/auto-plus.md) whether the agent caused the failure.
    for key in [
        "next_step",
        "failing_tests",
        "failure_line",
        "failure_kind",
        "lessons",
        "lessons_note",
    ] {
        if !job[key].is_null() {
            output[key] = job[key].clone();
        }
    }
    output
}

/// What a job's end leaves for the agent to do. A passed check never releases, so its
/// notice names the finish that would ship the same inputs; the other ending states name
/// the safe way on, so the agent need not recall it from the skill.
fn next_step(follow: &Value, output: &Value) -> Option<String> {
    // A failed release closes its task; the broker names the exact reopen call with its
    // current revision and epoch.
    if follow["pending"]["arguments"]["action"] == "finish" {
        if let Some(reopen) = output["next_step"].as_str() {
            let fix = if output["status"] == "failed" {
                "Read failing_tests and failure_line in this result (never the log tail) and \
                 fix them. "
            } else {
                ""
            };
            return Some(format!("{fix}{reopen}"));
        }
    }
    match output["status"].as_str()? {
        "completed" => passed_check_next(follow),
        // No downloaded dependencies for these inputs: no test ran, so none can be named.
        "failed" if output["failure_kind"] == "dependency" => Some(
            "The check never compiled or ran a test, and the task stays open. Follow the next \
             step in this result's reason, then rerun the same check."
                .to_owned(),
        ),
        "failed" => Some(
            "The job failed. Read failing_tests and failure_line in this result (never the log \
             tail), fix those named tests and rerun each with build_work action=check check=test \
             before the next finish. Read build_work action=status with this job_id for the task's \
             real state: a failed release closes its task, so reopen it before editing. A timeout \
             in a test you did not touch is usually load from the full suite: rerun it alone, and \
             if it passes retry the release once on the same digest without editing."
                .to_owned(),
        ),
        "uncertain" => Some(
            "A deployment effect may have happened. Reconcile it first: read build_work \
             action=status with this job_id, and do not submit finish again to recover a \
             lookup."
                .to_owned(),
        ),
        "needs_decision" => Some(
            "Preflight found drift that needs an explicit synchronization decision: call \
             build_work action=decide with sync_decision and expected_sync_digest. A decision \
             never authorises overwriting another writer."
                .to_owned(),
        ),
        // A check never deploys, and its task stays open with the edits in place.
        "cancelled" | "interrupted" if follow["pending"]["arguments"]["action"] == "check" => Some(
            "The check stopped before it finished. A check never deploys anything, and the task \
             stays open with your edits in place: run the same check again; do not reopen or \
             redo edits."
                .to_owned(),
        ),
        "cancelled" | "interrupted" => Some(
            "Read build_work action=status with this job_id to see whether anything deployed. If \
             nothing did, call action=reopen with expected_revision, expected_epoch and a new \
             request_id from status, redo your edits, and finish again."
                .to_owned(),
        ),
        _ => None,
    }
}

fn passed_check_next(follow: &Value) -> Option<String> {
    let args = &follow["pending"]["arguments"];
    if args["action"] != "check" {
        return None;
    }
    let finish = match args["expected_inputs_sha256"].as_str() {
        Some(digest) if !digest.is_empty() => format!(
            "build_work action=finish with this task's broker_id and expected_inputs_sha256 {digest}"
        ),
        _ => "build_work action=finish with this task's broker_id".to_owned(),
    };
    Some(format!(
        "The check passed but did not release, so the task stays open. To ship these inputs, call \
         {finish}; otherwise keep editing and check again. Its claims are advisory: other tasks \
         edit and release the same files in parallel, and nothing queues behind it."
    ))
}

/// Readable notice text for a job that ended without an alert line: status, reason and a
/// bounded log excerpt, never the raw receipt.
fn ended_summary(output: &Value, job_id: &str) -> String {
    let mut text = format!(
        "Job {} {}.",
        job_id.get(..8).unwrap_or(job_id),
        output["status"].as_str().unwrap_or("ended")
    );
    if let Some(reason) = output["reason"].as_str() {
        text.push_str(&format!(
            " {}",
            reason.chars().take(300).collect::<String>()
        ));
    }
    // Only asked for: nothing waits for the answers (docs/build-lessons.md "Answers").
    let to_answer = &output["lessons_to_answer"];
    let ids: Vec<&str> = to_answer["ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !ids.is_empty() {
        text.push_str(&format!(
            "\nHints to answer with lesson_answer: {}. {}",
            ids.join(", "),
            to_answer["how"].as_str().unwrap_or("")
        ));
    }
    // The broker's summary (since broker 8b8d99f) names the release commit and each stage,
    // so the agent needs no status read to report them.
    let summary = &output["summary"];
    if let Some(commit) = summary["commit"].as_str() {
        text.push_str(&format!(
            "
Commit {} (closeout {}).",
            commit.get(..8).unwrap_or(commit),
            summary["closeout"].as_str().unwrap_or("unknown")
        ));
    }
    let stages: Vec<String> = summary["stages"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|stage| {
            let reused = stage["reused_from"]
                .as_array()
                .filter(|jobs| !jobs.is_empty())
                .map(|jobs| {
                    let jobs: Vec<&str> = jobs
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|job| job.get(..8).unwrap_or(job))
                        .collect();
                    format!(", reused from {}", jobs.join(", "))
                })
                .unwrap_or_default();
            format!(
                "{} {:.0}s{reused}",
                stage["phase"].as_str().unwrap_or("?"),
                stage["seconds"].as_f64().unwrap_or(0.0)
            )
        })
        .collect();
    if !stages.is_empty() {
        text.push_str(&format!(
            "
Stages: {}.",
            stages.join("; ")
        ));
    }
    if let Some(log) = output["log"].as_str().filter(|log| !log.is_empty()) {
        // A check's closing summary (tests run, compile result) is the log's last line, so
        // quote its end: once the transcript is bounded its start is arbitrary output.
        let chars = log.chars().count();
        let mut tail: String = log.chars().skip(chars.saturating_sub(2000)).collect();
        if chars > 2000 {
            tail.insert(0, '…');
        }
        text.push_str(&format!("\n\n{tail}"));
    }
    text
}

/// Whether a broker reply leaves the call waiting on its job: an accepted finish, or a
/// check, `wait` or `decide` whose job is still queued or running. The run then waits like it does
/// for a finish, instead of the model polling the job.
pub(crate) fn awaits_broker_job(action: &Value, output: &Value) -> bool {
    match action.as_str() {
        // A repeated finish on a task whose release already ended returns that job's end (and,
        // after a failure, the reopen call): there is nothing to follow.
        Some("finish") => {
            output["status"] == "closed"
                && !matches!(
                    output["job_status"].as_str(),
                    Some("failed" | "cancelled" | "stale" | "completed" | "interrupted")
                )
        }
        Some("wait") if output["status"] == "waiting_claims" => true,
        Some("check" | "wait" | "decide") => {
            output["job_id"].is_string()
                && matches!(output["status"].as_str(), Some("queued" | "running"))
        }
        _ => false,
    }
}

/// The task a pending finish named: the legacy task_id, or a returned Broker ID, which is
/// the task's label. A finish that continued the current work names neither; its job ID,
/// recorded when the broker accepted it, is enough to follow it.
fn finish_task(run: &Value) -> Option<&str> {
    let args = &run["pending"]["arguments"];
    args["task_id"]
        .as_str()
        .or_else(|| args["broker_id"].as_str().filter(|id| *id != "new"))
}

/// The Broker chip entry for `job_id`: under the task the record already files it under,
/// else the task the pending call names. A check records which check it ran.
fn job_entry<'a>(record: &'a mut Value, run: &Value, job_id: &str, now: u64) -> &'a mut Value {
    let args = &run["pending"]["arguments"];
    let task = build_tasks::task_of(record, job_id)
        .or_else(|| finish_task(run).map(str::to_owned))
        .unwrap_or_else(|| format!("job-{}", job_id.get(..8).unwrap_or(job_id)));
    let check = args["action"] == "check";
    let kind = build_tasks::JobKind {
        kind: if check { "check" } else { "build" },
        check: check.then(|| args["check"].as_str().unwrap_or("check")),
    };
    let rid = run["id"].as_str().unwrap_or_default();
    build_tasks::job(record, &task, job_id, rid, &kind, now)
}

/// Show a task on the Broker chip once `begin` or `reserve` returns its Broker ID, named
/// from the broker summary. The chip is a view, so a failed write is only logged.
pub(super) async fn note_build_task<S: super::ports::ScopedStorage>(
    store: &S,
    run: &Value,
    action: &Value,
    output: &Value,
) {
    let context = &output["broker_context"];
    let (Some(sid), Some(task)) = (run["session_id"].as_str(), context["broker_id"].as_str())
    else {
        return;
    };
    if !matches!(action.as_str(), Some("begin" | "reserve")) {
        return;
    }
    let written = build_tasks::update(store, sid, |record| {
        build_tasks::note_task(record, task, context["summary"].as_str(), now());
        build_tasks::trim(record);
    })
    .await;
    if let Err(error) = written {
        tracing::warn!("Broker chip record not written: {error}");
    }
}

/// Show a job on the Broker chip as soon as its call starts waiting on it; the first
/// recovery poll adds its stages and task name. The chip is a view, so a failed write is
/// only logged.
pub(super) async fn note_build_job<S: super::ports::ScopedStorage>(
    store: &S,
    run: &Value,
    output: &Value,
) {
    let (Some(sid), Some(job_id)) = (run["session_id"].as_str(), output["job_id"].as_str()) else {
        return;
    };
    let written = build_tasks::update(store, sid, |record| {
        job_entry(record, run, job_id, now());
        build_tasks::trim(record);
    })
    .await;
    if let Err(error) = written {
        tracing::warn!("Broker chip record not written: {error}");
    }
}

/// Remember a Codebase Admin file edit the broker refused because its task waits for claims
/// (the newest per task, as the broker keeps only that one), so a claim wait can send it
/// again. It is kept beside the run checkpoint, never in the model input.
pub(super) fn note_queued_edit(
    run: &mut Value,
    name: &str,
    args: &Value,
    pending: &str,
    reply: &Value,
) {
    let Some(task) = args["broker_id"]
        .as_str()
        .or_else(|| args["task_id"].as_str())
    else {
        return;
    };
    if reply["status"] == "success" || reply["output"]["kind"] != "ownership_conflict" {
        return;
    }
    if !run["_queued_edits"].is_object() {
        run["_queued_edits"] = json!({});
    }
    run["_queued_edits"][task] = json!({"name":name,"arguments":args,"pending_id":pending});
}

/// Take the refused edit kept for `task`, or null when there is none.
pub(super) fn take_queued_edit(run: &mut Value, task: &Value) -> Value {
    let Some(edits) = run.get_mut("_queued_edits").and_then(Value::as_object_mut) else {
        return Value::Null;
    };
    let edit = task
        .as_str()
        .and_then(|task| edits.remove(task))
        .unwrap_or(Value::Null);
    if edits.is_empty() {
        if let Some(run) = run.as_object_mut() {
            run.remove("_queued_edits");
        }
    }
    edit
}

/// What sending a queued edit again found.
#[derive(Debug, PartialEq)]
enum Replayed {
    /// Applied now, or earlier by the same request: the broker's receipt.
    Applied(Value),
    /// Still queued behind other tasks' claims.
    Queued,
    /// The task got its claims but the edit no longer fits current source: these paths, and
    /// the broker's reason.
    NoLongerFits(Vec<String>, String),
    /// Refused for another reason, with nothing applied.
    NotApplied(String),
}

fn replayed(reply: &Value) -> Replayed {
    if reply["status"] == "success" {
        return if reply["output"]["status"] == "success" {
            Replayed::Applied(reply["output"].clone())
        } else {
            Replayed::NotApplied(format!(
                "the broker recorded the apply as {}; read its receipt before editing",
                reply["output"]["status"]
            ))
        };
    }
    if reply["output"]["kind"] == "ownership_conflict" {
        return Replayed::Queued;
    }
    let text = reply["output"]
        .as_str()
        .map_or_else(|| reply["output"].to_string(), str::to_owned);
    if let Some((_, rest)) = text.split_once("no longer fits: ") {
        let list = rest
            .split_once(". The claims stay held")
            .map_or(rest, |(list, _)| list);
        let paths = list
            .split("; ")
            .filter_map(|item| {
                item.split_once(" (")
                    .map(|(path, _)| path.trim().to_owned())
            })
            .filter(|path| !path.is_empty())
            .collect();
        return Replayed::NoLongerFits(paths, text);
    }
    Replayed::NotApplied(text)
}

/// A claim wait's result once its task holds the claims, saying what became of the edit.
fn granted(task: &str, edit: &Value, outcome: &Replayed) -> Value {
    let path = edit["arguments"]["path"].as_str().unwrap_or("the file");
    let bounded = |text: &str| text.chars().take(300).collect::<String>();
    let mut output = json!({"status":"claims_granted","broker_id":task});
    let message = match outcome {
        Replayed::Applied(receipt) => {
            output["edit"] = json!("applied");
            output["receipt"] = json!({"request_id":receipt["request_id"],"paths":receipt["paths"],
                "rebased":receipt["rebased"] == true,"base_changed_paths":receipt["base_changed_paths"],
                "workspace_inputs_sha256":receipt["workspace_inputs_sha256"]});
            let changed = receipt["base_changed_paths"]
                .as_array()
                .is_some_and(|paths| !paths.is_empty());
            let rebased = if receipt["rebased"] == true && changed {
                format!(
                    " onto current source (releases changed {} meanwhile; checks you ran before \
                     were on a different base)",
                    receipt["base_changed_paths"]
                )
            } else {
                String::new()
            };
            format!(
                "Task {task} now holds its claims and the broker applied your queued edit to \
                 {path}{rebased}. Do not apply it again. Your next edit uses \
                 expected_inputs_sha256 {}.",
                receipt["workspace_inputs_sha256"]
                    .as_str()
                    .unwrap_or("from a fresh read")
            )
        }
        Replayed::NoLongerFits(paths, text) => {
            output["edit"] = json!("conflict");
            output["conflicts"] = json!(paths);
            format!(
                "Task {task} now holds its claims, but your queued edit no longer fits current \
                 source ({}). Reread only {} and redo those edits; the task's other files are \
                 current already.",
                bounded(text),
                paths.join(", ")
            )
        }
        Replayed::NotApplied(text) => {
            output["edit"] = json!("not_applied");
            format!(
                "Task {task} now holds its claims, but your queued edit to {path} was not \
                 applied ({}){}. Reread {path} and apply it again.",
                bounded(text),
                if text.contains("stale source inputs") {
                    ": your task's later edits superseded it; use the expected_inputs_sha256 \
                     from that read"
                } else {
                    ""
                }
            )
        }
        Replayed::Queued => {
            output["edit"] = json!("not_applied");
            format!("Task {task} now holds its claims. Reread {path}, then apply your edit again.")
        }
    };
    output["message"] = json!(message);
    json!({"status":"success","output":output})
}

/// The newest running claim wait of each session's task, by start time: the one that sends
/// the task's edit.
fn newest_claim_waits(tasks: &[Value]) -> std::collections::HashMap<(String, String), String> {
    let mut newest = std::collections::HashMap::<(&str, &str), (&Value, &str)>::new();
    for task in tasks {
        let (Some(sid), Some(broker_id), Some(id)) = (
            task["session_id"].as_str(),
            task["external_pending"]["external_job"]["claims_for"].as_str(),
            task["id"].as_str(),
        ) else {
            continue;
        };
        if task["detached"] != true || task["status"] != "running" {
            continue;
        }
        let started = &task["created_at_ms"];
        let entry = newest.entry((sid, broker_id)).or_insert((started, id));
        let later = (started.as_u64(), id) > (entry.0.as_u64(), entry.1);
        if later {
            *entry = (started, id);
        }
    }
    newest
        .into_iter()
        .map(|((sid, broker_id), (_, id))| ((sid.to_owned(), broker_id.to_owned()), id.to_owned()))
        .collect()
}

/// Whether a claim wait should retry now: at once when the broker lists nothing blocking the
/// request (a busy task's own writes keep its heartbeat fresh, so waiting for a quiet minute
/// could last until the 2-hour notice), otherwise once a minute.
fn claim_retry_due(row: &Value, now: f64) -> bool {
    let unblocked = row["blocked_by"].as_array().is_some_and(Vec::is_empty);
    let beat = row["heartbeat"].as_f64().unwrap_or(0.0);
    unblocked || row["state"] == "orphaned" || now - beat >= CLAIM_RETRY_SECONDS
}

/// How long a queued claim request is followed before the agent is told it is still queued.
const CLAIM_WAIT_SECONDS: u64 = 7200;
/// How often a queued claim request is retried; well inside the broker's orphan window.
const CLAIM_RETRY_SECONDS: f64 = 60.0;

/// How long a finished release's result waits for the broker's commit and claim release.
const CLOSEOUT_WAIT_SECONDS: f64 = 120.0;

/// A build wait's job ID and finish task (see [`poll_key`]).
type PollKey = (Option<String>, Option<String>);

/// What a build poll made before the loop's lock was asked about: a build-waiting run's job ID
/// (none while only its finish's task receipt is known) and its finish's task. `None` for a
/// run that is not waiting on a build, or a claim wait (polled under the lock).
fn poll_key(run: &Value) -> Option<PollKey> {
    let job = &run["pending"]["external_job"];
    if status(run) != "waiting_external" || job["claims_for"].is_string() {
        return None;
    }
    Some((
        job["job_id"].as_str().map(str::to_owned),
        finish_task(run).map(str::to_owned),
    ))
}

/// The poll made before the lock for run `id`, when `run` (re-read under the lock) still waits
/// on the same job of the same task; a poll for anything else is dropped.
fn prefetched_poll<P>(
    polls: &mut std::collections::HashMap<String, (PollKey, P)>,
    id: &str,
    run: &Value,
) -> Option<P> {
    let (key, poll) = polls.remove(id)?;
    (poll_key(run)? == key).then_some(poll)
}

/// What one poll of an in-app build's broker job found.
enum BuildPoll {
    /// The job ended; this becomes the pending finish call's result.
    Done(Value),
    /// Still queued or running, with the broker's stage table when it has one.
    Waiting(Option<Value>),
}

/// Whether recovery may take back a `running` run: its lease (from the run index) has lapsed at
/// `now`, the same bound the save fence uses (`until < now`), or the loop process holding it is
/// not among `live_owners`. A run with no index row counts as lapsed, as every unexecuted
/// running run did before this guard.
pub(crate) fn lease_lost(lease: &RunLease, now: i64, live_owners: &[String]) -> bool {
    lease.until.is_none_or(|until| until < now)
        || lease
            .owner
            .as_ref()
            .is_none_or(|owner| !live_owners.contains(owner))
}

/// This loop's restart mark in the control directory (loop 0: `restart-cause.json`).
pub fn restart_cause_name() -> String {
    let index = crate::partition::own().unwrap_or_default().index;
    crate::partition::indexed_name("restart-cause.json", index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_release_notice_names_its_commit_and_stages() {
        let output = json!({"status":"completed","summary":{"commit":"1b867d4b0000","closeout":"complete",
            "stages":[{"phase":"frontend_tests","seconds":0.2,"reused_from":["d7830625-aaaa"]},
                      {"phase":"deploy","seconds":31.4}]}});
        let text = ended_summary(&output, "926d294e-0000");
        assert!(text.starts_with("Job 926d294e completed."), "{text}");
        assert!(
            text.contains("\nCommit 1b867d4b (closeout complete)."),
            "{text}"
        );
        assert!(
            text.contains("Stages: frontend_tests 0s, reused from d7830625; deploy 31s."),
            "{text}"
        );
    }

    #[test]
    fn a_check_notice_quotes_the_end_of_a_bounded_log() {
        let log = format!(
            "HEAD-MARKER\n{}Tests: 2 run, 2 passed, 0 failed: a, b\n",
            "noise\n".repeat(500)
        );
        let text = ended_summary(&json!({"status":"completed","log":log}), "985283cb-0000");
        assert!(
            text.contains("Tests: 2 run, 2 passed, 0 failed: a, b"),
            "{text}"
        );
        assert!(text.contains('…'), "{text}");
        assert!(!text.contains("HEAD-MARKER"), "{text}");
        let short = ended_summary(
            &json!({"status":"completed","log":"Compiled x with tests: no errors.\n"}),
            "j1",
        );
        assert!(
            short.ends_with("Compiled x with tests: no errors.\n"),
            "{short}"
        );
        assert!(!short.contains('…'), "{short}");
    }

    #[test]
    fn a_pending_status_waits_until_the_grace_passed() {
        let grace = CLOSING_GRACE_SECS;
        assert_eq!(closing_wait(1000, 1000), Duration::from_secs(grace));
        assert_eq!(closing_wait(1000, 1000 + grace + 5), Duration::ZERO);
        assert_eq!(closing_wait(0, 1000 + grace), Duration::ZERO);
    }

    #[test]
    fn recovery_takes_back_a_running_run_only_after_its_lease_lapsed_or_its_loop_died() {
        let now = 1_000;
        let live = vec!["loop-a".to_owned()];
        let lease = |until: Option<i64>, owner: Option<&str>| RunLease {
            until,
            owner: owner.map(str::to_owned),
        };
        // The owning loop is alive and renews every 5 s for 30 s: the run stays with it.
        assert!(!lease_lost(
            &lease(Some(now + 30), Some("loop-a")),
            now,
            &live
        ));
        assert!(!lease_lost(&lease(Some(now), Some("loop-a")), now, &live));
        // Lapsed (the loop task died without settling) or never indexed: take it back.
        assert!(lease_lost(
            &lease(Some(now - 1), Some("loop-a")),
            now,
            &live
        ));
        assert!(lease_lost(&lease(Some(0), Some("loop-a")), now, &live));
        assert!(lease_lost(&lease(None, None), now, &live));
        // Held by a loop that is no longer a live member: take it back without waiting.
        assert!(lease_lost(
            &lease(Some(now + 30), Some("loop-b")),
            now,
            &live
        ));
        assert!(lease_lost(&lease(Some(now + 30), None), now, &live));
        assert!(lease_lost(&lease(Some(now + 30), Some("loop-a")), now, &[]));
    }

    #[test]
    fn a_claim_wait_names_granted_and_blocked_paths() {
        let row = json!({"requested_status":[
            {"scope":"path:docs/own.md","granted":true,"blocked_by":[]},
            {"scope":"path:docs/readme.md","granted":false,
             "blocked_by":[{"task":"other-task","session":"other"}]}]});
        let text = claim_progress(&row);
        assert!(text.contains("Granted: path:docs/own.md"), "{text}");
        assert!(
            text.contains("Still blocked: path:docs/readme.md (other-task)"),
            "{text}"
        );
        assert_eq!(claim_progress(&json!({})), "");
    }

    #[test]
    fn not_submitted_says_whether_anything_was_attempted() {
        let none = not_submitted_reason(&json!({"release_attempts":[]}), false);
        assert!(none.contains("no release attempt") && none.contains("Finish again"));
        let earlier = not_submitted_reason(&json!({"release_attempts":[{"job_id":"j"}]}), false);
        assert!(earlier.contains("earlier release attempt") && earlier.contains("job_id"));
        assert!(earlier.contains("never retry an uncertain attempt"));
    }

    // Seen 12-17: a finish sent while the broker restarted got no reply; the agent was told
    // "Nothing new was built" with older attempts instead of "unreachable, finish again".
    #[test]
    fn a_finish_with_no_broker_reply_says_unreachable_and_finish_again() {
        let item = json!({"release_attempts":[{"job_id":"eb50d612"},{"job_id":"93062ab6"}]});
        let reason = not_submitted_reason(&item, true);
        assert!(reason.contains("unreachable or restarting"), "{reason}");
        assert!(reason.contains("no job was created"), "{reason}");
        assert!(
            reason.contains("finish again with the same expected_inputs_sha256"),
            "{reason}"
        );
        assert!(!reason.contains("Nothing new was built"), "{reason}");
    }

    #[test]
    fn an_ended_job_keeps_the_brokers_next_step_and_failures() {
        let job = json!({"phase":"finished","next_step":"Record evidence for s1",
                         "failing_tests":["t::a"],"failure_line":"panicked",
                         "lessons":[{"id":"cargo-lock","hint":"Update Cargo.lock","flagged":false}],
                         "lessons_note":"Wrong or misleading? Flag it."});
        let output = ended_output(Some("task-1"), "j1", "completed", &job, None);
        assert_eq!(output["next_step"], "Record evidence for s1");
        assert_eq!(output["failing_tests"], json!(["t::a"]));
        assert_eq!(output["lessons"], job["lessons"]);
        assert_eq!(output["lessons_note"], job["lessons_note"]);
        let mut output = output;
        output["lessons_to_answer"] = json!({"ids":["cargo-lock"],"how":"Say once for each."});
        assert!(ended_summary(&output, "j1")
            .contains("Hints to answer with lesson_answer: cargo-lock. Say once for each."));
        let follow = json!({"pending":{"arguments":{"action":"finish"}}});
        assert_eq!(
            next_step(&follow, &output).unwrap(),
            "Record evidence for s1"
        );
        let plain = ended_output(None, "j2", "completed", &json!({}), None);
        assert!(plain.get("next_step").is_none());
        assert!(!ended_summary(&plain, "j2").contains("Hints to answer"));
    }

    #[test]
    fn a_failed_release_notice_gives_the_brokers_reopen_call() {
        let follow = json!({"pending":{"arguments":{"action":"finish"}}});
        let output = json!({"status":"failed","next_step":"Reopen it (expected_revision 4, expected_epoch 1)"});
        let next = next_step(&follow, &output).unwrap();
        assert!(next.starts_with("Read failing_tests"));
        assert!(next.ends_with("expected_epoch 1)"));
    }

    #[test]
    fn finishes_and_unfinished_checks_wait_for_their_job() {
        let finish = json!("finish");
        let check = json!("check");
        assert!(awaits_broker_job(
            &finish,
            &json!({"status":"closed","job_id":"j"})
        ));
        assert!(!awaits_broker_job(&finish, &json!({"status":"open"})));
        assert!(!awaits_broker_job(
            &finish,
            &json!({"status":"closed","job_id":"j","job_status":"failed"})
        ));
        assert!(awaits_broker_job(
            &finish,
            &json!({"status":"closed","job_id":"j","job_status":"queued"})
        ));
        assert!(awaits_broker_job(
            &json!("wait"),
            &json!({"status":"waiting_claims"})
        ));
        assert!(!awaits_broker_job(
            &json!("wait"),
            &json!({"status":"owned"})
        ));
        assert!(awaits_broker_job(
            &check,
            &json!({"status":"queued","job_id":"j"})
        ));
        assert!(awaits_broker_job(
            &check,
            &json!({"status":"running","job_id":"j"})
        ));
        assert!(!awaits_broker_job(
            &check,
            &json!({"status":"completed","job_id":"j"})
        ));
        assert!(!awaits_broker_job(&check, &json!({"status":"queued"})));
        let wait = json!("wait");
        assert!(awaits_broker_job(
            &wait,
            &json!({"status":"running","job_id":"j"})
        ));
        assert!(!awaits_broker_job(
            &wait,
            &json!({"status":"failed","job_id":"j"})
        ));
        assert!(!awaits_broker_job(
            &json!("status"),
            &json!({"status":"queued","job_id":"j"})
        ));
        // A paused release answered with decide proceed resumes as a queued job to follow.
        let decide = json!("decide");
        assert!(awaits_broker_job(
            &decide,
            &json!({"status":"queued","job_id":"j"})
        ));
        assert!(!awaits_broker_job(
            &decide,
            &json!({"status":"cancelled","job_id":"j"})
        ));
        assert!(!awaits_broker_job(
            &decide,
            &json!({"status":"needs_synchronization"})
        ));
    }

    #[test]
    fn a_claim_wait_retries_at_once_when_nothing_blocks_a_busy_task() {
        let busy = json!({"state":"owned","heartbeat":1000.0,"blocked_by":[]});
        assert!(claim_retry_due(&busy, 1010.0));
        let blocked = json!({"state":"owned","heartbeat":1000.0,"blocked_by":[{"task":"other"}]});
        assert!(!claim_retry_due(&blocked, 1010.0));
        assert!(claim_retry_due(&blocked, 1061.0));
        // An older broker without blocked_by keeps the once-a-minute retry.
        assert!(!claim_retry_due(
            &json!({"state":"waiting","heartbeat":1000.0}),
            1010.0
        ));
    }

    #[test]
    fn a_refused_edit_is_kept_per_task_for_its_claim_wait_and_taken_once() {
        let conflict = json!({"status":"failed","output":{"kind":"ownership_conflict",
            "queued_patch":{"request_id":"broker-1","paths":["docs/a.md"]}}});
        let args = json!({"broker_id":"task-one","path":"docs/a.md","old_text":"a","new_text":"b"});
        let mut run = json!({"id":"r"});
        // Applied edits and other refusals keep nothing.
        note_queued_edit(
            &mut run,
            "file_edit",
            &args,
            "p0",
            &json!({"status":"success","output":{}}),
        );
        note_queued_edit(
            &mut run,
            "file_edit",
            &args,
            "p0",
            &json!({"status":"failed","output":"stale task inputs"}),
        );
        assert!(run["_queued_edits"].is_null());
        note_queued_edit(
            &mut run,
            "file_edit",
            &json!({"path":"docs/a.md"}),
            "p0",
            &conflict,
        );
        assert!(
            run["_queued_edits"].is_null(),
            "an edit without a task is not kept"
        );
        note_queued_edit(&mut run, "file_edit", &args, "p1", &conflict);
        // A later refused edit of the same task replaces it, as the broker's stored patch does.
        note_queued_edit(&mut run, "file_write", &args, "p2", &conflict);
        let other = json!({"task_id":"task-two","path":"b.md","content":"x"});
        note_queued_edit(&mut run, "file_write", &other, "p3", &conflict);
        let edit = take_queued_edit(&mut run, &json!("task-one"));
        assert_eq!(
            edit,
            json!({"name":"file_write","arguments":args,"pending_id":"p2"})
        );
        assert!(take_queued_edit(&mut run, &json!("task-one")).is_null());
        assert_eq!(
            take_queued_edit(&mut run, &json!("task-two"))["pending_id"],
            "p3"
        );
        assert!(
            run.get("_queued_edits").is_none(),
            "nothing left beside the run"
        );
        assert!(take_queued_edit(&mut run, &Value::Null).is_null());
    }

    #[test]
    fn a_sent_again_edit_reads_as_applied_queued_no_longer_fitting_or_not_applied() {
        let receipt = json!({"status":"success","request_id":"broker-1","paths":["docs/a.md"],
            "rebased":true,"base_changed_paths":["docs/a.md"],"workspace_inputs_sha256":"d1"});
        let applied = replayed(&json!({"status":"success","output":receipt}));
        assert_eq!(applied, Replayed::Applied(receipt.clone()));
        let uncertain = json!({"status":"success","output":{"status":"uncertain"}});
        assert!(
            matches!(replayed(&uncertain), Replayed::NotApplied(text) if text.contains("uncertain"))
        );
        let queued =
            json!({"status":"failed","output":{"kind":"ownership_conflict"},"next":"wait"});
        assert_eq!(replayed(&queued), Replayed::Queued);
        let refusal = "Queued task refreshed to current source; the patch no longer fits: \
            docs/a.md (changed in or next to the patched lines); src/b.rs (deleted or renamed \
            upstream). The claims stay held: reread these files and apply a corrected patch";
        let Replayed::NoLongerFits(paths, text) =
            replayed(&json!({"status":"failed","output":refusal}))
        else {
            panic!("a refusal naming paths is a conflict");
        };
        assert_eq!(paths, ["docs/a.md", "src/b.rs"]);
        assert_eq!(text, refusal);
        let stale = json!({"status":"failed","output":"stale task inputs; current is x"});
        assert_eq!(
            replayed(&stale),
            Replayed::NotApplied("stale task inputs; current is x".into())
        );

        let edit = json!({"name":"file_edit","arguments":{"path":"docs/a.md"}});
        let result = granted("task-one", &edit, &applied);
        let output = &result["output"];
        assert_eq!(output["status"], "claims_granted");
        assert_eq!(output["edit"], "applied");
        assert_eq!(output["receipt"]["workspace_inputs_sha256"], "d1");
        let message = output["message"].as_str().unwrap();
        assert!(message.contains("applied your queued edit to docs/a.md onto current source"));
        assert!(message.contains("Do not apply it again") && message.contains("d1"));
        // The base moved but none of the task's files changed: nothing to say about it.
        let quiet = json!({"status":"success","rebased":true,"base_changed_paths":[],
            "workspace_inputs_sha256":"d1"});
        let result = granted("task-one", &edit, &Replayed::Applied(quiet));
        assert!(!result["output"]["message"]
            .as_str()
            .unwrap()
            .contains("onto current source"));
        let result = granted(
            "task-one",
            &edit,
            &replayed(&json!({"status":"failed","output":refusal})),
        );
        assert_eq!(result["output"]["edit"], "conflict");
        assert_eq!(
            result["output"]["conflicts"],
            json!(["docs/a.md", "src/b.rs"])
        );
        assert!(result["output"]["message"]
            .as_str()
            .unwrap()
            .contains("Reread only docs/a.md, src/b.rs"));
        let result = granted("task-one", &edit, &replayed(&stale));
        assert_eq!(result["output"]["edit"], "not_applied");
        assert!(result["output"]["message"]
            .as_str()
            .unwrap()
            .contains("Reread docs/a.md and apply it again"));
    }

    #[test]
    fn only_the_newest_running_wait_of_a_task_sends_its_edit() {
        let wait = |id: &str, sid: &str, task: &str, at: u64, status: &str| {
            json!({"id":id,"session_id":sid,"detached":true,"status":status,"created_at_ms":at,
                "external_pending":{"external_job":{"claims_for":task}}})
        };
        let tasks = [
            wait("old", "s1", "task-one", 10, "running"),
            wait("new", "s1", "task-one", 20, "running"),
            wait("done", "s1", "task-one", 30, "completed"),
            wait("other-task", "s1", "task-two", 5, "running"),
            wait("other-chat", "s2", "task-one", 1, "running"),
            json!({"id":"build","session_id":"s1","detached":true,"status":"running",
                "external_pending":{"external_job":{"job_id":"j"}}}),
        ];
        let newest = newest_claim_waits(&tasks);
        let key = |sid: &str, task: &str| (sid.to_owned(), task.to_owned());
        assert_eq!(newest[&key("s1", "task-one")], "new");
        assert_eq!(newest[&key("s1", "task-two")], "other-task");
        assert_eq!(newest[&key("s2", "task-one")], "other-chat");
        assert_eq!(newest.len(), 3);
    }

    #[test]
    fn a_finish_names_its_task_by_task_id_or_broker_id() {
        let named = |args: Value| json!({"pending":{"arguments":args}});
        let run = named(json!({"task_id":"t-1"}));
        assert_eq!(finish_task(&run), Some("t-1"));
        let run = named(json!({"broker_id":"broker-abc"}));
        assert_eq!(finish_task(&run), Some("broker-abc"));
        assert_eq!(finish_task(&named(json!({"broker_id":"new"}))), None);
        assert_eq!(finish_task(&named(json!({}))), None);
    }

    /// A dependency failure the broker reports reaches the agent's result, so its next step
    /// says no test ran instead of asking it to fix failing tests (live since Auto-plus A).
    #[test]
    fn a_dependency_failure_reaches_the_agent_and_its_next_step() {
        let job = json!({"failure_kind":"dependency","reason":"no vendored crates"});
        let output = ended_output(Some("t"), "j", "failed", &job, None);
        assert_eq!(output["failure_kind"], "dependency");
        let follow = json!({"pending":{"arguments":{"action":"check","check":"test"}}});
        let next = next_step(&follow, &output).unwrap();
        assert!(next.contains("never compiled") && !next.contains("failing_tests"));
        let plain = ended_output(Some("t"), "j", "failed", &json!({}), None);
        assert!(plain.get("failure_kind").is_none());
    }

    #[test]
    fn a_passed_check_names_the_finish_that_would_release_it() {
        let follow = json!({"pending":{"arguments":{"action":"check",
            "check":"ui_test","expected_inputs_sha256":"abc123"}}});
        let next = next_step(&follow, &json!({"status":"completed"})).unwrap();
        assert!(next.contains("did not release"));
        assert!(next.contains("expected_inputs_sha256 abc123"));
        assert!(next_step(&follow, &json!({"status":"stale"})).is_none());
        let failed = next_step(&follow, &json!({"status":"failed"})).unwrap();
        assert!(failed.contains("failing_tests") && failed.contains("check=test"));
        let missed = json!({"status":"failed","failure_kind":"dependency"});
        let next = next_step(&follow, &missed).unwrap();
        assert!(next.contains("this result's reason") && !next.contains("failing_tests"));
        for (state, word) in [
            ("uncertain", "Reconcile"),
            ("needs_decision", "decide"),
            ("cancelled", "run the same check again"),
            ("interrupted", "run the same check again"),
        ] {
            let text = next_step(&follow, &json!({"status":state})).unwrap();
            assert!(text.contains(word), "{state}: {text}");
        }
        // A stopped release keeps its reopen advice.
        let release = json!({"pending":{"arguments":{"action":"finish"}}});
        for state in ["cancelled", "interrupted"] {
            let text = next_step(&release, &json!({"status":state})).unwrap();
            assert!(text.contains("action=reopen"), "{state}: {text}");
        }
        let finish = json!({"pending":{"arguments":{"action":"finish",
            "expected_inputs_sha256":"abc123"}}});
        assert!(next_step(&finish, &json!({"status":"completed"})).is_none());
        let no_digest = json!({"pending":{"arguments":{"action":"check"}}});
        let next = next_step(&no_digest, &json!({"status":"completed"})).unwrap();
        assert!(next.contains("action=finish"));
        assert!(!next.contains("expected_inputs_sha256"));
    }

    /// LOOP-GATE-SLOT: while one account waits for an account-database slot (a private queue
    /// with its only slot held), the loop's lock stays free for other runs' steps; the lock is
    /// taken only once the slot comes, and the account then works under it. No timing decides
    /// the result: the slot is handed over explicitly and the lock is probed with `try_lock`.
    #[tokio::test]
    async fn a_full_account_pool_does_not_hold_the_loop_lock() {
        let gate = std::sync::Arc::new(webagent_gate::Gate::new());
        let slots = webagent_storage::pool::SlotQueue::new(1);
        let held = slots.try_take().expect("the only slot");
        let (started, opening) = tokio::sync::oneshot::channel();
        let (opened, got_lock) = tokio::sync::oneshot::channel();
        let (finish, done) = tokio::sync::oneshot::channel::<()>();
        let account = {
            let (gate, slots) = (gate.clone(), slots.clone());
            tokio::spawn(async move {
                let open = async {
                    let _ = started.send(());
                    // A deadline far away: only the explicit hand-over below ends the wait.
                    let far = tokio::time::Instant::now() + Duration::from_secs(3600);
                    slots.take(far, || async { false }).await
                };
                let (slot, _guard) = open_then_lock(open, &gate).await;
                let _ = opened.send(slot.is_ok());
                let _ = done.await;
            })
        };
        opening.await.unwrap();
        // Let the account task reach its wait in the slot queue.
        while slots.waiting() == 0 {
            tokio::task::yield_now().await;
        }
        // Another run's step takes the loop's lock at once, and again, while the account waits.
        for _ in 0..3 {
            let step = gate
                .try_lock()
                .expect("the lock is free during the slot wait");
            drop(step);
            tokio::task::yield_now().await;
        }
        // The slot is released: the account gets it, then the lock, and holds it for its work.
        drop(held);
        assert!(got_lock.await.unwrap(), "the account got its slot");
        assert!(gate.try_lock().is_err(), "the account works under the lock");
        finish.send(()).unwrap();
        account.await.unwrap();
        assert!(
            gate.try_lock().is_ok(),
            "the lock is given back after the account"
        );
    }

    /// LOOP-GATE-G2: accounts are locked only when recovery has something to look at.
    #[test]
    fn recovery_locks_only_accounts_with_runs_to_take_back() {
        let mine: std::collections::HashSet<String> = ["r1".to_owned()].into_iter().collect();
        let run = |id: &str, status: &str| json!({"id": id, "status": status});
        let none: Vec<Value> = Vec::new();
        // Periodic pass: this process's own running run, queued and approval-waiting runs: skip.
        assert!(!recovery_needed(
            &[
                run("r1", "running"),
                run("r2", "queued"),
                run("r3", "waiting_approval")
            ],
            &none,
            false,
            &mine
        ));
        // A running run this process does not execute (lease may have lapsed): look.
        assert!(recovery_needed(
            &[run("r4", "running")],
            &none,
            false,
            &mine
        ));
        // A build-waiting run: look, on every pass.
        assert!(recovery_needed(
            &[run("r1", "waiting_external")],
            &none,
            false,
            &mine
        ));
        // A paused run only at start-up.
        assert!(!recovery_needed(
            &[run("r5", "paused")],
            &none,
            false,
            &mine
        ));
        assert!(recovery_needed(&[run("r5", "paused")], &none, true, &mine));
        // At start-up every running run is looked at, whatever `mine` says.
        assert!(recovery_needed(&[run("r1", "running")], &none, true, &mine));
        // A detached task following a build: look; a finished or plain task: skip.
        let following = json!({"detached": true, "status": "running", "external_pending": {}});
        assert!(recovery_needed(&none, &[following], false, &mine));
        let finished = json!({"detached": true, "status": "completed", "external_pending": {}});
        let plain = json!({"detached": false, "status": "running", "external_pending": {}});
        assert!(!recovery_needed(&none, &[finished, plain], false, &mine));
    }

    /// LOOP-GATE-G2: a pass over many accounts while run steps keep asking for the lock
    /// completes, lets a waiting run step in between every two locked accounts, and reports
    /// progress once per account. Deterministic: one thread, tokio's first-come lock, and an
    /// order log instead of timing.
    #[tokio::test]
    async fn a_recovery_pass_yields_the_lock_between_accounts() {
        let gate = std::sync::Arc::new(webagent_gate::Gate::new());
        let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let progress = super::super::watchdog::Progress::new();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        // A busy run step: always waiting for the lock again as soon as it let it go.
        let steps = {
            let (gate, order, stop) = (gate.clone(), order.clone(), stop.clone());
            tokio::spawn(async move {
                while !stop.load(std::sync::atomic::Ordering::Acquire) {
                    let _step = gate.lock().await;
                    order.lock().unwrap().push("step".into());
                    tokio::task::yield_now().await;
                }
            })
        };
        tokio::task::yield_now().await;
        let before = progress.reports();
        let accounts = 40;
        for account in 0..accounts {
            // Every fourth account has something to take back; the others are skipped unlocked.
            let needed = account % 4 == 0;
            let order = order.clone();
            account_turn(&gate, Some(&progress), needed, async move {
                order.lock().unwrap().push(format!("account {account}"));
                tokio::task::yield_now().await;
                Ok(())
            })
            .await
            .unwrap();
        }
        stop.store(true, std::sync::atomic::Ordering::Release);
        steps.await.unwrap();
        assert_eq!(
            progress.reports() - before,
            accounts,
            "progress after every account"
        );
        let order = order.lock().unwrap().clone();
        let locked: Vec<usize> = order
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.starts_with("account"))
            .map(|(index, _)| index)
            .collect();
        assert_eq!(
            locked.len(),
            10,
            "only the accounts with work took the lock"
        );
        for pair in locked.windows(2) {
            assert!(
                order[pair[0] + 1..pair[1]]
                    .iter()
                    .any(|entry| entry == "step"),
                "a run step ran between two locked accounts: {:?}",
                &order[pair[0]..=pair[1]]
            );
        }
    }

    /// LOOP-GATE-G2: an account skipped because its running run was this process's own is
    /// looked at on the next pass once that changes (the run's task ended without settling it,
    /// or its lease lapsed), and a run that turns build-waiting after the read likewise: each
    /// pass reads afresh, so a change after one pass's read is seen by the next.
    #[test]
    fn a_run_that_becomes_recoverable_after_the_read_is_seen_by_the_next_pass() {
        let run = |id: &str, status: &str| json!({"id": id, "status": status});
        let none: Vec<Value> = Vec::new();
        let mut mine: std::collections::HashSet<String> = ["r1".to_owned()].into_iter().collect();
        // Pass 1 reads: r1 runs here; nothing to take back.
        assert!(!recovery_needed(
            &[run("r1", "running")],
            &none,
            false,
            &mine
        ));
        // Meanwhile r1's task ends without settling the run (or another loop's lease lapses).
        mine.remove("r1");
        assert!(recovery_needed(
            &[run("r1", "running")],
            &none,
            false,
            &mine
        ));
        // A queued run that turns build-waiting between two reads.
        assert!(!recovery_needed(
            &[run("r2", "queued")],
            &none,
            false,
            &mine
        ));
        assert!(recovery_needed(
            &[run("r2", "waiting_external")],
            &none,
            false,
            &mine
        ));
    }

    #[test]
    fn a_passed_check_says_its_claims_are_advisory_and_never_queue_others() {
        let kept = "keeps src, Cargo.toml and Cargo.lock claimed";
        let advisory = "nothing queues behind it";
        let follow = |check: &str| {
            serde_json::json!({"pending":{"arguments":{"action":"check","check":check,
                "expected_inputs_sha256":"ab"}}})
        };
        let rust = passed_check_next(&follow("test")).unwrap();
        assert!(!rust.contains(kept), "{rust}");
        assert!(rust.contains(advisory), "{rust}");
        assert!(rust.contains("expected_inputs_sha256 ab"), "{rust}");
        let ui = passed_check_next(&follow("ui_test")).unwrap();
        assert!(!ui.contains(kept), "{ui}");
        assert!(ui.contains(advisory), "{ui}");
    }

    /// A build poll made before the loop's lock is used only while the run re-read under the
    /// lock still waits on the same job of the same task; any change drops it.
    #[test]
    fn a_prefetched_build_poll_is_used_only_for_the_same_job_and_task() {
        let waiting = |job: Option<&str>, task: &str| {
            json!({"status":"waiting_external","pending":{"arguments":{"task_id":task},
                "external_job":{"kind":"v3_build","job_id":job}}})
        };
        let prefetch = |run: &Value| {
            let mut polls = std::collections::HashMap::new();
            polls.insert("r1".to_owned(), (poll_key(run).unwrap(), "poll"));
            polls
        };
        let before = waiting(Some("j1"), "t1");
        assert_eq!(
            prefetched_poll(&mut prefetch(&before), "r1", &before),
            Some("poll")
        );
        // Another job, another task, no longer waiting, or another run: dropped.
        for after in [
            waiting(Some("j2"), "t1"),
            waiting(Some("j1"), "t2"),
            waiting(None, "t1"),
            json!({"status":"queued","pending":before["pending"].clone()}),
        ] {
            assert_eq!(
                prefetched_poll(&mut prefetch(&before), "r1", &after),
                None,
                "{after}"
            );
        }
        assert_eq!(prefetched_poll(&mut prefetch(&before), "r2", &before), None);
        // A claim wait is never prefetched: it is polled under the lock.
        let mut claim = before.clone();
        claim["pending"]["external_job"]["claims_for"] = json!("t1");
        assert_eq!(poll_key(&claim), None);
    }
}
