//! Run control below the root package: stopping runs when access changes, session resource
//! shutdown and the administrator check (root split T3.1, T3.2).
use axum::http::StatusCode;
use serde_json::{json, Value};
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts_host::AccountsStore;
use webagent_app_state::App;
use webagent_host_core::ApiError;
use webagent_native_catalog::tool_execution::NativeActions;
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
            app.store.accounts_repository().logout(token).await?;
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
/// changed"; a stop that only withdraws approvals says so instead of blaming access.
pub async fn stop_runs(
    caller: &App,
    agent_filter: Option<&str>,
    statuses: &[&str],
    cause: &str,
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
        if !statuses.contains(&run["status"].as_str().unwrap_or("failed")) {
            continue;
        }
        if let Some(token) = caller.active.lock().await.get(id) {
            token.cancel();
        }
        // Low-risk parallel writes settle as outcome unknown; only high-risk ones need review.
        if run["uncertain"] == true
            || (run["pending"]["state"] == "executing"
                && !webagent_native_catalog::is_read(run["pending"]["name"].as_str().unwrap_or(""))
                && run["pending"]["external_job"]["kind"] != "v3_build")
            || (webagent_engine::runtime::batch::executing_write::<NativeActions>(&run)
                && webagent_engine::runtime::batch::mark_uncertain_writes::<NativeActions>(
                    &mut run,
                ))
        {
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

/// Called while holding App.gate after an access mutation.
pub async fn stop_user_runs(
    app: &App,
    user_id: &str,
    agent_filter: Option<&str>,
    cause: &str,
) -> Result<(), ApiError> {
    stop_runs_now(app, user_id, agent_filter, cause, false).await
}

/// Every status of a run that still has work.
const IN_FLIGHT: &[&str] = &["queued", "running", "waiting_approval", "waiting_external"];

/// Stop `user_id`'s work on the agent(s) and close their session resources. With
/// `in_flight` (a connection or credential change, whose call may be using it) running work
/// stops too; without it (an access change) a running run finishes the call it is in and its
/// next model call or tool call re-reads the access and is refused.
pub async fn stop_runs_now(
    app: &App,
    user_id: &str,
    agent_filter: Option<&str>,
    cause: &str,
    in_flight: bool,
) -> Result<(), ApiError> {
    let mut caller = app.clone();
    caller.store = app.store.for_user(user_id).await?;
    let statuses: &[&str] = if in_flight {
        IN_FLIGHT
    } else {
        &["queued", "waiting_approval", "waiting_external"]
    };
    stop_runs(&caller, agent_filter, statuses, cause).await?;
    close_sessions(&caller, agent_filter, || std::future::ready(false)).await
}

/// Stop `user_id`'s work on `agent_id`, in flight too, for a caller that does NOT hold App.gate:
/// the gate is taken only while the runs are marked, never while a chat's resources close, which
/// can wait seconds for the host or the tool worker (#644). `allowed_again` is asked before the
/// runs and before each chat, so work started after the agent was switched on again goes on.
pub async fn stop_agent_runs_of<F, Fut>(
    app: &App,
    user_id: &str,
    agent_id: &str,
    cause: &str,
    allowed_again: F,
) -> Result<(), ApiError>
where
    F: Fn() -> Fut + Send + Sync,
    Fut: std::future::Future<Output = bool> + Send,
{
    let mut caller = app.clone();
    caller.store = app.store.for_user(user_id).await?;
    {
        let _guard = app.gate.lock().await;
        if allowed_again().await {
            return Ok(());
        }
        stop_runs(&caller, Some(agent_id), IN_FLIGHT, cause).await?;
    }
    close_sessions(&caller, Some(agent_id), allowed_again).await
}

/// Close the resources of `caller`'s sessions (of `agent_filter` only, when given), until
/// `allowed_again` says that their work may go on.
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

/// Called while holding App.gate after a change of the agent's connections.
pub async fn stop_agent_runs(app: &App, agent_id: &str, cause: &str) -> Result<(), ApiError> {
    let mut closure_error = None;
    for user_id in app.store.all_user_ids().await? {
        if let Err(error) = stop_runs_now(app, &user_id, Some(agent_id), cause, true).await {
            closure_error = Some(error);
        }
    }
    if let Some(error) = closure_error {
        return Err(error);
    }
    Ok(())
}

pub async fn stop_tier_runs(app: &App, tier_id: &str) -> Result<(), ApiError> {
    let cause = format!("account tier \"{tier_id}\" changed");
    let policy = app.store.read_access_policy()?;
    let order = webagent_access::account_ladder::order(&policy)?;
    let index = order
        .iter()
        .position(|id| id == tier_id)
        .ok_or_else(|| invalid("Tier not found"))?;
    let mut error = None;
    for tier in &order[index..] {
        for user in app.store.access_repository().tier_user_ids(tier).await? {
            if let Err(failure) = stop_user_runs(app, &user, None, &cause).await {
                error = Some(failure);
            }
        }
    }
    if let Some(error) = error {
        return Err(error);
    }
    Ok(())
}
