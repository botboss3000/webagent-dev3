//! Access-grant routes for the GitHub (and later GitLab) abilities: the Abilities page's
//! list, the chat access panel's decision, and removal. Grants are configuration, never
//! secrets, and live in the caller's own database plane.
use crate::store::StoreRootExt;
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
    let origin = match state["origin"].as_str() {
        Some(origin) => origin.to_owned(),
        None => crate::git_hosts::credential_origin(&store, &credential)
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| {
                rules::provider_origin(&provider)
                    .unwrap_or(rules::GITHUB_ORIGIN)
                    .to_owned()
            }),
    };
    let scope = resolve_scope(&store, &provider, &credential, proposal.scope).await?;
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
        origin: origin.to_owned(),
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
    provider: &str,
    credential: &str,
    scope: rules::Scope,
) -> std::result::Result<rules::Scope, ApiError> {
    let label = if provider == "gitlab" {
        "GitLab"
    } else {
        "GitHub"
    };
    let names = |scope: &rules::Scope| -> Vec<String> {
        match scope {
            rules::Scope::Repos { repos } => repos.iter().map(|repo| repo.name.clone()).collect(),
            rules::Scope::Branch { repo, .. } => vec![repo.name.clone()],
            rules::Scope::Account => Vec::new(),
        }
    };
    let requested = names(&scope);
    let resolve = |names: Vec<String>| async move {
        if provider == "gitlab" {
            crate::git_hosts::resolve_gl_repos(store, credential, &names).await
        } else {
            crate::git_hosts::resolve_repos(store, credential, &names).await
        }
    };
    Ok(match scope {
        rules::Scope::Account => rules::Scope::Account,
        rules::Scope::Repos { .. } => {
            let resolved = resolve(requested)
                .await
                .map_err(|error| bad(&format!("{label} repository lookup failed: {error}")))?;
            rules::Scope::Repos { repos: resolved }
        }
        rules::Scope::Branch { branches, .. } => {
            let mut resolved = resolve(requested)
                .await
                .map_err(|error| bad(&format!("{label} repository lookup failed: {error}")))?;
            let repo = resolved.pop().ok_or_else(|| bad("Repository not found"))?;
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessRequest {
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    credential: Option<String>,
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
    #[serde(default)]
    agents: Option<String>,
    #[serde(default)]
    expires_days: Option<u64>,
    #[serde(default)]
    note: Option<String>,
    /// The agent whose abilities page made the request, for "only this agent".
    #[serde(default)]
    agent_id: Option<String>,
}

/// The Abilities page's own Add access form: the signed-in user is the decision, so there
/// is no panel nonce to check.
pub async fn create_page(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<AccessRequest>,
) -> Api {
    let actor = caller(&identity)?;
    let store = app.store.for_user(&actor).await?;
    let credential = body
        .credential
        .as_deref()
        .map(str::trim)
        .filter(|name| rules::valid_credential(name))
        .ok_or_else(|| bad("Choose a saved credential"))?
        .to_owned();
    let provider = match body
        .provider
        .as_deref()
        .filter(|value| rules::valid_provider(value))
    {
        Some(provider) => provider.to_owned(),
        None => crate::git_hosts::credential_provider(&store, &credential)
            .await
            .ok()
            .flatten()
            .filter(|provider| rules::valid_provider(provider))
            .unwrap_or_else(|| "github".to_owned()),
    };
    let origin = match crate::git_hosts::credential_origin(&store, &credential)
        .await
        .ok()
        .flatten()
    {
        Some(origin) => origin,
        None => rules::provider_origin(&provider)
            .unwrap_or(rules::GITHUB_ORIGIN)
            .to_owned(),
    };
    let grants = crate::git_hosts::load_grants(&store)
        .await
        .map_err(|error| bad(&format!("Access grants unavailable: {error}")))?;
    let grant = build_grant(
        &store,
        &provider,
        &origin,
        &credential,
        &body,
        None,
        &grants,
        &actor,
    )
    .await?;
    let mut next = grants;
    next.push(grant.clone());
    let revision = crate::git_hosts::grants_revision(&store)
        .await
        .map_err(|error| bad(&format!("Access grants unavailable: {error}")))?;
    crate::git_hosts::save_grants(&store, revision, &next)
        .await
        .map_err(|error| conflict(&format!("{error}")))?;
    Ok(Json(json!({"grant": grant_row(&grant)})))
}

/// Edit one of the caller's grants from the Abilities page.
pub async fn update(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<AccessRequest>,
) -> Api {
    let actor = caller(&identity)?;
    if !rules::valid_grant_id(&id) {
        return Err(bad("Invalid grant id"));
    }
    let store = app.store.for_user(&actor).await?;
    let grants = crate::git_hosts::load_grants(&store)
        .await
        .map_err(|error| bad(&format!("Access grants unavailable: {error}")))?;
    let Some(existing) = grants.iter().find(|grant| grant.grant_id == id).cloned() else {
        return Err(ApiError(StatusCode::NOT_FOUND, "No such grant".into()));
    };
    let grant = build_grant(
        &store,
        &existing.provider,
        &existing.origin,
        &existing.credential,
        &body,
        Some(&existing),
        &grants,
        &actor,
    )
    .await?;
    let mut next = grants;
    if let Some(row) = next.iter_mut().find(|grant| grant.grant_id == id) {
        *row = grant.clone();
    }
    let revision = crate::git_hosts::grants_revision(&store)
        .await
        .map_err(|error| bad(&format!("Access grants unavailable: {error}")))?;
    crate::git_hosts::save_grants(&store, revision, &next)
        .await
        .map_err(|error| conflict(&format!("{error}")))?;
    Ok(Json(json!({"grant": grant_row(&grant)})))
}

#[allow(clippy::too_many_arguments)]
async fn build_grant(
    store: &webagent_host_core::StoreCore,
    provider: &str,
    origin: &str,
    credential: &str,
    body: &AccessRequest,
    existing: Option<&rules::Grant>,
    grants: &[rules::Grant],
    actor: &str,
) -> std::result::Result<rules::Grant, ApiError> {
    let reason = if existing.is_some() {
        "Edited from the Abilities page"
    } else {
        "Granted from the Abilities page"
    };
    let proposal = rules::proposal(
        &body.scope_kind,
        &body.repos,
        body.repo.as_deref(),
        &body.branches,
        &body.access,
        reason,
    )
    .map_err(bad)?;
    let scope = resolve_scope(store, provider, credential, proposal.scope).await?;
    let account = match existing.map(|grant| grant.account.clone()) {
        Some(account) if !account.is_empty() => account,
        _ if provider == "gitlab" => crate::git_hosts::gl_account_login(store, credential)
            .await
            .map_err(|error| bad(&format!("GitLab account unavailable: {error}")))?,
        _ => crate::git_hosts::account_login(store, credential)
            .await
            .map_err(|error| bad(&format!("GitHub account unavailable: {error}")))?,
    };
    let agent_id = body.agent_id.as_deref().filter(|agent| valid_agent(agent));
    let agents = match body.agents.as_deref() {
        Some("all") => vec!["*".to_owned()],
        Some("this") => vec![agent_id
            .map(str::to_owned)
            .or_else(|| {
                existing.and_then(|grant| {
                    grant
                        .agents
                        .iter()
                        .find(|agent| agent.as_str() != "*")
                        .cloned()
                })
            })
            .ok_or_else(|| bad("Choose which agent the access is for"))?],
        Some(other) => return Err(bad(&format!("agents must be this or all, not {other}"))),
        None => existing
            .map(|grant| grant.agents.clone())
            .unwrap_or_else(|| vec!["*".to_owned()]),
    };
    let expires_at = match body.expires_days {
        None => existing.and_then(|grant| grant.expires_at),
        Some(0) => None,
        Some(days @ (1 | 7 | 30)) => Some(webagent_host_core::now() + days * 86_400),
        Some(_) => return Err(bad("expires_days is 0 (never), 1, 7 or 30")),
    };
    let note = body
        .note
        .as_deref()
        .unwrap_or_default()
        .chars()
        .take(120)
        .collect::<String>();
    let created_at = existing.map_or_else(webagent_host_core::now, |grant| grant.created_at);
    let mut grant = rules::Grant {
        grant_id: existing
            .map(|grant| grant.grant_id.clone())
            .unwrap_or_default(),
        provider: provider.to_owned(),
        credential: credential.to_owned(),
        origin: origin.to_owned(),
        account,
        scope,
        access: proposal.access,
        allow: body.allow,
        agents,
        created_by: existing
            .map(|grant| grant.created_by.clone())
            .unwrap_or_else(|| format!("user:{actor}")),
        created_at,
        expires_at,
        note,
    };
    if grant.grant_id.is_empty() {
        let mut seed = json!([actor, credential, body.scope_kind, now_millis()]);
        for attempt in 0..8 {
            let id = rules::grant_id(&seed);
            if !grants.iter().any(|held| held.grant_id == id) {
                grant.grant_id = id;
                break;
            }
            seed["attempt"] = json!(attempt);
        }
        if grant.grant_id.is_empty() {
            return Err(conflict("Could not allocate a grant id; retry"));
        }
    }
    Ok(grant)
}

fn valid_agent(agent: &str) -> bool {
    !agent.is_empty()
        && agent.len() <= 128
        && agent
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}

fn grant_row(grant: &rules::Grant) -> Value {
    json!({
        "grant_id": grant.grant_id,
        "provider": grant.provider,
        "credential": grant.credential,
        "account": grant.account,
        "reach": rules::scope_words(&grant.scope),
        "scope": grant.scope,
        "access": grant.access,
        "allow": grant.allow,
        "agents": grant.agents,
        "created_at": grant.created_at,
        "expires_at": grant.expires_at,
        "status": if rules::is_active(grant, webagent_host_core::now()) { "ok" } else { "expired" },
    })
}

/// Check one saved token now and refresh its metadata for the page's card.
pub async fn check_token(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Api {
    let actor = caller(&identity)?;
    if !rules::valid_credential(&name) {
        return Err(bad("Invalid credential name"));
    }
    let store = app.store.for_user(&actor).await?;
    let provider = crate::git_hosts::credential_provider(&store, &name)
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| "github".to_owned());
    let meta = if provider == "gitlab" {
        crate::git_hosts::gl_check_credential(&store, &name).await
    } else {
        crate::git_hosts::check_credential(&store, &name).await
    }
    .map_err(|error| bad(&format!("Token check failed: {error}")))?;
    Ok(Json(json!({"metadata": meta})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenForm {
    value: String,
    #[serde(default)]
    provider: Option<String>,
}

/// Replace the user's GitHub token from the Abilities page. The signed-in user is the
/// author; the value goes straight into their vault and is never returned or logged.
pub async fn save_token(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    axum::extract::Path(name): axum::extract::Path<String>,
    Json(form): Json<TokenForm>,
) -> Api {
    let actor = caller(&identity)?;
    if !rules::valid_credential(&name) {
        return Err(bad("Invalid credential name"));
    }
    if form.value.is_empty() || form.value.len() > 8192 || form.value.contains('\0') {
        return Err(bad("Paste the token value"));
    }
    let provider = form
        .provider
        .as_deref()
        .filter(|provider| rules::valid_provider(provider))
        .unwrap_or("github");
    let origin = rules::provider_origin(provider).unwrap_or(rules::GITHUB_ORIGIN);
    let store = app.store.for_user(&actor).await?;
    let key = format!("core_vault:{name}");
    let prior = store.get(&key).await?.unwrap_or(Value::Null);
    if prior.is_null()
        && store
            .count("core_vault:")
            .await
            .map_err(|error| bad(&format!("Vault unavailable: {error}")))?
            >= 100
    {
        return Err(bad("The vault holds too many credentials"));
    }
    let revision = prior["revision"]
        .as_u64()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| bad("Credential revision exhausted"))?;
    // A replaced token keeps the owner of the agent it was first saved through (PERSONAL-REACH),
    // so its grants keep working there; one first saved here has none.
    let record = json!({
        "name": name,
        "revision": revision,
        "origin": origin,
        "value": form.value,
        "owner": prior["owner"],
    });
    store
        .put(&key, &record)
        .await
        .map_err(|error| bad(&format!("Credential not saved: {error}")))?;
    Ok(Json(json!({
        "saved": true,
        "name": name,
        "revision": revision,
        "secret_returned": false,
    })))
}
