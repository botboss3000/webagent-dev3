//! Run control below the root package: stopping runs when access changes, session resource
//! shutdown and the administrator check (root split T3.1, T3.2).
use axum::http::StatusCode;
use serde_json::{json, Value};
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_accounts_host::AccountsStore;
use webagent_app_state::App;
use webagent_host_core::ApiError;
use webagent_native_catalog::tool_execution::NativeActions;
use webagent_store_host::background_tasks::BackgroundTaskStoreExt;
use webagent_store_host::store::StoreExt;

fn invalid(message: &str) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, message.into())
}

pub async fn administrator(app: &App, identity: &Value) -> Result<(), ApiError> {
    // Widgets and agent browsers never carry administrator power (AUTH-9, BROWSER-4).
    if webagent_access::identity::CredentialKind::restricted_document(identity) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Administrator access required".into(),
        ));
    }
    let id = identity["_user_id"].as_str().unwrap_or("");
    let account = app
        .store
        .account_by_id(id)
        .await?
        .ok_or_else(|| ApiError(StatusCode::UNAUTHORIZED, "Sign in required".into()))?;
    webagent_access::require_administrator(&account).map_err(|_| {
        ApiError(
            StatusCode::FORBIDDEN,
            "Administrator access required".into(),
        )
    })?;
    Ok(())
}

/// Close the caller-owned session's persistent resources after a durable restriction.
pub async fn stop_session_runs(app: &App, sid: &str) -> Result<(), ApiError> {
    stop_session_resources(app, sid, false).await
}

/// As `stop_session_runs`; with `keep_builds` (the user's session stop) an admitted broker
/// job keeps its build authority and runs to its end. The lease watcher still revokes it
/// if access, policy or mode change, and new build requests need fresh authority.
pub async fn stop_session_resources(
    app: &App,
    sid: &str,
    keep_builds: bool,
) -> Result<(), ApiError> {
    if uuid::Uuid::parse_str(sid).is_err() {
        return Err(invalid(
            "Invalid session identifier: a session ID is a UUID",
        ));
    }
    if app
        .store
        .get(&webagent_host_core::key("session", sid))
        .await?
        .is_none()
    {
        return Err(ApiError(StatusCode::NOT_FOUND, "Session not found".into()));
    }
    let host = app.store.get(&format!("administrator_host:{sid}")).await?;
    let browser = app
        .store
        .get(&format!("administrator_browser:{sid}"))
        .await?;
    let mut failed = false;
    if let Some(job) = host.as_ref().filter(|_| !keep_builds) {
        let trusted = json!({"user_id":app.store.current_user_id(),"session_id":sid,
            "lease_until":webagent_host_core::now()+30,"access_fingerprint":job["access_fingerprint"],
            "revoke_reason":"revoked: session access restricted"});
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            webagent_engine::tools::transport::execute_host_trusted(
                "administrator_host_revoke",
                &json!({}),
                sid,
                &app.build_socket,
                Some(trusted),
                tokio_util::sync::CancellationToken::new(),
            ),
        )
        .await;
        failed |= !matches!(result,Ok(Ok(ref value)) if value["status"]=="success");
        if matches!(result,Ok(Ok(ref value)) if value["status"]=="success") {
            app.store
                .delete(&format!("administrator_host:{sid}"))
                .await?;
        }
    }
    if let Some(browser) = browser.as_ref() {
        if let Some(token) = browser["cookie"].as_str() {
            GroupAccounts::of_cookie(&app.store, token)
                .await?
                .repository()
                .logout(token)
                .await?;
        }
        app.store
            .delete(&format!("administrator_browser:{sid}"))
            .await?;
    }
    // Missing worker plus no authorization has no runnable persistent resources.
    // A live socket or known authorization must acknowledge bounded shutdown.
    if app.tool_socket.exists() || host.is_some() || browser.is_some() {
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            webagent_engine::tools::transport::execute_trusted(
                "run_stop",
                &json!({}),
                sid,
                &app.tool_socket,
                None,
                tokio_util::sync::CancellationToken::new(),
            ),
        )
        .await;
        failed |= !matches!(result,Ok(Ok(ref value)) if value["status"]=="success");
    }
    app.store
        .event(
            sid,
            if failed {
                "run_stop_failed"
            } else {
                "run_stopped"
            },
            &json!({"reason":"session_access_changed"}),
        )
        .await?;
    if failed {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Session restriction saved; persistent resource shutdown could not be confirmed".into(),
        ));
    }
    Ok(())
}

/// Delete a deleted chat session's private browser folder and its workspace; best effort,
/// since the session is already gone. The startup sweep removes browser folders left
/// behind, not workspaces.
pub async fn purge_browser_folder(app: &App, sid: &str) {
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        webagent_engine::tools::transport::execute_trusted(
            "administrator_browser_purge",
            &json!({}),
            sid,
            &app.tool_socket,
            None,
            tokio_util::sync::CancellationToken::new(),
        ),
    )
    .await;
    if !matches!(result, Ok(Ok(ref value)) if value["status"] == "success") {
        tracing::warn!("Browser folder purge deferred to the next startup sweep");
    }
}

/// At startup, delete browser folders and workspaces whose chat session no longer exists
/// in any user's store. Retries while the worker starts; skips the sweep if any store cannot be listed.
pub async fn sweep_browser_folders(app: App) {
    let mut keep = Vec::new();
    let Ok(users) = app.store.all_user_ids().await else {
        return;
    };
    for user in users {
        let Ok(store) = app.store.for_user(&user).await else {
            return;
        };
        let Ok(sessions) = store.list("session:").await else {
            return;
        };
        keep.extend(
            sessions
                .iter()
                .filter(|session| session["status"] != "deleted")
                .filter_map(|session| session["id"].as_str().map(str::to_owned)),
        );
    }
    for _ in 0..30 {
        let result = webagent_engine::tools::transport::execute_trusted(
            "administrator_browser_sweep",
            &json!({"keep":keep}),
            "00000000-0000-0000-0000-000000000000",
            &app.tool_socket,
            None,
            tokio_util::sync::CancellationToken::new(),
        )
        .await;
        if let Some(value) = result.ok().filter(|value| value["status"] == "success") {
            tracing::info!(removed = %value["output"]["removed"],
                workspaces = %value["output"]["workspaces_removed"], "Browser folder and workspace sweep");
            return;
        }
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
    }
}

/// Stop `caller`'s active runs in `statuses` (for `agent_filter` only, when given). An
/// in-flight or uncertain write goes to recovery instead, so its effect can be reconciled.
/// `cause` names the change in the run's message, for example "this agent's tool permissions
/// changed"; a stop that only withdraws approvals says so instead of blaming access. A run
/// started after `changed_at` was admitted under the change and goes on.
pub async fn stop_runs(
    caller: &App,
    agent_filter: Option<&str>,
    statuses: &[&str],
    cause: &str,
    changed_at: u64,
) -> Result<(), ApiError> {
    let approvals_only = statuses == ["waiting_approval"];
    // No window: old stopped or paused runs cannot hide a live run from an access change.
    for view in caller.store.runs_with_status(statuses).await? {
        let id = view["id"].as_str().unwrap_or("");
        let mut run = caller.run(id).await?;
        let agent_id = run["agent_id"].as_str().unwrap_or("shared_default");
        if agent_filter.is_some_and(|filter| filter != agent_id) {
            continue;
        }
        if !statuses.contains(&run["status"].as_str().unwrap_or("failed"))
            || started_after(&run, changed_at)
        {
            continue;
        }
        if let Some(token) = caller.active.lock().await.get(id) {
            token.cancel();
        }
        if needs_review(&mut run) {
            run["status"] = json!("recovery");
            run["uncertain"] = json!(true);
            // Access revocation preserves reconciliation for every in-flight write.
            webagent_engine::runtime::batch::mark_uncertain_writes::<NativeActions>(&mut run);
            run["error"] = json!(format!(
                "Access changed ({cause}) during an uncertain tool effect; review required"
            ));
        } else if approvals_only {
            run["status"] = json!("stopped");
            run["error"] = json!(format!(
                "Approval withdrawn: {cause} while it was waiting; send a message to continue"
            ));
        } else {
            run["status"] = json!("stopped");
            run["error"] = json!(format!(
                "Access changed: {cause}; review permissions before resuming"
            ));
        }
        caller.save_override(&mut run).await?;
    }
    Ok(())
}

/// Whether stopping `run` now leaves a write whose outcome nobody knows. Low-risk parallel
/// writes settle as outcome unknown here; only high-risk ones need review.
fn needs_review(run: &mut Value) -> bool {
    run["uncertain"] == true
        || (run["pending"]["state"] == "executing"
            && !webagent_native_catalog::is_read(run["pending"]["name"].as_str().unwrap_or(""))
            && run["pending"]["external_job"]["kind"] != "v3_build")
        || (webagent_engine::runtime::batch::executing_write::<NativeActions>(run)
            && webagent_engine::runtime::batch::mark_uncertain_writes::<NativeActions>(run))
}

/// End background task `task`. With `keep_builds` a running broker job keeps running: its chip
/// keeps updating but it no longer wakes the agent. Returns whether it was only made quiet.
pub fn stop_task(task: &mut Value, keep_builds: bool) -> bool {
    let quiet = keep_builds && task["detached"] == true && task["external_pending"].is_object();
    if quiet {
        task["quiet"] = json!(true);
    } else {
        task["status"] = json!("cancelled");
    }
    quiet
}

/// Every status of a run that is not over. A stopped or paused run counts: the person could
/// resume it.
pub const UNFINISHED: &[&str] = &[
    "queued",
    "running",
    "waiting_approval",
    "waiting_gate",
    "waiting_external",
    "paused",
    "stopped",
];

/// Cancel every unfinished run that outside agents started through `connections`, in all chats
/// of `caller`'s account, and what those runs left going in the background. The person's own
/// runs and the chats stay. A write in progress goes to recovery and is never repeated.
/// `cause` is the run's message. Takes App.gate itself: the caller must not hold it.
pub async fn stop_connection_runs(
    caller: &App,
    connections: &[String],
    cause: &str,
) -> Result<(), ApiError> {
    if connections.is_empty() {
        return Ok(());
    }
    let ours = |run: &Value| {
        run["outside"]["connection_id"]
            .as_str()
            .is_some_and(|id| connections.iter().any(|connection| connection == id))
    };
    let _guard = caller.gate.lock().await;
    for view in caller.store.runs_with_status(UNFINISHED).await? {
        let id = view["id"].as_str().unwrap_or("");
        let mut run = caller.run(id).await?;
        if !ours(&run) || !UNFINISHED.contains(&run["status"].as_str().unwrap_or("failed")) {
            continue;
        }
        if let Some(token) = caller.active.lock().await.get(id) {
            token.cancel();
        }
        if needs_review(&mut run) {
            run["status"] = json!("recovery");
            run["uncertain"] = json!(true);
            webagent_engine::runtime::batch::mark_uncertain_writes::<NativeActions>(&mut run);
        } else {
            run["status"] = json!("cancelled");
        }
        run["component_pause"] = Value::Null;
        run["error"] = json!(cause);
        // As the person's own cancel: a background result does not start this work again.
        run["stopped_by"] = json!("user");
        caller.save_override(&mut run).await?;
    }
    for mut task in caller.store.background_scan(None).await? {
        if !matches!(task["status"].as_str(), Some("queued" | "running")) {
            continue;
        }
        let run = caller
            .run_fields(task["run_id"].as_str().unwrap_or(""))
            .await;
        if !run.is_ok_and(|run| ours(&run)) {
            continue;
        }
        let revision = task["revision"].as_u64().unwrap_or(0);
        stop_task(&mut task, true);
        // A lost race means the task already moved on; its executor rechecks authority.
        caller.store.background_cas(&task, Some(revision)).await?;
    }
    Ok(())
}

/// Withdraw `user_id`'s work after an access change. The caller has saved that change and no
/// longer holds App.gate (#644): from the save on, only what the change still allows is admitted.
pub async fn stop_user_runs(
    app: &App,
    user_id: &str,
    agent_filter: Option<&str>,
    cause: &str,
) -> Result<(), ApiError> {
    let (now, never) = (webagent_host_core::now(), || std::future::ready(false));
    stop_runs_now(app, user_id, agent_filter, cause, false, now, never).await
}

/// [`stop_user_runs`] for every account in `users`; one failure does not spare the others.
/// Work an account starts meanwhile was admitted under the saved change and goes on.
pub async fn stop_users_runs(app: &App, users: &[String], cause: &str) -> Result<(), ApiError> {
    let changed_at = webagent_host_core::now();
    let mut result = Ok(());
    for user in users {
        let never = || std::future::ready(false);
        if let Err(error) = stop_runs_now(app, user, None, cause, false, changed_at, never).await {
            result = Err(error);
        }
    }
    result
}

/// Whether the run was created after `changed_at` (whole seconds; a tie counts as before, so
/// work from before a withdrawal is never spared).
fn started_after(run: &Value, changed_at: u64) -> bool {
    run["created_at"].as_u64().is_some_and(|at| at > changed_at)
}

/// Every status of a run that still has work.
const IN_FLIGHT: &[&str] = &["queued", "running", "waiting_approval", "waiting_external"];

/// Stop `user_id`'s work on the agent(s) and close their session resources. With
/// `in_flight` (a connection or credential change, whose call may be using it) running work
/// stops too; without it (an access change) a running run finishes the call it is in and its
/// next model call or tool call re-reads the access and is refused.
///
/// Takes App.gate itself, only while the runs are marked and never while a chat's resources
/// close, which can wait seconds for the host or the tool worker: the caller must not hold it.
/// `allowed_again` is asked before the runs and before each chat, so work started after the
/// change was taken back goes on; so does work started after `changed_at`, the time of the save.
pub async fn stop_runs_now<F, Fut>(
    app: &App,
    user_id: &str,
    agent_filter: Option<&str>,
    cause: &str,
    in_flight: bool,
    changed_at: u64,
    allowed_again: F,
) -> Result<(), ApiError>
where
    F: Fn() -> Fut + Send + Sync,
    Fut: std::future::Future<Output = bool> + Send,
{
    let mut caller = app.clone();
    caller.store = app.store.for_user(user_id).await?;
    let statuses: &[&str] = if in_flight {
        IN_FLIGHT
    } else {
        &["queued", "waiting_approval", "waiting_external"]
    };
    let marked = {
        let _guard = app.gate.lock().await;
        if allowed_again().await {
            return Ok(());
        }
        stop_runs(&caller, agent_filter, statuses, cause, changed_at).await
    };
    // A run that could not be marked does not keep the chats' resources open.
    let closed = close_sessions(&caller, agent_filter, allowed_again).await;
    marked.and(closed)
}

/// Close the resources of `caller`'s sessions (of `agent_filter` only, when given), until
/// `allowed_again` says that their work may go on. Terminals, sign-ins and host
/// jobs may date from before the change, so they close even in a chat with newer work.
async fn close_sessions<F, Fut>(
    caller: &App,
    agent_filter: Option<&str>,
    allowed_again: F,
) -> Result<(), ApiError>
where
    F: Fn() -> Fut + Send + Sync,
    Fut: std::future::Future<Output = bool> + Send,
{
    let mut closure_error = None;
    for session in caller.store.list("session:").await? {
        let agent = session["agent_id"].as_str().unwrap_or("shared_default");
        if agent_filter.is_some_and(|filter| filter != agent) {
            continue;
        }
        if let Some(sid) = session["id"]
            .as_str()
            .filter(|sid| uuid::Uuid::parse_str(sid).is_ok())
        {
            if allowed_again().await {
                break;
            }
            if let Err(error) = stop_session_runs(caller, sid).await {
                closure_error = Some(error);
            }
        }
    }
    if let Some(error) = closure_error {
        return Err(error);
    }
    Ok(())
}

/// Stop everyone's work on the agent after a saved change of its connections; the caller no
/// longer holds App.gate (see [`stop_runs_now`]).
pub async fn stop_agent_runs(app: &App, agent_id: &str, cause: &str) -> Result<(), ApiError> {
    let changed_at = webagent_host_core::now();
    let mut closure_error = None;
    for user_id in app.store.all_user_ids().await? {
        let never = || std::future::ready(false);
        if let Err(error) = stop_runs_now(
            app,
            &user_id,
            Some(agent_id),
            cause,
            true,
            changed_at,
            never,
        )
        .await
        {
            closure_error = Some(error);
        }
    }
    if let Some(error) = closure_error {
        return Err(error);
    }
    Ok(())
}

/// Stop the work of the accounts on this tier or a higher one after a saved change of it; the
/// caller no longer holds App.gate.
pub async fn stop_tier_runs(app: &App, tier_id: &str) -> Result<(), ApiError> {
    let cause = format!("account tier \"{tier_id}\" changed");
    let policy = app.store.read_access_policy()?;
    let order = webagent_access::account_ladder::order(&policy)?;
    let index = order
        .iter()
        .position(|id| id == tier_id)
        .ok_or_else(|| invalid("Tier not found"))?;
    let mut users = Vec::new();
    for tier in &order[index..] {
        users.extend(app.store.access_repository().tier_user_ids(tier).await?);
    }
    stop_users_runs(app, &users, &cause).await
}
