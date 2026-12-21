//! Session resource shutdown and the administrator check, below the root package (root split
//! T3.1). The run-stopping functions that save runs stay in the root until the diagnostics
//! save hook (`ObservedRunSave`) leaves it.
use axum::http::StatusCode;
use serde_json::{json, Value};
use webagent_accounts_host::AccountsStore;
use webagent_app_state::App;
use webagent_host_core::ApiError;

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
        return Err(invalid("Invalid session identifier"));
    }
    if app.store.get(&webagent_host_core::key("session", sid)).await?.is_none() {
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
