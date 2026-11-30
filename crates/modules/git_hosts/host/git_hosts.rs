//! Root adapter for the GitHub ability: the caller's vault token, requests only to
//! `api.github.com`, access grants and repository reads.
//!
//! Rules (grant shapes, scope checks, branch patterns, redaction, proposal validation) live
//! in `webagent_git_hosts` and are tested without a GitHub account. This file compiles into
//! the main binary and never places the token in a result, an error or a log.

use anyhow::{anyhow, bail, Result};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio_util::sync::CancellationToken;
use webagent_git_hosts as rules;
use webagent_host_core::StoreCore;
use webagent_native_tools::{Call, NativeHost};

/// Tools this adapter runs; each has its folder under the ability.
pub const TOOLS: &[&str] = rules::TOOLS;

/// Argument types of this family's tools, checked against their tool.json by the crate test.
pub const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] = &[
    webagent_abilities::argument_type!("gh_access", AccessArgs),
    webagent_abilities::argument_type!("gh_access_write", AccessWriteArgs),
    webagent_abilities::argument_type!("gh_repos_read", ReposReadArgs),
];

const USER_AGENT: &str = "WebAgent-v3/1.0 (+https://webagent.live)";
/// The largest response body read from GitHub.
const MAX_BODY: usize = 8 * 1024 * 1024;
/// The default credential name and the one the ability asks the user to save.
pub(crate) const DEFAULT_CREDENTIAL: &str = "github";
/// The grants document, in the caller's own database plane.
pub(crate) const GRANTS: &str = "git_hosts:grants";
/// Where `connect` stores the token's metadata (never the value).
fn credential_key(name: &str) -> String {
    format!("git_hosts:credential:{name}")
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccessArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccessWriteArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    scope_kind: Option<String>,
    #[serde(default)]
    repos: Option<Vec<String>>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    branches: Option<Vec<String>>,
    #[serde(default)]
    access: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    grant_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReposReadArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default, rename = "ref")]
    reference: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    pattern: Option<String>,
    #[serde(default)]
    limit: Option<u64>,
    #[serde(default)]
    max_bytes: Option<u64>,
}

/// Whether this adapter runs `name`.
#[must_use]
pub fn owns(name: &str) -> bool {
    TOOLS.contains(&name)
}

/// Run one GitHub tool under fresh run authority at `call`'s position.
pub async fn execute(
    host: &dyn NativeHost,
    call: Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let run = host.authorize(call, name, args, &cancel).await?;
    match name {
        "gh_access" => access_tool(host, &run, args).await,
        "gh_access_write" => access_write_tool(host, call, &run, args, cancel).await,
        "gh_repos_read" => repos_read_tool(host, &run, args).await,
        _ => Err(anyhow!("Unknown GitHub tool")),
    }
}

async fn access_tool(host: &dyn NativeHost, run: &Value, args: &Value) -> Result<Value> {
    let q: AccessArgs = webagent_abilities::tool_arguments::read("gh_access", args)?;
    let store = host.store();
    match q.action.as_str() {
        "connect" => connect(host, q.credential.as_deref()).await,
        "list" => list_access(store, run["agent_id"].as_str().unwrap_or_default()).await,
        other => bail!("action must be connect or list, not {other}"),
    }
}

async fn access_write_tool(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let q: AccessWriteArgs = webagent_abilities::tool_arguments::read("gh_access_write", args)?;
    match q.action.as_str() {
        "request" => {
            let scope_kind = q
                .scope_kind
                .as_deref()
                .ok_or_else(|| anyhow!("missing_argument: scope_kind is required for request"))?;
            let access = q
                .access
                .as_deref()
                .ok_or_else(|| anyhow!("missing_argument: access is required for request"))?;
            let reason = q
                .reason
                .as_deref()
                .ok_or_else(|| anyhow!("missing_argument: reason is required for request"))?;
            let proposal = rules::proposal(
                scope_kind,
                q.repos.as_deref().unwrap_or_default(),
                q.repo.as_deref(),
                q.branches.as_deref().unwrap_or_default(),
                access,
                reason,
            )
            .map_err(|message| anyhow!("invalid_arguments: {message}"))?;
            let name = credential_name(q.credential.as_deref());
            if let Err(refusal) = credential(host, Some(&name)).await? {
                return Ok(refusal);
            }
            let meta = stored_meta(host.store(), &name).await?;
            let account = meta["login"].as_str().unwrap_or_default().to_owned();
            let panel = json!({
                "provider": "github",
                "credential": name,
                "account": account,
                "token_kind": meta["token_kind"],
                "token_expires_at": meta["expires_at"],
                "reason": proposal.reason,
                "proposal": {
                    "scope_kind": scope_kind,
                    "repos": q.repos.clone().unwrap_or_default(),
                    "repo": q.repo.clone(),
                    "branches": q.branches.clone().unwrap_or_default(),
                    "access": access,
                },
                "mode": "request",
            });
            let request = open_panel(host, call, run, "access_grant", panel, cancel).await?;
            Ok(json!({
                "status": "success",
                "output": {
                    "requested": true,
                    "panel": "access_grant",
                    "request_id": request,
                    "message": format!(
                        "The access panel for GitHub credential \"{name}\" is open in the user's \
                         conversation. The user chooses the final reach and clicks Grant. Wait, \
                         then call gh_access action list to see what was granted; never widen it \
                         yourself."
                    ),
                },
            }))
        }
        "revoke" => {
            let grant_id = q
                .grant_id
                .as_deref()
                .map(str::trim)
                .filter(|id| rules::valid_grant_id(id))
                .ok_or_else(|| {
                    anyhow!("missing_argument: grant_id is a grant id from gh_access")
                })?;
            let grants = load_grants(host.store()).await?;
            let Some(grant) = grants.iter().find(|grant| grant.grant_id == grant_id) else {
                bail!("invalid_arguments: no grant with that id belongs to you");
            };
            let panel = json!({
                "provider": grant.provider,
                "credential": grant.credential,
                "account": grant.account,
                "grant_id": grant.grant_id,
                "scope": grant.scope,
                "reach": rules::scope_words(&grant.scope),
                "mode": "revoke",
            });
            let request = open_panel(host, call, run, "access_grant", panel, cancel).await?;
            Ok(json!({
                "status": "success",
                "output": {
                    "requested": true,
                    "panel": "access_grant",
                    "request_id": request,
                    "message": format!(
                        "The revoke panel for grant {grant_id} is open. The user confirms before \
                         anything is removed."
                    ),
                },
            }))
        }
        other => bail!("action must be request or revoke, not {other}"),
    }
}

async fn repos_read_tool(host: &dyn NativeHost, run: &Value, args: &Value) -> Result<Value> {
    let q: ReposReadArgs = webagent_abilities::tool_arguments::read("gh_repos_read", args)?;
    let name = credential_name(q.credential.as_deref());
    let credential = match credential(host, Some(&name)).await? {
        Ok(credential) => credential,
        Err(refusal) => return Ok(refusal),
    };
    let agent = run["agent_id"].as_str().unwrap_or_default();
    match q.action.as_str() {
        "list" => repos_list(host.store(), &credential, agent, q.limit).await,
        "get" => {
            let Some(repo) = q.repo.as_deref() else {
                bail!("missing_argument: repo is required for get");
            };
            let repo = repo_name(repo)?;
            let meta = repo_meta(&credential, &repo).await?;
            let id = meta["id"].as_u64();
            if let Err(deny) = authorize(
                host.store(),
                &credential,
                agent,
                &repo,
                id,
                None,
                rules::Operation::Read,
            )
            .await?
            {
                return Ok(deny);
            }
            Ok(json!({
                "status": "success",
                "output": {
                    "repo": repo,
                    "id": id,
                    "default_branch": meta["default_branch"],
                    "private": meta["private"],
                    "visibility": meta["visibility"],
                    "description": meta["description"],
                    "protected": meta["security_and_analysis"],
                    "url": meta["html_url"],
                },
            }))
        }
        "tree" => {
            let Some(repo) = q.repo.as_deref() else {
                bail!("missing_argument: repo is required for tree");
            };
            let repo = repo_name(repo)?;
            let reference = q
                .reference
                .as_deref()
                .filter(|value| !value.trim().is_empty());
            if let Err(deny) = authorize(
                host.store(),
                &credential,
                agent,
                &repo,
                None,
                None,
                rules::Operation::Read,
            )
            .await?
            {
                return Ok(deny);
            }
            let reference = match reference {
                Some(value) => value.to_owned(),
                None => repo_meta(&credential, &repo).await?["default_branch"]
                    .as_str()
                    .unwrap_or("main")
                    .to_owned(),
            };
            tree(&credential, &repo, &reference, q.path.as_deref(), q.limit).await
        }
        "file" => {
            let Some(repo) = q.repo.as_deref() else {
                bail!("missing_argument: repo is required for file");
            };
            let Some(path) = q.path.as_deref().map(str::trim) else {
                bail!("missing_argument: path is required for file");
            };
            let repo = repo_name(repo)?;
            if let Err(deny) = authorize(
                host.store(),
                &credential,
                agent,
                &repo,
                None,
                None,
                rules::Operation::Read,
            )
            .await?
            {
                return Ok(deny);
            }
            let max = q.max_bytes.unwrap_or(1_048_576).min(1_048_576);
            file(&credential, &repo, path, q.reference.as_deref(), max).await
        }
        "search" => {
            let Some(query) = q.query.as_deref().map(str::trim) else {
                bail!("missing_argument: query is required for search");
            };
            match search(
                host.store(),
                &credential,
                agent,
                query,
                q.repo.as_deref(),
                q.limit.unwrap_or(30),
            )
            .await?
            {
                Ok(value) => Ok(value),
                Err(deny) => Ok(deny),
            }
        }
        "branches" => {
            let Some(repo) = q.repo.as_deref() else {
                bail!("missing_argument: repo is required for branches");
            };
            let repo = repo_name(repo)?;
            if let Err(deny) = authorize(
                host.store(),
                &credential,
                agent,
                &repo,
                None,
                None,
                rules::Operation::Read,
            )
            .await?
            {
                return Ok(deny);
            }
            branches(&credential, &repo, q.pattern.as_deref(), q.limit).await
        }
        other => bail!("action must be list, get, tree, file, search or branches, not {other}"),
    }
}

/// The credential name a call names, or the default.
pub(crate) fn credential_name(requested: Option<&str>) -> String {
    requested
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| DEFAULT_CREDENTIAL.to_owned())
}

/// One resolved credential; the value never leaves this module.
struct Credential {
    name: String,
    value: String,
    revision: u64,
}

/// What a tool returns when the credential is missing or unusable.
pub(crate) fn credential_refusal(kind: &str, name: &str, detail: &str) -> Value {
    json!({
        "status": "error",
        "error_kind": kind,
        "output": format!(
            "{detail} Store a GitHub token as credential \"{name}\": call request_credential \
             with name \"{name}\", origin \"{}\", label \"GitHub token\" and create_url \
             \"https://github.com/settings/personal-access-tokens/new\". A fine-grained token \
             limited to the repositories the user will grant is preferred.",
            rules::GITHUB_ORIGIN,
            name = name,
            detail = detail
        ),
        "credential": name,
        "next": "request_credential"
    })
}

/// The bearer token for `requested`; the token value is never returned to a caller.
async fn credential(
    host: &dyn NativeHost,
    requested: Option<&str>,
) -> Result<std::result::Result<Credential, Value>> {
    let name = credential_name(requested);
    if !rules::valid_credential(&name) {
        bail!("credential must be 1 to 64 letters, digits, \"_\" or \"-\"");
    }
    let store = host.store();
    if host.actor() != store.current_user_id() {
        bail!("Use an owner-private conversation for your GitHub credential");
    }
    match read_credential(store, &name).await? {
        Some(credential) => Ok(Ok(credential)),
        None => Ok(Err(credential_refusal(
            "credential_missing",
            &name,
            &format!("No credential named \"{name}\" is stored."),
        ))),
    }
}

/// The stored bearer token, or `None` when the vault entry is missing or for another origin.
async fn read_credential(store: &StoreCore, name: &str) -> Result<Option<Credential>> {
    if !rules::valid_credential(name) {
        bail!("credential must be 1 to 64 letters, digits, \"_\" or \"-\"");
    }
    let record = store
        .get(&format!("core_vault:{name}"))
        .await?
        .unwrap_or(Value::Null);
    let value = record["value"].as_str().unwrap_or_default();
    if value.is_empty() {
        return Ok(None);
    }
    let origin = record["origin"].as_str().unwrap_or_default();
    if origin != rules::GITHUB_ORIGIN {
        bail!(
            "credential_rejected: credential \"{name}\" was saved for another origin; save a \
             GitHub token with origin {}",
            rules::GITHUB_ORIGIN
        );
    }
    Ok(Some(Credential {
        name: name.to_owned(),
        value: value.to_owned(),
        revision: record["revision"].as_u64().unwrap_or(0),
    }))
}

async fn stored_meta(store: &StoreCore, name: &str) -> Result<Value> {
    Ok(store.module_state(&credential_key(name)).await?["state"].clone())
}

/// Store the token's metadata beside the grants, in the caller's own plane.
async fn save_meta(store: &StoreCore, name: &str, meta: &Value) -> Result<()> {
    let id = credential_key(name);
    let mut saved = store.module_state(&id).await?;
    saved["state"] = meta.clone();
    store
        .module_cas(&id, saved["revision"].as_u64().unwrap_or(0), &saved)
        .await
}

/// The user's grants, read from their own database plane.
pub(crate) async fn load_grants(store: &StoreCore) -> Result<Vec<rules::Grant>> {
    let saved = store.module_state(GRANTS).await?;
    Ok(rules::grants_from_state(&saved["state"]))
}

/// Replace the grants when their stored revision is still `expected`.
pub(crate) async fn save_grants(
    store: &StoreCore,
    expected: u64,
    grants: &[rules::Grant],
) -> Result<u64> {
    if grants.len() > rules::MAX_GRANTS {
        bail!(
            "A user may hold at most {} grants per provider",
            rules::MAX_GRANTS
        );
    }
    let saved = store.module_state(GRANTS).await?;
    if saved["revision"].as_u64().unwrap_or(0) != expected {
        bail!("grants_changed: the access list changed; reload it");
    }
    let state = rules::state_with_grants(&saved["state"], grants);
    store.module_cas(GRANTS, expected, &state).await?;
    Ok(expected + 1)
}

/// The grants revision the panel's decision applies to.
pub(crate) async fn grants_revision(store: &StoreCore) -> Result<u64> {
    Ok(store.module_state(GRANTS).await?["revision"]
        .as_u64()
        .unwrap_or(0))
}

/// Open a caller-bound panel in session `call.sid`; returns its request ID.
async fn open_panel(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    destination: &str,
    mut panel: Value,
    _cancel: CancellationToken,
) -> Result<String> {
    let sid = call.sid;
    let actor = host.actor();
    let store = host.store();
    let request_id = webagent_host_core::digest(&json!([sid, call.run_id, call.pending_id]));
    let revision = grants_revision(store).await?;
    let _guard = host.gate().lock().await;
    let key = format!("core_ui:{sid}");
    let mut saved = store.module_state(&key).await?;
    panel["request_id"] = json!(request_id.clone());
    panel["destination"] = json!(destination);
    panel["actor_id"] = json!(actor);
    panel["agent_id"] = run["agent_id"].clone();
    panel["session_id"] = json!(sid);
    panel["created_at"] = json!(now());
    panel["grants_revision"] = json!(revision);
    saved["state"] = panel;
    store
        .module_cas(&key, saved["revision"].as_u64().unwrap_or(0), &saved)
        .await?;
    Ok(request_id)
}

fn client() -> Result<&'static reqwest::Client> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let built = reqwest::Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .user_agent(USER_AGENT)
        .build()?;
    let _ = CLIENT.set(built);
    CLIENT
        .get()
        .ok_or_else(|| anyhow!("GitHub client unavailable"))
}

/// One authenticated request; returns the JSON body and the response headers.
async fn send(
    token: &str,
    method: reqwest::Method,
    url: &str,
    body: Option<&Value>,
) -> Result<(Value, reqwest::header::HeaderMap)> {
    let mut request = client()?
        .request(method, url)
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"))
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(body) = body {
        request = request.json(body);
    }
    let response = request.send().await.map_err(|error| {
        anyhow!(
            "GitHub request failed: {}",
            rules::redact(&error.to_string(), token)
        )
    })?;
    let status = response.status();
    let headers = response.headers().clone();
    if response
        .content_length()
        .is_some_and(|length| length as usize > MAX_BODY)
    {
        bail!("GitHub response is larger than {MAX_BODY} bytes");
    }
    let bytes = response.bytes().await.map_err(|error| {
        anyhow!(
            "GitHub response failed: {}",
            rules::redact(&error.to_string(), token)
        )
    })?;
    if bytes.len() > MAX_BODY {
        bail!("GitHub response is larger than {MAX_BODY} bytes");
    }
    let json: Value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({"message": String::from_utf8_lossy(&bytes).to_string()}))
    };
    if !status.is_success() {
        let message = rules::redact(json["message"].as_str().unwrap_or("request failed"), token);
        if status == reqwest::StatusCode::UNAUTHORIZED {
            bail!("credential_rejected: GitHub rejected the token ({message})");
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS
            || (status == reqwest::StatusCode::FORBIDDEN
                && (message.to_ascii_lowercase().contains("rate limit")
                    || headers
                        .get("x-ratelimit-remaining")
                        .is_some_and(|value| value == "0")))
        {
            bail!("rate_limited: GitHub asked to slow down; retry after its reset ({message})");
        }
        if status == reqwest::StatusCode::NOT_FOUND {
            bail!("not_found: GitHub has no such resource ({message})");
        }
        bail!("GitHub API error {status}: {message}");
    }
    Ok((json, headers))
}

async fn api(
    token: &str,
    method: reqwest::Method,
    path: &str,
    query: &str,
    body: Option<&Value>,
) -> Result<Value> {
    let url = format!("{}{path}{query}", rules::GITHUB_ORIGIN);
    Ok(send(token, method, &url, body).await?.0)
}

/// Verify the token, store its metadata and report what the token reaches.
async fn connect(host: &dyn NativeHost, requested: Option<&str>) -> Result<Value> {
    let credential = match credential(host, requested).await? {
        Ok(credential) => credential,
        Err(refusal) => return Ok(refusal),
    };
    let meta = verify(&credential).await?;
    save_meta(host.store(), &credential.name, &meta).await?;
    let grants = load_grants(host.store()).await?;
    Ok(json!({
        "status": "success",
        "output": {
            "credential": credential.name,
            "account": meta["login"],
            "token_kind": meta["token_kind"],
            "scopes": meta["scopes"],
            "expires_at": meta["expires_at"],
            "expires_soon": meta["expires_soon"],
            "grants": grant_rows(&grants, now()),
            "warning": if meta["token_kind"] == "classic" {
                json!("A classic token can reach every repository the user can; prefer a fine-grained token.")
            } else { Value::Null },
        },
    }))
}

/// Verify a stored token with GitHub and return fresh metadata (never the value).
async fn verify(credential: &Credential) -> Result<Value> {
    let (user, headers) = send(
        &credential.value,
        reqwest::Method::GET,
        &format!("{}/user", rules::GITHUB_ORIGIN),
        None,
    )
    .await?;
    let login = user["login"].as_str().unwrap_or_default().to_owned();
    let scopes: Vec<String> = headers
        .get("x-oauth-scopes")
        .and_then(|value| value.to_str().ok())
        .map(|text| {
            text.split(',')
                .map(str::trim)
                .filter(|scope| !scope.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let token_kind = if scopes.is_empty() {
        "fine_grained"
    } else {
        "classic"
    };
    let expiry = headers
        .get("github-authentication-token-expiration")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let expires_at = expiry.as_deref().and_then(unix_from_rfc3339);
    Ok(json!({
        "credential": credential.name,
        "provider": "github",
        "login": login,
        "token_kind": token_kind,
        "scopes": scopes,
        "expires_at": expiry,
        "expires_at_unix": expires_at,
        "expires_soon": expires_at.is_some_and(|at| at < now() + 7 * 86_400),
        "checked_at": now(),
        "credential_revision": credential.revision,
    }))
}

/// Check one saved token now and refresh its stored metadata; used by the Abilities page.
pub(crate) async fn check_credential(store: &StoreCore, name: &str) -> Result<Value> {
    let Some(credential) = read_credential(store, name).await? else {
        bail!("credential_missing: no GitHub credential named \"{name}\" is stored");
    };
    let meta = verify(&credential).await?;
    save_meta(store, name, &meta).await?;
    Ok(meta)
}

async fn list_access(store: &StoreCore, _agent: &str) -> Result<Value> {
    let grants = load_grants(store).await?;
    let mut meta = Vec::new();
    for name in grants
        .iter()
        .map(|grant| grant.credential.clone())
        .collect::<std::collections::BTreeSet<_>>()
    {
        meta.push(json!({"credential": name, "metadata": stored_meta(store, &name).await?}));
    }
    Ok(json!({
        "status": "success",
        "output": {
            "grants": grant_rows(&grants, now()),
            "credentials": meta,
            "note": "Grants are the WebAgent reach control; the token's own permissions remain a second wall.",
        },
    }))
}

/// Sanitized grant rows for results (never the token).
fn grant_rows(grants: &[rules::Grant], now: u64) -> Value {
    Value::Array(
        grants
            .iter()
            .map(|grant| {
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
                    "status": if rules::is_active(grant, now) { "ok" } else { "expired" },
                })
            })
            .collect(),
    )
}

/// Resolve the caller's grant for one read/write, returning the refusal result when denied.
async fn authorize(
    store: &StoreCore,
    credential: &Credential,
    agent: &str,
    repo: &str,
    repo_id: Option<u64>,
    branch: Option<&str>,
    operation: rules::Operation,
) -> Result<std::result::Result<(), Value>> {
    let grants = load_grants(store).await?;
    let check = rules::Check {
        provider: "github",
        credential: Some(&credential.name),
        repo: Some(repo),
        repo_id,
        branch,
        operation,
        agent,
        now: now(),
    };
    match rules::authorize(&grants, &check) {
        Ok(_) => Ok(Ok(())),
        Err(deny) => Ok(Err(denied(deny, repo, branch))),
    }
}

/// The refusal result with the step that asks the user for access.
fn denied(deny: rules::Deny, repo: &str, branch: Option<&str>) -> Value {
    let suggestion = match branch {
        Some(branch) => json!({
            "scope_kind": "branch",
            "repo": repo,
            "branches": [branch],
            "access": "read_write",
        }),
        None => json!({"scope_kind": "repos", "repos": [repo], "access": "read_write"}),
    };
    json!({
        "status": "error",
        "error_kind": "not_authorized",
        "output": format!(
            "{} No request reached GitHub. Call gh_access_write with action request, the \
             suggested scope and the reason this call needs it; the user decides in the panel.",
            deny.message()
        ),
        "next": deny.next("github"),
        "suggested": suggestion,
    })
}

fn repo_name(repo: &str) -> Result<String> {
    let repo = repo.trim();
    if !rules::valid_repo_name(repo) {
        bail!("repo must be an owner/name GitHub repository");
    }
    Ok(repo.to_owned())
}

/// The repository's provider metadata (its numeric ID decides grant identity).
async fn repo_meta(credential: &Credential, repo: &str) -> Result<Value> {
    api(
        &credential.value,
        reqwest::Method::GET,
        &format!("/repos/{repo}"),
        "",
        None,
    )
    .await
}

/// Resolve `names` to repository refs with their provider IDs, for a new grant.
pub(crate) async fn resolve_repos(
    store: &StoreCore,
    credential_name: &str,
    names: &[String],
) -> Result<Vec<rules::RepoRef>> {
    let Some(credential) = read_credential(store, credential_name).await? else {
        bail!("credential_missing: no GitHub credential named \"{credential_name}\" is stored");
    };
    let mut refs = Vec::with_capacity(names.len());
    for name in names {
        let name = repo_name(name)?;
        let meta = repo_meta(&credential, &name).await?;
        let id = meta["id"].as_u64();
        let full = meta["full_name"]
            .as_str()
            .filter(|full| rules::valid_repo_name(full))
            .unwrap_or(name.as_str())
            .to_owned();
        refs.push(rules::RepoRef { name: full, id });
    }
    Ok(refs)
}

/// The account's credentials and grants for the Abilities page and `gh_access` action list.
pub(crate) async fn access_view(store: &StoreCore) -> Result<Value> {
    let grants = load_grants(store).await?;
    let mut names: std::collections::BTreeSet<String> = grants
        .iter()
        .map(|grant| grant.credential.clone())
        .collect();
    // A saved GitHub token belongs on the page even before its first check or grant.
    for row in store.list("core_vault:").await.unwrap_or_default() {
        let Some(name) = row["name"]
            .as_str()
            .filter(|name| rules::valid_credential(name))
        else {
            continue;
        };
        if row["origin"] == rules::GITHUB_ORIGIN {
            names.insert(name.to_owned());
        }
    }
    let mut credentials = Vec::new();
    for name in names {
        credentials.push(json!({
            "credential": name,
            "metadata": stored_meta(store, &name).await?,
        }));
    }
    Ok(json!({
        "grants": grant_rows(&grants, now()),
        "credentials": credentials,
        "revision": grants_revision(store).await?,
    }))
}

pub(crate) async fn account_login(store: &StoreCore, credential_name: &str) -> Result<String> {
    let Some(credential) = read_credential(store, credential_name).await? else {
        bail!("credential_missing: no GitHub credential named \"{credential_name}\" is stored");
    };
    let user = api(&credential.value, reqwest::Method::GET, "/user", "", None).await?;
    Ok(user["login"].as_str().unwrap_or_default().to_owned())
}

async fn repos_list(
    store: &StoreCore,
    credential: &Credential,
    agent: &str,
    limit: Option<u64>,
) -> Result<Value> {
    let limit = limit.unwrap_or(50).clamp(1, 100);
    let grants = load_grants(store).await?;
    let mut page = 1u64;
    let mut rows = Vec::new();
    while rows.len() < limit as usize && page <= 3 {
        let repos = api(
            &credential.value,
            reqwest::Method::GET,
            "/user/repos",
            &format!("?per_page=100&page={page}&sort=full_name"),
            None,
        )
        .await?;
        let Some(items) = repos.as_array() else {
            break;
        };
        if items.is_empty() {
            break;
        }
        for item in items {
            let name = item["full_name"].as_str().unwrap_or_default();
            let id = item["id"].as_u64();
            let check = rules::Check {
                provider: "github",
                credential: Some(&credential.name),
                repo: Some(name),
                repo_id: id,
                branch: None,
                operation: rules::Operation::Read,
                agent,
                now: now(),
            };
            if rules::authorize(&grants, &check).is_ok() {
                rows.push(json!({
                    "repo": name,
                    "id": id,
                    "private": item["private"],
                    "default_branch": item["default_branch"],
                    "description": item["description"],
                    "updated_at": item["updated_at"],
                }));
                if rows.len() >= limit as usize {
                    break;
                }
            }
        }
        page += 1;
    }
    Ok(json!({
        "status": "success",
        "output": {
            "repos": rows,
            "note": "Only repositories a grant covers are listed.",
        },
    }))
}

async fn tree(
    credential: &Credential,
    repo: &str,
    reference: &str,
    path: Option<&str>,
    limit: Option<u64>,
) -> Result<Value> {
    let limit = limit.unwrap_or(200).clamp(1, 1000) as usize;
    let value = api(
        &credential.value,
        reqwest::Method::GET,
        &format!("/repos/{repo}/git/trees/{reference}"),
        "?recursive=1",
        None,
    )
    .await?;
    let prefix = path.map(|path| path.trim_matches('/').to_owned());
    let mut entries = Vec::new();
    for entry in value["tree"].as_array().into_iter().flatten() {
        let name = entry["path"].as_str().unwrap_or_default();
        if prefix
            .as_deref()
            .is_some_and(|prefix| !prefix.is_empty() && !name.starts_with(prefix))
        {
            continue;
        }
        entries.push(json!({
            "path": name,
            "type": entry["type"],
            "size": entry["size"],
        }));
        if entries.len() >= limit {
            break;
        }
    }
    Ok(json!({
        "status": "success",
        "output": {
            "repo": repo,
            "ref": reference,
            "entries": entries,
            "truncated": value["truncated"].as_bool().unwrap_or(false) || entries.len() >= limit,
        },
    }))
}

async fn file(
    credential: &Credential,
    repo: &str,
    path: &str,
    reference: Option<&str>,
    max_bytes: u64,
) -> Result<Value> {
    let path = path.trim_start_matches('/');
    if path.split('/').any(|part| part == "..") {
        bail!("invalid_arguments: path is a repository path, without ..");
    }
    let query = reference
        .filter(|value| !value.trim().is_empty())
        .map(|value| format!("?ref={value}"))
        .unwrap_or_default();
    let value = api(
        &credential.value,
        reqwest::Method::GET,
        &format!("/repos/{repo}/contents/{path}"),
        &query,
        None,
    )
    .await?;
    if value["type"] != "file" {
        bail!("invalid_arguments: path names a directory, not a file");
    }
    let size = value["size"].as_u64().unwrap_or(0);
    if size > max_bytes {
        bail!(
            "invalid_arguments: file is {size} bytes, larger than max_bytes {max_bytes}; raise \
             max_bytes up to 1048576"
        );
    }
    let encoded = value["content"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>();
    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded)?;
    match String::from_utf8(bytes) {
        Ok(text) => Ok(json!({
            "status": "success",
            "output": {
                "repo": repo,
                "path": value["path"],
                "ref": reference,
                "size": size,
                "sha": value["sha"],
                "text": text,
            },
        })),
        Err(bytes) => Ok(json!({
            "status": "success",
            "output": {
                "repo": repo,
                "path": value["path"],
                "ref": reference,
                "size": size,
                "sha": value["sha"],
                "binary": true,
                "bytes": bytes.as_bytes().len(),
            },
        })),
    }
}

async fn search(
    store: &StoreCore,
    credential: &Credential,
    agent: &str,
    query: &str,
    repo: Option<&str>,
    limit: u64,
) -> Result<std::result::Result<Value, Value>> {
    let grants = load_grants(store).await?;
    let visible: Vec<String> = grants
        .iter()
        .flat_map(|grant| match &grant.scope {
            rules::Scope::Account => Vec::new(),
            rules::Scope::Repos { repos } => repos.iter().map(|repo| repo.name.clone()).collect(),
            rules::Scope::Branch { repo, .. } => vec![repo.name.clone()],
        })
        .collect();
    let account_wide = grants.iter().any(|grant| {
        matches!(grant.scope, rules::Scope::Account)
            && rules::is_active(grant, now())
            && rules::allows_agent(grant, agent)
            && grant.provider == "github"
            && grant.credential == credential.name
    });
    let mut scope = String::new();
    match repo {
        Some(name) => {
            let name = repo_name(name)?;
            let check = rules::Check {
                provider: "github",
                credential: Some(&credential.name),
                repo: Some(&name),
                repo_id: None,
                branch: None,
                operation: rules::Operation::Read,
                agent,
                now: now(),
            };
            if let Err(deny) = rules::authorize(&grants, &check) {
                return Ok(Err(denied(deny, &name, None)));
            }
            scope.push_str(&format!(" repo:{name}"));
        }
        None if account_wide => {}
        None => {
            if visible.is_empty() {
                return Ok(Err(denied(rules::Deny::NoGrant, "", None)));
            }
            for name in visible.iter().take(20) {
                scope.push_str(&format!(" repo:{name}"));
            }
        }
    }
    let q = urlencode(&format!("{query}{scope}"));
    let value = api(
        &credential.value,
        reqwest::Method::GET,
        "/search/code",
        &format!("?q={q}&per_page={}", limit.clamp(1, 100)),
        None,
    )
    .await?;
    let mut items = Vec::new();
    for item in value["items"].as_array().into_iter().flatten() {
        let name = item["repository"]["full_name"].as_str().unwrap_or_default();
        if !account_wide && !visible.iter().any(|repo| repo.eq_ignore_ascii_case(name)) {
            continue;
        }
        items.push(json!({
            "repo": name,
            "path": item["path"],
            "sha": item["sha"],
            "url": item["html_url"],
        }));
    }
    Ok(Ok(json!({
        "status": "success",
        "output": {
            "items": items,
            "total": value["total_count"],
            "note": "Code search is limited to repositories a grant covers.",
        },
    })))
}

fn urlencode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

async fn branches(
    credential: &Credential,
    repo: &str,
    pattern: Option<&str>,
    limit: Option<u64>,
) -> Result<Value> {
    let limit = limit.unwrap_or(100).clamp(1, 100) as usize;
    let value = api(
        &credential.value,
        reqwest::Method::GET,
        &format!("/repos/{repo}/branches"),
        "?per_page=100",
        None,
    )
    .await?;
    let mut names = Vec::new();
    for branch in value.as_array().into_iter().flatten() {
        let name = branch["name"].as_str().unwrap_or_default();
        if pattern.is_some_and(|pattern| !rules::branch_matches(pattern, name)) {
            continue;
        }
        names.push(json!({"name": name, "protected": branch["protected"]}));
        if names.len() >= limit {
            break;
        }
    }
    Ok(json!({
        "status": "success",
        "output": {"repo": repo, "branches": names},
    }))
}

/// Parse GitHub's `2026-12-31T23:59:59Z` token expiry into Unix seconds.
fn unix_from_rfc3339(value: &str) -> Option<u64> {
    let date = value.get(0..10)?;
    let time = value.get(11..19)?;
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    let mut parts = time.split(':');
    let hour: i64 = parts.next()?.parse().ok()?;
    let minute: i64 = parts.next()?.parse().ok()?;
    let second: i64 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Days since 1970-01-01 from the civil calendar (Howard Hinnant's algorithm).
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    u64::try_from(seconds).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_expiry_dates_parse() {
        assert_eq!(unix_from_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            unix_from_rfc3339("2026-12-31T23:59:59Z"),
            Some(1_798_761_599)
        );
        assert_eq!(unix_from_rfc3339("not a date"), None);
    }

    #[test]
    fn query_encoding_covers_provider_bits() {
        assert_eq!(urlencode("repo:octo/site a.b"), "repo%3Aocto%2Fsite%20a.b");
    }
}
