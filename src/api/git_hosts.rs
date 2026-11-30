//! Access-grant routes for the GitHub (and later GitLab) abilities: the Abilities page's
//! list, the chat access panel's decision, and removal. Grants are configuration, never
//! secrets, and live in the caller's own database plane.
use crate::*;
use axum::Extension;
use serde::Deserialize;
use serde_json::{json, Value};
use webagent_git_hosts as rules;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dismiss {
    session: String,
    request_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Create {
    session: String,
    request_id: String,
    expected_revision: u64,
    scope_kind: String,
    #[serde(default)]
    repos: Vec<String>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    branches: Vec<String>,
    access: String,
    #[serde(default)]
    allow: rules::Allow,
    /// `this` (the panel's agent) or `all`.
    #[serde(default)]
    agents: Option<String>,
    /// 0 (never), 1, 7 or 30.
    #[serde(default)]
    expires_days: Option<u64>,
    #[serde(default)]
    note: Option<String>,
}

fn caller(identity: &Value) -> std::result::Result<String, ApiError> {
    identity["_user_id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| bad("Caller required"))
}

fn panel_key(session: &str) -> String {
    format!("core_ui:{session}")
}

fn valid_session(session: &str) -> bool {
    Uuid::parse_str(session).is_ok()
}

fn valid_request(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// The caller's own grants and credential metadata (never tokens).
pub async fn read(State(app): State<App>, Extension(identity): Extension<Value>) -> Api {
    let actor = caller(&identity)?;
    let store = app.store.for_user(&actor).await?;
    let view = crate::git_hosts::access_view(&store)
        .await
        .map_err(|error| bad(&format!("Access grants unavailable: {error}")))?;
    Ok(Json(view))
}

/// The chat panel's Grant decision: validate the open panel, resolve repository IDs,
/// merge the user's chosen reach, and clear the panel for every device.
pub async fn create(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<Create>,
) -> Api {
    let actor = caller(&identity)?;
    if !valid_session(&body.session) || !valid_request(&body.request_id) {
        return Err(bad("Invalid access form"));
    }
    let store = app.store.for_user(&actor).await?;
    let key = panel_key(&body.session);
    let saved = store.module_state(&key).await?;
    let state = &saved["state"];
    if state["destination"] != "access_grant"
        || state["actor_id"] != actor.as_str()
        || state["request_id"] != body.request_id.as_str()
        || state["mode"] != "request"
    {
        return Err(conflict("Access request changed or was already decided"));
    }
    if state["grants_revision"].as_u64().unwrap_or(0) != body.expected_revision {
        return Err(conflict("Access list changed; reopen the access request"));
    }
    let credential = state["credential"]
        .as_str()
        .filter(|name| rules::valid_credential(name))
        .ok_or_else(|| bad("Access request has no credential"))?
        .to_owned();
    let provider = state["provider"]
        .as_str()
        .filter(|provider| rules::valid_provider(provider))
        .ok_or_else(|| bad("Access request has no provider"))?
        .to_owned();
    if provider != "github" {
        return Err(bad("That provider is not available yet"));
    }
    let reason = state["reason"].as_str().unwrap_or_default();
    let proposal = rules::proposal(
        &body.scope_kind,
        &body.repos,
        body.repo.as_deref(),
        &body.branches,
        &body.access,
        reason,
    )
    .map_err(|message| bad(message))?;
    let scope = resolve_scope(&store, &credential, proposal.scope).await?;
    let account = match state["account"].as_str().filter(|login| !login.is_empty()) {
        Some(login) => login.to_owned(),
        None => crate::git_hosts::account_login(&store, &credential)
            .await
            .map_err(|error| bad(&format!("GitHub account unavailable: {error}")))?,
    };
    let agents = match body.agents.as_deref() {
        Some("all") | None => vec!["*".to_owned()],
        Some("this") => vec![state["agent_id"]
            .as_str()
            .filter(|agent| !agent.is_empty())
            .unwrap_or("*")
            .to_owned()],
        Some(other) => return Err(bad(&format!("agents must be this or all, not {other}"))),
    };
    let expires_at = match body.expires_days.unwrap_or(0) {
        0 => None,
        days @ (1 | 7 | 30) => Some(webagent_host_core::now() + days * 86_400),
        _ => return Err(bad("expires_days is 0 (never), 1, 7 or 30")),
    };
    let note = body
        .note
        .as_deref()
        .unwrap_or_default()
        .chars()
        .take(120)
        .collect::<String>();
    let grant = rules::Grant {
        grant_id: rules::grant_id(&json!([actor, body.request_id])),
        provider,
        credential,
        origin: rules::GITHUB_ORIGIN.to_owned(),
        account,
        scope,
        access: proposal.access,
        allow: body.allow,
        agents,
        created_by: format!("user:{actor}"),
        created_at: webagent_host_core::now(),
        expires_at,
        note,
    };
    let grants = crate::git_hosts::load_grants(&store)
        .await
        .map_err(|error| bad(&format!("Access grants unavailable: {error}")))?;
    let next = if grants.iter().any(|held| held.grant_id == grant.grant_id) {
        grants
    } else {
        let mut next = grants;
        next.push(grant.clone());
        next
    };
    crate::git_hosts::save_grants(&store, body.expected_revision, &next)
        .await
        .map_err(|error| conflict(&format!("{error}")))?;
    clear_panel(&app, &store, &key, &body.request_id).await?;
    Ok(Json(json!({
        "granted": true,
        "grant": {
            "grant_id": grant.grant_id,
            "provider": grant.provider,
            "credential": grant.credential,
            "account": grant.account,
            "reach": rules::scope_words(&grant.scope),
            "access": grant.access,
            "allow": grant.allow,
            "agents": grant.agents,
            "expires_at": grant.expires_at,
        },
    })))
}

async fn resolve_scope(
    store: &webagent_host_core::StoreCore,
    credential: &str,
    scope: rules::Scope,
) -> std::result::Result<rules::Scope, ApiError> {
    Ok(match scope {
        rules::Scope::Account => rules::Scope::Account,
        rules::Scope::Repos { repos } => {
            let names: Vec<String> = repos.iter().map(|repo| repo.name.clone()).collect();
            let resolved = crate::git_hosts::resolve_repos(store, credential, &names)
                .await
                .map_err(|error| bad(&format!("GitHub repository lookup failed: {error}")))?;
            rules::Scope::Repos { repos: resolved }
        }
        rules::Scope::Branch { repo, branches } => {
            let names = vec![repo.name];
            let mut resolved = crate::git_hosts::resolve_repos(store, credential, &names)
                .await
                .map_err(|error| bad(&format!("GitHub repository lookup failed: {error}")))?;
            let repo = resolved
                .pop()
                .ok_or_else(|| bad("GitHub repository not found"))?;
            rules::Scope::Branch { repo, branches }
        }
    })
}

/// The panel's Cancel button: clear the open form for every device.
pub async fn dismiss(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<Dismiss>,
) -> Api {
    let actor = caller(&identity)?;
    if !valid_session(&body.session) || !valid_request(&body.request_id) {
        return Err(bad("Invalid access form"));
    }
    let store = app.store.for_user(&actor).await?;
    let key = panel_key(&body.session);
    let saved = store.module_state(&key).await?;
    let state = &saved["state"];
    if state["destination"] != "access_grant"
        || state["actor_id"] != actor.as_str()
        || state["request_id"] != body.request_id.as_str()
    {
        return Err(conflict("Access request already closed"));
    }
    clear_panel(&app, &store, &key, &body.request_id).await?;
    Ok(Json(json!({"dismissed": true})))
}

async fn clear_panel(
    app: &App,
    store: &webagent_host_core::StoreCore,
    key: &str,
    request_id: &str,
) -> std::result::Result<(), ApiError> {
    let _guard = app.gate.lock().await;
    let mut saved = store
        .module_state(key)
        .await
        .map_err(|error| bad(&format!("Access request unavailable: {error}")))?;
    if saved["state"]["request_id"] != request_id {
        return Err(conflict("Access request changed; reload the conversation"));
    }
    saved["state"] = json!({});
    store
        .module_cas(key, saved["revision"].as_u64().unwrap_or(0), &saved)
        .await
        .map_err(|_| conflict("Access request changed; reload the conversation"))?;
    Ok(())
}

/// Remove one of the caller's grants; the next call needs a new grant.
pub async fn remove(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Api {
    let actor = caller(&identity)?;
    if !rules::valid_grant_id(&id) {
        return Err(bad("Invalid grant id"));
    }
    let store = app.store.for_user(&actor).await?;
    let grants = crate::git_hosts::load_grants(&store)
        .await
        .map_err(|error| bad(&format!("Access grants unavailable: {error}")))?;
    if !grants.iter().any(|grant| grant.grant_id == id) {
        return Err(ApiError(StatusCode::NOT_FOUND, "No such grant".into()));
    }
    let next: Vec<rules::Grant> = grants
        .into_iter()
        .filter(|grant| grant.grant_id != id)
        .collect();
    let revision = crate::git_hosts::grants_revision(&store)
        .await
        .map_err(|error| bad(&format!("Access grants unavailable: {error}")))?;
    crate::git_hosts::save_grants(&store, revision, &next)
        .await
        .map_err(|error| conflict(&format!("{error}")))?;
    Ok(Json(json!({"removed": true, "grant_id": id})))
}
