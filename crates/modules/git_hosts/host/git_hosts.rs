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
    webagent_abilities::argument_type!("gh_checks_read", ChecksReadArgs),
    webagent_abilities::argument_type!("gh_pr_read", PrReadArgs),
    webagent_abilities::argument_type!("gh_issues_read", IssuesReadArgs),
    webagent_abilities::argument_type!("gh_releases_read", ReleasesReadArgs),
    webagent_abilities::argument_type!("gh_pull", PullArgs),
    webagent_abilities::argument_type!("gh_commit", CommitArgs),
    webagent_abilities::argument_type!("gh_branch_delete", BranchDeleteArgs),
    webagent_abilities::argument_type!("gh_pr_write", PrWriteArgs),
    webagent_abilities::argument_type!("gh_pr_create", PrCreateArgs),
    webagent_abilities::argument_type!("gh_pr_merge", PrMergeArgs),
    webagent_abilities::argument_type!("gh_issues_write", IssuesWriteArgs),
    webagent_abilities::argument_type!("gh_releases_write", ReleasesWriteArgs),
    webagent_abilities::argument_type!("gh_repo_create", RepoCreateArgs),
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
    let result = match name {
        "gh_access" => access_tool(host, &run, args).await,
        "gh_access_write" => access_write_tool(host, call, &run, args, cancel).await,
        "gh_repos_read" => repos_read_tool(host, &run, args).await,
        "gh_checks_read" => checks_read_tool(host, &run, args).await,
        "gh_pr_read" => pr_read_tool(host, &run, args).await,
        "gh_issues_read" => issues_read_tool(host, &run, args).await,
        "gh_releases_read" => releases_read_tool(host, &run, args).await,
        "gh_pull" => pull_tool(host, call, &run, args, cancel).await,
        "gh_commit" => commit_tool(host, call, &run, args, cancel).await,
        "gh_branch_delete" => branch_delete_tool(host, &run, args).await,
        "gh_pr_write" => pr_write_tool(host, &run, args).await,
        "gh_pr_create" => pr_create_tool(host, &run, args).await,
        "gh_pr_merge" => pr_merge_tool(host, &run, args).await,
        "gh_issues_write" => issues_write_tool(host, &run, args).await,
        "gh_releases_write" => releases_write_tool(host, &run, args).await,
        "gh_repo_create" => repo_create_tool(host, &run, args).await,
        _ => Err(anyhow!("Unknown GitHub tool")),
    }?;
    Ok(expiry_note(host, args, result).await)
}

/// Add the token-expiry warning to every successful result for that credential.
async fn expiry_note(host: &dyn NativeHost, args: &Value, mut result: Value) -> Value {
    if result["status"] == "success" {
        let name = credential_name(args["credential"].as_str());
        if let Ok(meta) = stored_meta(host.store(), &name).await {
            if meta["expires_soon"] == true {
                result["token_expires_soon"] = json!(true);
                result["token_warning"] =
                    json!("The GitHub token expires within seven days; tell the user.");
            }
        }
    }
    result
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

// ── Sandbox bridge ───────────────────────────────────────────────────────────────

fn sandbox_folder(folder: &str) -> Result<String> {
    let folder = folder.trim();
    if folder.starts_with('/') {
        bail!("path must be relative to this conversation's sandbox");
    }
    let trimmed = folder.trim_matches('/');
    if trimmed.is_empty() || trimmed == "." {
        return Ok(String::new());
    }
    if trimmed.split('/').any(|part| {
        part.is_empty()
            || part == "."
            || part == ".."
            || part.chars().any(|c| c.is_control() || c == '\\')
    }) {
        bail!("path must be a plain relative path inside the sandbox");
    }
    Ok(trimmed.to_owned())
}

async fn sb_list(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    cancel: &CancellationToken,
    path: &str,
) -> Result<Vec<Value>> {
    let request = json!({"action": "list", "path": path});
    let response = host
        .worker("sandbox_file", &request, call.sid, run, cancel.clone())
        .await?;
    if response["status"] != "success" {
        bail!(
            "{}",
            response["output"]
                .as_str()
                .unwrap_or("The sandbox folder could not be listed")
        );
    }
    Ok(response["output"]["entries"]
        .as_array()
        .cloned()
        .unwrap_or_default())
}

async fn sb_read(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    cancel: &CancellationToken,
    path: &str,
) -> Result<Option<String>> {
    let request = json!({"action": "read", "path": path});
    let response = host
        .worker("sandbox_file", &request, call.sid, run, cancel.clone())
        .await?;
    if response["status"] == "success" {
        if response["truncated"] == true {
            bail!("{path} is larger than one sandbox read");
        }
        return Ok(Some(
            response["output"].as_str().unwrap_or_default().to_owned(),
        ));
    }
    let output = response["output"].as_str().unwrap_or_default();
    if output.starts_with("Not found") {
        return Ok(None);
    }
    bail!("{output}")
}

async fn sb_write(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    cancel: &CancellationToken,
    path: &str,
    content: &str,
) -> Result<()> {
    let request = json!({"action": "write", "path": path, "content": content});
    let response = host
        .worker("sandbox_file", &request, call.sid, run, cancel.clone())
        .await?;
    if response["status"] != "success" {
        bail!(
            "{}",
            response["output"]
                .as_str()
                .unwrap_or("The sandbox file could not be written")
        );
    }
    Ok(())
}

async fn walk_repo(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    cancel: &CancellationToken,
    folder: &str,
) -> Result<Vec<(String, String, u64)>> {
    let mut files = Vec::new();
    let mut stack = vec![(folder.to_owned(), String::new(), 0usize)];
    while let Some((path, prefix, depth)) = stack.pop() {
        if depth > 12 {
            bail!("folder nests deeper than 12 levels");
        }
        for entry in sb_list(host, call, run, cancel, &path).await? {
            let Some(name) = entry["name"].as_str() else {
                continue;
            };
            let relative = if prefix.is_empty() {
                name.to_owned()
            } else {
                format!("{prefix}/{name}")
            };
            let child = if path.is_empty() {
                name.to_owned()
            } else {
                format!("{path}/{name}")
            };
            match entry["kind"].as_str().unwrap_or_default() {
                "folder" => stack.push((child, relative, depth + 1)),
                "file" => {
                    if files.len() >= rules::MAX_COMMIT_FILES {
                        bail!(
                            "More than {} files under this folder",
                            rules::MAX_COMMIT_FILES
                        );
                    }
                    files.push((relative, child, entry["bytes"].as_u64().unwrap_or(0)));
                }
                _ => {}
            }
        }
    }
    files.sort();
    Ok(files)
}

async fn read_manifest(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    cancel: &CancellationToken,
    folder: &str,
) -> Result<rules::manifest::RepoManifest> {
    let path = if folder.is_empty() {
        rules::manifest::MANIFEST_FILE.to_owned()
    } else {
        format!("{folder}/{}", rules::manifest::MANIFEST_FILE)
    };
    let Some(text) = sb_read(host, call, run, cancel, &path).await? else {
        bail!("invalid_arguments: path is not a pulled repository; call gh_pull first");
    };
    serde_json::from_str(&text)
        .map_err(|_| anyhow!("The pulled repository manifest is invalid; pull again"))
}

async fn write_manifest(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    cancel: &CancellationToken,
    folder: &str,
    manifest: &rules::manifest::RepoManifest,
) -> Result<()> {
    let path = if folder.is_empty() {
        rules::manifest::MANIFEST_FILE.to_owned()
    } else {
        format!("{folder}/{}", rules::manifest::MANIFEST_FILE)
    };
    sb_write(
        host,
        call,
        run,
        cancel,
        &path,
        &serde_json::to_string(manifest)?,
    )
    .await
}

// ── GitHub write helpers ─────────────────────────────────────────────────────────

async fn repo_id(credential: &Credential, repo: &str) -> Result<Option<u64>> {
    Ok(repo_meta(credential, repo).await?["id"].as_u64())
}

async fn authorize_write(
    store: &StoreCore,
    credential: &Credential,
    agent: &str,
    repo: &str,
    branch: Option<&str>,
    operation: rules::Operation,
) -> Result<std::result::Result<(), Value>> {
    let id = match repo_id(credential, repo).await {
        Ok(id) => id,
        Err(error) if error.to_string().starts_with("not_found") => None,
        Err(error) => return Err(error),
    };
    authorize(store, credential, agent, repo, id, branch, operation).await
}

async fn ref_head(credential: &Credential, repo: &str, branch: &str) -> Result<Option<String>> {
    match api(
        &credential.value,
        reqwest::Method::GET,
        &format!("/repos/{repo}/git/ref/heads/{branch}"),
        "",
        None,
    )
    .await
    {
        Ok(value) => Ok(value["object"]["sha"].as_str().map(str::to_owned)),
        Err(error) if error.to_string().starts_with("not_found") => Ok(None),
        Err(error) => Err(error),
    }
}

async fn commit_tree(credential: &Credential, repo: &str, commit: &str) -> Result<String> {
    let value = api(
        &credential.value,
        reqwest::Method::GET,
        &format!("/repos/{repo}/git/commits/{commit}"),
        "",
        None,
    )
    .await?;
    value["tree"]["sha"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("GitHub returned no tree for {commit}"))
}

async fn blob_text(credential: &Credential, repo: &str, sha: &str) -> Result<String> {
    let value = api(
        &credential.value,
        reqwest::Method::GET,
        &format!("/repos/{repo}/git/blobs/{sha}"),
        "",
        None,
    )
    .await?;
    let encoded: String = value["content"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

async fn create_blob(credential: &Credential, repo: &str, bytes: &[u8]) -> Result<String> {
    let body = json!({
        "content": base64::engine::general_purpose::STANDARD.encode(bytes),
        "encoding": "base64",
    });
    let value = api(
        &credential.value,
        reqwest::Method::POST,
        &format!("/repos/{repo}/git/blobs"),
        "",
        Some(&body),
    )
    .await?;
    value["sha"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("GitHub returned no blob id"))
}

async fn create_tree(
    credential: &Credential,
    repo: &str,
    base_tree: &str,
    entries: &[Value],
) -> Result<String> {
    let body = json!({"base_tree": base_tree, "tree": entries});
    let value = api(
        &credential.value,
        reqwest::Method::POST,
        &format!("/repos/{repo}/git/trees"),
        "",
        Some(&body),
    )
    .await?;
    value["sha"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("GitHub returned no tree id"))
}

async fn create_commit(
    credential: &Credential,
    repo: &str,
    message: &str,
    tree: &str,
    parent: &str,
) -> Result<String> {
    let body = json!({"message": message, "tree": tree, "parents": [parent]});
    let value = api(
        &credential.value,
        reqwest::Method::POST,
        &format!("/repos/{repo}/git/commits"),
        "",
        Some(&body),
    )
    .await?;
    value["sha"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("GitHub returned no commit id"))
}

async fn update_branch(credential: &Credential, repo: &str, branch: &str, sha: &str) -> Result<()> {
    api(
        &credential.value,
        reqwest::Method::PATCH,
        &format!("/repos/{repo}/git/refs/heads/{branch}"),
        "",
        Some(&json!({"sha": sha, "force": false})),
    )
    .await
    .map(drop)
}

async fn compare_files(
    credential: &Credential,
    repo: &str,
    base: &str,
    head: &str,
) -> Result<Vec<String>> {
    let value = api(
        &credential.value,
        reqwest::Method::GET,
        &format!("/repos/{repo}/compare/{base}...{head}"),
        "",
        None,
    )
    .await?;
    Ok(value["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|file| file["filename"].as_str().map(str::to_owned))
        .collect())
}

fn ci_warning(paths: &[String]) -> Value {
    let touches_ci = paths
        .iter()
        .any(|path| path.starts_with(".github/workflows/") || path == ".gitlab-ci.yml");
    if touches_ci {
        json!("This change edits CI that runs with repository secrets.")
    } else {
        Value::Null
    }
}

// ── Additional tool arguments ────────────────────────────────────────────────────

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChecksReadArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default, rename = "ref")]
    reference: Option<String>,
    #[serde(default)]
    run_id: Option<u64>,
    #[serde(default)]
    limit: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrReadArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    head: Option<String>,
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    number: Option<u64>,
    #[serde(default)]
    limit: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IssuesReadArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    labels: Option<String>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    number: Option<u64>,
    #[serde(default)]
    limit: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReleasesReadArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    tag: Option<String>,
    #[serde(default)]
    limit: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PullArgs {
    #[serde(default)]
    credential: Option<String>,
    repo: String,
    #[serde(default, rename = "ref")]
    reference: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    overwrite: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CommitArgs {
    #[serde(default)]
    credential: Option<String>,
    path: String,
    branch: String,
    message: String,
    #[serde(default)]
    create_branch_from: Option<String>,
    #[serde(default)]
    files: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BranchDeleteArgs {
    #[serde(default)]
    credential: Option<String>,
    repo: String,
    branch: String,
    confirm: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrWriteArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    repo: String,
    number: u64,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    verdict: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrCreateArgs {
    #[serde(default)]
    credential: Option<String>,
    repo: String,
    head: String,
    base: String,
    title: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrMergeArgs {
    #[serde(default)]
    credential: Option<String>,
    repo: String,
    number: u64,
    method: String,
    #[serde(default)]
    delete_branch: Option<bool>,
    #[serde(default)]
    commit_title: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IssuesWriteArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    repo: String,
    #[serde(default)]
    number: Option<u64>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    labels: Option<Vec<String>>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReleasesWriteArgs {
    #[serde(default)]
    credential: Option<String>,
    repo: String,
    tag: String,
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: Option<bool>,
    #[serde(default)]
    prerelease: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RepoCreateArgs {
    #[serde(default)]
    credential: Option<String>,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    private: Option<bool>,
    #[serde(default)]
    org: Option<String>,
}

// ── Read tools ───────────────────────────────────────────────────────────────────

async fn checks_read_tool(host: &dyn NativeHost, run: &Value, args: &Value) -> Result<Value> {
    let q: ChecksReadArgs = webagent_abilities::tool_arguments::read("gh_checks_read", args)?;
    let name = credential_name(q.credential.as_deref());
    let credential = match credential(host, Some(&name)).await? {
        Ok(credential) => credential,
        Err(refusal) => return Ok(refusal),
    };
    let agent = run["agent_id"].as_str().unwrap_or_default();
    let repo = q.repo.as_deref().map(repo_name).transpose()?;
    let limit = q.limit.unwrap_or(30).clamp(1, 100);
    match q.action.as_str() {
        "status" => {
            let Some(repo) = repo else {
                bail!("missing_argument: repo is required for status");
            };
            if let Err(deny) = authorize_read(&credential, host.store(), agent, &repo).await? {
                return Ok(deny);
            }
            let reference = q.reference.as_deref().unwrap_or("HEAD");
            let value = api(
                &credential.value,
                reqwest::Method::GET,
                &format!("/repos/{repo}/commits/{reference}/check-runs"),
                &format!("?per_page={limit}"),
                None,
            )
            .await?;
            let runs: Vec<Value> = value["check_runs"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|check| {
                    json!({
                        "name": check["name"],
                        "status": check["status"],
                        "conclusion": check["conclusion"],
                        "url": check["html_url"],
                        "started_at": check["started_at"],
                        "completed_at": check["completed_at"],
                    })
                })
                .collect();
            Ok(json!({"status":"success","output":{"repo":repo,"ref":reference,"checks":runs}}))
        }
        "jobs" => {
            let Some(repo) = repo else {
                bail!("missing_argument: repo is required for jobs");
            };
            let Some(run_id) = q.run_id else {
                bail!("missing_argument: run_id is required for jobs");
            };
            if let Err(deny) = authorize_read(&credential, host.store(), agent, &repo).await? {
                return Ok(deny);
            }
            let value = api(
                &credential.value,
                reqwest::Method::GET,
                &format!("/repos/{repo}/actions/runs/{run_id}/jobs"),
                &format!("?per_page={limit}"),
                None,
            )
            .await?;
            let jobs: Vec<Value> = value["jobs"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|job| {
                    json!({
                        "id": job["id"],
                        "name": job["name"],
                        "status": job["status"],
                        "conclusion": job["conclusion"],
                        "url": job["html_url"],
                        "started_at": job["started_at"],
                        "completed_at": job["completed_at"],
                    })
                })
                .collect();
            Ok(json!({"status":"success","output":{"repo":repo,"run_id":run_id,"jobs":jobs}}))
        }
        "log" => Ok(json!({
            "status": "error",
            "error_kind": "unsupported",
            "output": "GitHub serves job logs from another origin through a redirect, which this \
                       ability never follows with the token. Use gh_checks_read action jobs for \
                       status, or read the workflow run in the browser.",
            "next": "gh_checks_read",
        })),
        other => bail!("action must be status, jobs or log, not {other}"),
    }
}

async fn pr_read_tool(host: &dyn NativeHost, run: &Value, args: &Value) -> Result<Value> {
    let q: PrReadArgs = webagent_abilities::tool_arguments::read("gh_pr_read", args)?;
    let name = credential_name(q.credential.as_deref());
    let credential = match credential(host, Some(&name)).await? {
        Ok(credential) => credential,
        Err(refusal) => return Ok(refusal),
    };
    let agent = run["agent_id"].as_str().unwrap_or_default();
    let Some(repo) = q.repo.as_deref().map(repo_name).transpose()? else {
        bail!("missing_argument: repo is required");
    };
    if let Err(deny) = authorize_read(&credential, host.store(), agent, &repo).await? {
        return Ok(deny);
    }
    match q.action.as_str() {
        "list" => {
            let merged_only = q.state.as_deref() == Some("merged");
            let state = match q.state.as_deref() {
                Some("merged") => "closed",
                Some(other) => other,
                None => "open",
            };
            let limit = q.limit.unwrap_or(20).clamp(1, 100);
            let mut query = format!("?state={state}&per_page={limit}");
            if let Some(head) = q.head.as_deref() {
                query.push_str(&format!("&head={}", urlencode(head)));
            }
            if let Some(base) = q.base.as_deref() {
                query.push_str(&format!("&base={}", urlencode(base)));
            }
            let value = api(
                &credential.value,
                reqwest::Method::GET,
                &format!("/repos/{repo}/pulls"),
                &query,
                None,
            )
            .await?;
            let rows: Vec<Value> = value
                .as_array()
                .into_iter()
                .flatten()
                .filter(|pull| !merged_only || !pull["merged_at"].is_null())
                .map(pull_row)
                .collect();
            Ok(json!({"status":"success","output":{"repo":repo,"pulls":rows}}))
        }
        "get" => {
            let Some(number) = q.number else {
                bail!("missing_argument: number is required for get");
            };
            let value = api(
                &credential.value,
                reqwest::Method::GET,
                &format!("/repos/{repo}/pulls/{number}"),
                "",
                None,
            )
            .await?;
            Ok(json!({"status":"success","output":pull_row(&value)}))
        }
        other => bail!("action must be list or get, not {other}"),
    }
}

fn pull_row(value: &Value) -> Value {
    json!({
        "number": value["number"],
        "title": value["title"],
        "state": value["state"],
        "draft": value["draft"],
        "merged": value["merged"],
        "head": value["head"]["ref"],
        "base": value["base"]["ref"],
        "author": value["user"]["login"],
        "url": value["html_url"],
        "additions": value["additions"],
        "deletions": value["deletions"],
        "changed_files": value["changed_files"],
        "mergeable": value["mergeable"],
        "body": value["body"],
    })
}

async fn issues_read_tool(host: &dyn NativeHost, run: &Value, args: &Value) -> Result<Value> {
    let q: IssuesReadArgs = webagent_abilities::tool_arguments::read("gh_issues_read", args)?;
    let name = credential_name(q.credential.as_deref());
    let credential = match credential(host, Some(&name)).await? {
        Ok(credential) => credential,
        Err(refusal) => return Ok(refusal),
    };
    let agent = run["agent_id"].as_str().unwrap_or_default();
    let Some(repo) = q.repo.as_deref().map(repo_name).transpose()? else {
        bail!("missing_argument: repo is required");
    };
    if let Err(deny) = authorize_read(&credential, host.store(), agent, &repo).await? {
        return Ok(deny);
    }
    match q.action.as_str() {
        "list" => {
            let state = q.state.as_deref().unwrap_or("open");
            let limit = q.limit.unwrap_or(20).clamp(1, 100);
            let mut query = format!("?state={state}&per_page={limit}");
            if let Some(labels) = q.labels.as_deref().filter(|value| !value.trim().is_empty()) {
                query.push_str(&format!("&labels={}", urlencode(labels)));
            }
            let value = api(
                &credential.value,
                reqwest::Method::GET,
                &format!("/repos/{repo}/issues"),
                &query,
                None,
            )
            .await?;
            let mut rows: Vec<Value> = value
                .as_array()
                .into_iter()
                .flatten()
                .filter(|issue| issue["pull_request"].is_null())
                .map(issue_row)
                .collect();
            if let Some(needle) = q.query.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
                let needle = needle.to_ascii_lowercase();
                rows.retain(|row| {
                    row["title"]
                        .as_str()
                        .is_some_and(|title| title.to_ascii_lowercase().contains(&needle))
                });
            }
            Ok(json!({"status":"success","output":{"repo":repo,"issues":rows}}))
        }
        "get" => {
            let Some(number) = q.number else {
                bail!("missing_argument: number is required for get");
            };
            let value = api(
                &credential.value,
                reqwest::Method::GET,
                &format!("/repos/{repo}/issues/{number}"),
                "",
                None,
            )
            .await?;
            Ok(json!({"status":"success","output":issue_row(&value)}))
        }
        other => bail!("action must be list or get, not {other}"),
    }
}

fn issue_row(value: &Value) -> Value {
    json!({
        "number": value["number"],
        "title": value["title"],
        "state": value["state"],
        "author": value["user"]["login"],
        "labels": value["labels"],
        "url": value["html_url"],
        "body": value["body"],
        "comments": value["comments"],
    })
}

async fn releases_read_tool(host: &dyn NativeHost, run: &Value, args: &Value) -> Result<Value> {
    let q: ReleasesReadArgs = webagent_abilities::tool_arguments::read("gh_releases_read", args)?;
    let name = credential_name(q.credential.as_deref());
    let credential = match credential(host, Some(&name)).await? {
        Ok(credential) => credential,
        Err(refusal) => return Ok(refusal),
    };
    let agent = run["agent_id"].as_str().unwrap_or_default();
    let Some(repo) = q.repo.as_deref().map(repo_name).transpose()? else {
        bail!("missing_argument: repo is required");
    };
    if let Err(deny) = authorize_read(&credential, host.store(), agent, &repo).await? {
        return Ok(deny);
    }
    match q.action.as_str() {
        "list" => {
            let limit = q.limit.unwrap_or(20).clamp(1, 100);
            let value = api(
                &credential.value,
                reqwest::Method::GET,
                &format!("/repos/{repo}/releases"),
                &format!("?per_page={limit}"),
                None,
            )
            .await?;
            let rows: Vec<Value> = value
                .as_array()
                .into_iter()
                .flatten()
                .map(release_row)
                .collect();
            Ok(json!({"status":"success","output":{"repo":repo,"releases":rows}}))
        }
        "get" => {
            let Some(tag) = q
                .tag
                .as_deref()
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
            else {
                bail!("missing_argument: tag is required for get");
            };
            let value = api(
                &credential.value,
                reqwest::Method::GET,
                &format!("/repos/{repo}/releases/tags/{tag}"),
                "",
                None,
            )
            .await?;
            Ok(json!({"status":"success","output":release_row(&value)}))
        }
        other => bail!("action must be list or get, not {other}"),
    }
}

fn release_row(value: &Value) -> Value {
    json!({
        "tag": value["tag_name"],
        "name": value["name"],
        "draft": value["draft"],
        "prerelease": value["prerelease"],
        "url": value["html_url"],
        "author": value["author"]["login"],
        "published_at": value["published_at"],
        "body": value["body"],
    })
}

async fn authorize_read(
    credential: &Credential,
    store: &StoreCore,
    agent: &str,
    repo: &str,
) -> Result<std::result::Result<(), Value>> {
    let id = repo_id(credential, repo).await?;
    authorize(
        store,
        credential,
        agent,
        repo,
        id,
        None,
        rules::Operation::Read,
    )
    .await
}

// ── Pull and commit ──────────────────────────────────────────────────────────────

async fn blob_bytes(credential: &Credential, repo: &str, sha: &str) -> Result<Vec<u8>> {
    let value = api(
        &credential.value,
        reqwest::Method::GET,
        &format!("/repos/{repo}/git/blobs/{sha}"),
        "",
        None,
    )
    .await?;
    let encoded: String = value["content"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    Ok(base64::engine::general_purpose::STANDARD.decode(encoded)?)
}

async fn pull_tool(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let q: PullArgs = webagent_abilities::tool_arguments::read("gh_pull", args)?;
    let repo = repo_name(&q.repo)?;
    let name = credential_name(q.credential.as_deref());
    let credential = match credential(host, Some(&name)).await? {
        Ok(credential) => credential,
        Err(refusal) => return Ok(refusal),
    };
    let agent = run["agent_id"].as_str().unwrap_or_default();
    if let Err(deny) = authorize_read(&credential, host.store(), agent, &repo).await? {
        return Ok(deny);
    }
    let reference = match q
        .reference
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(value) => value.to_owned(),
        None => repo_meta(&credential, &repo).await?["default_branch"]
            .as_str()
            .unwrap_or("main")
            .to_owned(),
    };
    let commit = api(
        &credential.value,
        reqwest::Method::GET,
        &format!("/repos/{repo}/commits/{reference}"),
        "",
        None,
    )
    .await?;
    let Some(base_commit) = commit["sha"].as_str().map(str::to_owned) else {
        bail!("GitHub returned no commit for {reference}");
    };
    let tree = api(
        &credential.value,
        reqwest::Method::GET,
        &format!("/repos/{repo}/git/trees/{base_commit}"),
        "?recursive=1",
        None,
    )
    .await?;
    if tree["truncated"] == true {
        bail!("This repository tree is too large to pull; narrow the task to a smaller repository");
    }
    let folder = match q.path.as_deref().map(sandbox_folder).transpose()? {
        Some(folder) if !folder.is_empty() => folder,
        _ => rules::manifest::default_folder("github", &repo, &reference),
    };
    if q.overwrite != Some(true) {
        if let Ok(entries) = sb_list(host, call, run, &cancel, &folder).await {
            if !entries.is_empty() {
                return Ok(json!({
                    "status": "error",
                    "error_kind": "folder_exists",
                    "output": format!(
                        "Sandbox folder {folder} already has files. Pulling again would overwrite \
                         local edits. Call gh_pull with overwrite true only when the user accepts \
                         losing them."
                    ),
                    "folder": folder,
                }));
            }
        }
    }
    let mut manifest = rules::manifest::RepoManifest {
        provider: "github".to_owned(),
        origin: rules::GITHUB_ORIGIN.to_owned(),
        repo: repo.clone(),
        branch: reference.clone(),
        base_commit: base_commit.clone(),
        files: Vec::new(),
        pulled_at: now(),
    };
    let mut skipped = Vec::new();
    let mut total = 0u64;
    for entry in tree["tree"].as_array().into_iter().flatten() {
        if entry["type"] != "blob" {
            continue;
        }
        let Some(path) = entry["path"].as_str() else {
            continue;
        };
        let size = entry["size"].as_u64().unwrap_or(0);
        let Some(sha) = entry["sha"].as_str() else {
            continue;
        };
        if !rules::valid_repo_path(path) {
            skipped.push(json!({"path": path, "reason": "not a plain file path"}));
            continue;
        }
        if size > rules::MAX_PULL_FILE_BYTES {
            skipped.push(json!({"path": path, "reason": "larger than 512 KB"}));
            continue;
        }
        if manifest.files.len() >= rules::MAX_PULL_FILES
            || total + size > rules::MAX_PULL_TOTAL_BYTES
        {
            skipped.push(json!({"path": path, "reason": "pull limit reached"}));
            continue;
        }
        let bytes = match blob_bytes(&credential, &repo, sha).await {
            Ok(bytes) => bytes,
            Err(error) => {
                skipped.push(json!({"path": path, "reason": format!("read failed: {error}")}));
                continue;
            }
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            skipped.push(json!({"path": path, "reason": "binary file"}));
            continue;
        };
        let sandbox_path = if folder.is_empty() {
            path.to_owned()
        } else {
            format!("{folder}/{path}")
        };
        if let Err(error) = sb_write(host, call, run, &cancel, &sandbox_path, text).await {
            skipped.push(json!({"path": path, "reason": format!("sandbox write failed: {error}")}));
            continue;
        }
        total += size;
        manifest.files.push(rules::manifest::ManifestFile {
            path: path.to_owned(),
            sha: sha.to_owned(),
            size,
        });
    }
    write_manifest(host, call, run, &cancel, &folder, &manifest).await?;
    skipped.truncate(20);
    Ok(json!({
        "status": "success",
        "output": {
            "folder": folder,
            "repo": repo,
            "ref": reference,
            "base_commit": base_commit,
            "pulled_files": manifest.files.len(),
            "pulled_bytes": total,
            "skipped": skipped,
            "next": "Edit the files in the sandbox, then commit them with gh_commit.",
        },
    }))
}

/// One changed file's details for the commit result and its manifest update.
struct ChangedFile {
    path: String,
    sha: String,
    bytes: Vec<u8>,
    before: Option<String>,
}

async fn commit_tool(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let q: CommitArgs = webagent_abilities::tool_arguments::read("gh_commit", args)?;
    if !rules::valid_branch_name(&q.branch) {
        bail!("invalid_arguments: branch is a Git branch name without spaces or ..");
    }
    let folder = sandbox_folder(&q.path)?;
    let message = q.message.trim();
    if message.is_empty() || message.len() > 2000 {
        bail!("invalid_arguments: message is 1 to 2000 characters");
    }
    let manifest = read_manifest(host, call, run, &cancel, &folder).await?;
    if manifest.provider != "github" {
        bail!("invalid_arguments: this pull belongs to another provider");
    }
    let name = credential_name(q.credential.as_deref());
    let credential = match credential(host, Some(&name)).await? {
        Ok(credential) => credential,
        Err(refusal) => return Ok(refusal),
    };
    let store = host.store();
    let agent = run["agent_id"].as_str().unwrap_or_default();
    match authorize_write(
        store,
        &credential,
        agent,
        &manifest.repo,
        Some(&q.branch),
        rules::Operation::Write,
    )
    .await?
    {
        Ok(()) => {}
        Err(deny) => return Ok(deny),
    }
    let subset: Option<std::collections::BTreeSet<String>> = match &q.files {
        None => None,
        Some(files) => {
            if files.is_empty() || files.len() > rules::MAX_COMMIT_FILES {
                bail!(
                    "invalid_arguments: files is 1 to {} repository paths",
                    rules::MAX_COMMIT_FILES
                );
            }
            let mut set = std::collections::BTreeSet::new();
            for file in files {
                if !rules::valid_repo_path(file) {
                    bail!("invalid_arguments: files are repository-relative paths");
                }
                set.insert(file.clone());
            }
            Some(set)
        }
    };
    let walked = walk_repo(host, call, run, &cancel, &folder).await?;
    let mut present = std::collections::BTreeSet::new();
    let mut changed = Vec::new();
    let mut total = 0u64;
    for (relative, sandbox_path, size) in walked {
        if relative == rules::manifest::MANIFEST_FILE {
            continue;
        }
        if let Some(subset) = &subset {
            if !subset.contains(&relative) {
                continue;
            }
        }
        present.insert(relative.clone());
        let Some(text) = sb_read(host, call, run, &cancel, &sandbox_path).await? else {
            bail!("{relative} disappeared while it was read; list the folder again");
        };
        let bytes = text.into_bytes();
        let sha = rules::sha1::git_blob_sha(&bytes);
        let old = manifest.files.iter().find(|file| file.path == relative);
        if old.is_some_and(|file| file.sha == sha) {
            continue;
        }
        if size > rules::MAX_COMMIT_FILE_BYTES {
            bail!("invalid_arguments: {relative} is larger than 10 MB");
        }
        total += size;
        if total > rules::MAX_COMMIT_TOTAL_BYTES {
            bail!("invalid_arguments: the change is larger than 50 MB");
        }
        changed.push(ChangedFile {
            path: relative,
            sha,
            bytes,
            before: old.map(|file| file.sha.clone()),
        });
    }
    let deleted: Vec<rules::manifest::ManifestFile> = manifest
        .files
        .iter()
        .filter(|file| {
            subset
                .as_ref()
                .is_none_or(|subset| subset.contains(&file.path))
                && !present.contains(&file.path)
        })
        .cloned()
        .collect();
    if changed.len() + deleted.len() > rules::MAX_COMMIT_FILES {
        bail!(
            "invalid_arguments: more than {} files change; use files to commit a subset",
            rules::MAX_COMMIT_FILES
        );
    }
    if changed.is_empty() && deleted.is_empty() {
        return Ok(json!({
            "status": "success",
            "output": {"committed": false, "output": "Nothing changed since the pull."},
        }));
    }
    let mut preview = String::new();
    let mut secrets = Vec::new();
    for file in &mut changed {
        let before = match &file.before {
            Some(sha) => blob_text(&credential, &manifest.repo, sha).await?,
            None => String::new(),
        };
        let after = String::from_utf8_lossy(&file.bytes).into_owned();
        let hits = if file.before.is_some() {
            rules::secret::scan_added(&before, &after)
        } else {
            rules::secret::scan(&after)
        };
        if !hits.is_empty() {
            secrets.push(json!({"path": file.path, "lines": hits}));
        }
        if preview.len() < rules::textdiff::MAX_PREVIEW_BYTES {
            preview.push_str(&rules::textdiff::preview(&file.path, &before, &after));
        }
    }
    for file in &deleted {
        let before = blob_text(&credential, &manifest.repo, &file.sha).await?;
        if preview.len() < rules::textdiff::MAX_PREVIEW_BYTES {
            preview.push_str(&rules::textdiff::preview(&file.path, &before, ""));
        }
    }
    if !secrets.is_empty() {
        return Ok(json!({
            "status": "error",
            "error_kind": "secrets_detected",
            "output": "The change adds what looks like a credential. Remove it from the listed \
                       lines and commit again; values are never echoed.",
            "paths": secrets,
        }));
    }
    let existing = ref_head(&credential, &manifest.repo, &q.branch).await?;
    let (head, head_tree) = match existing {
        Some(commit) => {
            let tree = commit_tree(&credential, &manifest.repo, &commit).await?;
            (commit, tree)
        }
        None => {
            let Some(from) = q
                .create_branch_from
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            else {
                bail!("invalid_arguments: the branch does not exist; send create_branch_from");
            };
            let commit = api(
                &credential.value,
                reqwest::Method::GET,
                &format!("/repos/{}/commits/{from}", manifest.repo),
                "",
                None,
            )
            .await?;
            let sha = commit["sha"]
                .as_str()
                .ok_or_else(|| anyhow!("GitHub returned no commit for {from}"))?
                .to_owned();
            api(
                &credential.value,
                reqwest::Method::POST,
                &format!("/repos/{}/git/refs", manifest.repo),
                "",
                Some(&json!({"ref": format!("refs/heads/{}", q.branch), "sha": sha})),
            )
            .await?;
            let tree = commit_tree(&credential, &manifest.repo, &sha).await?;
            (sha, tree)
        }
    };
    let mut rebased = false;
    if head != manifest.base_commit {
        let overlap =
            compare_files(&credential, &manifest.repo, &manifest.base_commit, &head).await?;
        let ours: std::collections::BTreeSet<&str> = changed
            .iter()
            .map(|file| file.path.as_str())
            .chain(deleted.iter().map(|file| file.path.as_str()))
            .collect();
        if overlap.iter().any(|path| ours.contains(path.as_str())) {
            return Ok(json!({
                "status": "error",
                "error_kind": "stale_base",
                "output": format!(
                    "The branch {} moved and its changes overlap this commit. Pull the branch \
                     again and redo the edit on the new base.",
                    q.branch
                ),
                "overlap": overlap,
                "next": "gh_pull",
            }));
        }
        rebased = true;
    }
    let mut entries = Vec::new();
    for file in &changed {
        let blob = create_blob(&credential, &manifest.repo, &file.bytes).await?;
        entries.push(json!({"path": file.path, "mode": "100644", "type": "blob", "sha": blob}));
    }
    for file in &deleted {
        entries
            .push(json!({"path": file.path, "mode": "100644", "type": "blob", "sha": Value::Null}));
    }
    let tree = create_tree(&credential, &manifest.repo, &head_tree, &entries).await?;
    let trailer = if message.contains("WebAgent-Session:") {
        message.to_owned()
    } else {
        format!("{message}\n\nWebAgent-Session: {}", call.sid)
    };
    let commit = create_commit(&credential, &manifest.repo, &trailer, &tree, &head).await?;
    if let Err(error) = update_branch(&credential, &manifest.repo, &q.branch, &commit).await {
        let text = error.to_string();
        if text.contains("protected") || text.contains("422") {
            return Ok(json!({
                "status": "error",
                "error_kind": "branch_protected",
                "output": format!(
                    "GitHub refused the update of {} ({text}). Commit to a new branch and open a \
                     pull request instead.",
                    q.branch
                ),
                "next": "gh_pr_create",
            }));
        }
        return Err(error);
    }
    let mut next_files: Vec<rules::manifest::ManifestFile> = manifest
        .files
        .iter()
        .filter(|old| !deleted.iter().any(|gone| gone.path == old.path))
        .filter(|old| !changed.iter().any(|new| new.path == old.path))
        .cloned()
        .collect();
    for file in &changed {
        next_files.push(rules::manifest::ManifestFile {
            path: file.path.clone(),
            sha: file.sha.clone(),
            size: file.bytes.len() as u64,
        });
    }
    next_files.sort_by(|a, b| a.path.cmp(&b.path));
    let repo_full = manifest.repo.clone();
    let next_manifest = rules::manifest::RepoManifest {
        base_commit: commit.clone(),
        branch: q.branch.clone(),
        files: next_files,
        pulled_at: now(),
        ..manifest
    };
    write_manifest(host, call, run, &cancel, &folder, &next_manifest).await?;
    let changed_paths: Vec<String> = changed.iter().map(|file| file.path.clone()).collect();
    Ok(json!({
        "status": "success",
        "output": {
            "committed": true,
            "commit": commit,
            "branch": q.branch,
            "url": format!("https://github.com/{repo_full}/commit/{commit}"),
            "changed": changed_paths,
            "deleted": deleted.iter().map(|file| file.path.clone()).collect::<Vec<_>>(),
            "rebased": rebased,
            "ci_warning": ci_warning(&changed_paths),
            "preview": preview,
        },
    }))
}

async fn branch_delete_tool(host: &dyn NativeHost, run: &Value, args: &Value) -> Result<Value> {
    let q: BranchDeleteArgs = webagent_abilities::tool_arguments::read("gh_branch_delete", args)?;
    let repo = repo_name(&q.repo)?;
    if !rules::valid_branch_name(&q.branch) {
        bail!("invalid_arguments: branch is a Git branch name");
    }
    if q.confirm != q.branch {
        bail!("invalid_arguments: confirm must equal the branch name");
    }
    let name = credential_name(q.credential.as_deref());
    let credential = match credential(host, Some(&name)).await? {
        Ok(credential) => credential,
        Err(refusal) => return Ok(refusal),
    };
    let agent = run["agent_id"].as_str().unwrap_or_default();
    match authorize_write(
        host.store(),
        &credential,
        agent,
        &repo,
        Some(&q.branch),
        rules::Operation::DeleteBranch,
    )
    .await?
    {
        Ok(()) => {}
        Err(deny) => return Ok(deny),
    }
    api(
        &credential.value,
        reqwest::Method::DELETE,
        &format!("/repos/{repo}/git/refs/heads/{}", q.branch),
        "",
        None,
    )
    .await?;
    Ok(json!({"status":"success","output":{"removed":true,"repo":repo,"branch":q.branch}}))
}

// ── Pull request and issue writes ────────────────────────────────────────────────

async fn pr_write_tool(host: &dyn NativeHost, run: &Value, args: &Value) -> Result<Value> {
    let q: PrWriteArgs = webagent_abilities::tool_arguments::read("gh_pr_write", args)?;
    let repo = repo_name(&q.repo)?;
    let name = credential_name(q.credential.as_deref());
    let credential = match credential(host, Some(&name)).await? {
        Ok(credential) => credential,
        Err(refusal) => return Ok(refusal),
    };
    let agent = run["agent_id"].as_str().unwrap_or_default();
    match authorize_write(
        host.store(),
        &credential,
        agent,
        &repo,
        None,
        rules::Operation::Write,
    )
    .await?
    {
        Ok(()) => {}
        Err(deny) => return Ok(deny),
    }
    match q.action.as_str() {
        "comment" => {
            let Some(body) = q.body.as_deref().filter(|text| !text.trim().is_empty()) else {
                bail!("missing_argument: body is required for comment");
            };
            let value = api(
                &credential.value,
                reqwest::Method::POST,
                &format!("/repos/{repo}/issues/{}/comments", q.number),
                "",
                Some(&json!({"body": body})),
            )
            .await?;
            Ok(json!({
                "status":"success",
                "output":{"commented":true,"url":value["html_url"]},
            }))
        }
        "review" => {
            let verdict = q.verdict.as_deref().unwrap_or("comment");
            let event = match verdict {
                "approve" => "APPROVE",
                "request_changes" => "REQUEST_CHANGES",
                "comment" => "COMMENT",
                other => bail!("invalid_arguments: verdict is approve, request_changes or comment, not {other}"),
            };
            let mut body = json!({"event": event});
            if let Some(text) = q.body.as_deref().filter(|text| !text.trim().is_empty()) {
                body["body"] = json!(text);
            }
            let value = api(
                &credential.value,
                reqwest::Method::POST,
                &format!("/repos/{repo}/pulls/{}/reviews", q.number),
                "",
                Some(&body),
            )
            .await?;
            Ok(json!({
                "status":"success",
                "output":{"reviewed":true,"verdict":verdict,"state":value["state"],"url":value["html_url"]},
            }))
        }
        other => bail!("action must be comment or review, not {other}"),
    }
}

async fn pr_create_tool(host: &dyn NativeHost, run: &Value, args: &Value) -> Result<Value> {
    let q: PrCreateArgs = webagent_abilities::tool_arguments::read("gh_pr_create", args)?;
    let repo = repo_name(&q.repo)?;
    if !rules::valid_branch_name(&q.head) || !rules::valid_branch_name(&q.base) {
        bail!("invalid_arguments: head and base are branch names");
    }
    let title = q.title.trim();
    if title.is_empty() || title.len() > 256 {
        bail!("invalid_arguments: title is 1 to 256 characters");
    }
    let name = credential_name(q.credential.as_deref());
    let credential = match credential(host, Some(&name)).await? {
        Ok(credential) => credential,
        Err(refusal) => return Ok(refusal),
    };
    let agent = run["agent_id"].as_str().unwrap_or_default();
    match authorize_write(
        host.store(),
        &credential,
        agent,
        &repo,
        Some(&q.head),
        rules::Operation::Write,
    )
    .await?
    {
        Ok(()) => {}
        Err(deny) => return Ok(deny),
    }
    let mut body = json!({"title": title, "head": q.head, "base": q.base});
    if let Some(text) = q.body.as_deref() {
        body["body"] = json!(text);
    }
    if q.draft == Some(true) {
        body["draft"] = json!(true);
    }
    let value = api(
        &credential.value,
        reqwest::Method::POST,
        &format!("/repos/{repo}/pulls"),
        "",
        Some(&body),
    )
    .await?;
    Ok(json!({
        "status":"success",
        "output":{"number":value["number"],"url":value["html_url"],"state":value["state"]},
    }))
}

async fn pr_merge_tool(host: &dyn NativeHost, run: &Value, args: &Value) -> Result<Value> {
    let q: PrMergeArgs = webagent_abilities::tool_arguments::read("gh_pr_merge", args)?;
    let repo = repo_name(&q.repo)?;
    let method = q.method.as_str();
    if !matches!(method, "merge" | "squash" | "rebase") {
        bail!("invalid_arguments: method is merge, squash or rebase");
    }
    let name = credential_name(q.credential.as_deref());
    let credential = match credential(host, Some(&name)).await? {
        Ok(credential) => credential,
        Err(refusal) => return Ok(refusal),
    };
    let pull = api(
        &credential.value,
        reqwest::Method::GET,
        &format!("/repos/{repo}/pulls/{}", q.number),
        "",
        None,
    )
    .await?;
    let base = pull["base"]["ref"].as_str().unwrap_or_default().to_owned();
    let head = pull["head"]["ref"].as_str().unwrap_or_default().to_owned();
    let agent = run["agent_id"].as_str().unwrap_or_default();
    match authorize_write(
        host.store(),
        &credential,
        agent,
        &repo,
        Some(&base),
        rules::Operation::Merge,
    )
    .await?
    {
        Ok(()) => {}
        Err(deny) => return Ok(deny),
    }
    if q.delete_branch == Some(true) && !head.is_empty() && !head.contains(':') {
        match authorize_write(
            host.store(),
            &credential,
            agent,
            &repo,
            Some(&head),
            rules::Operation::DeleteBranch,
        )
        .await?
        {
            Ok(()) => {}
            Err(deny) => return Ok(deny),
        }
    }
    let mut body = json!({"merge_method": method});
    if let Some(title) = q
        .commit_title
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        body["commit_title"] = json!(title);
    }
    let value = api(
        &credential.value,
        reqwest::Method::PUT,
        &format!("/repos/{repo}/pulls/{}/merge", q.number),
        "",
        Some(&body),
    )
    .await?;
    let mut removed = false;
    if q.delete_branch == Some(true) && !head.is_empty() && !head.contains(':') {
        removed = api(
            &credential.value,
            reqwest::Method::DELETE,
            &format!("/repos/{repo}/git/refs/heads/{head}"),
            "",
            None,
        )
        .await
        .is_ok();
    }
    Ok(json!({
        "status":"success",
        "output":{"merged":value["merged"],"sha":value["sha"],"message":value["message"],"branch_deleted":removed},
    }))
}

async fn issues_write_tool(host: &dyn NativeHost, run: &Value, args: &Value) -> Result<Value> {
    let q: IssuesWriteArgs = webagent_abilities::tool_arguments::read("gh_issues_write", args)?;
    let repo = repo_name(&q.repo)?;
    let name = credential_name(q.credential.as_deref());
    let credential = match credential(host, Some(&name)).await? {
        Ok(credential) => credential,
        Err(refusal) => return Ok(refusal),
    };
    let agent = run["agent_id"].as_str().unwrap_or_default();
    match authorize_write(
        host.store(),
        &credential,
        agent,
        &repo,
        None,
        rules::Operation::Write,
    )
    .await?
    {
        Ok(()) => {}
        Err(deny) => return Ok(deny),
    }
    match q.action.as_str() {
        "create" => {
            let Some(title) = q
                .title
                .as_deref()
                .map(str::trim)
                .filter(|title| !title.is_empty())
            else {
                bail!("missing_argument: title is required for create");
            };
            let mut body = json!({"title": title});
            if let Some(text) = q.body.as_deref() {
                body["body"] = json!(text);
            }
            if let Some(labels) = q.labels.as_ref().filter(|labels| !labels.is_empty()) {
                body["labels"] = json!(labels);
            }
            let value = api(
                &credential.value,
                reqwest::Method::POST,
                &format!("/repos/{repo}/issues"),
                "",
                Some(&body),
            )
            .await?;
            Ok(
                json!({"status":"success","output":{"number":value["number"],"url":value["html_url"]}}),
            )
        }
        "comment" => {
            let Some(body) = q.body.as_deref().filter(|text| !text.trim().is_empty()) else {
                bail!("missing_argument: body is required for comment");
            };
            let Some(number) = q.number else {
                bail!("missing_argument: number is required for comment");
            };
            let value = api(
                &credential.value,
                reqwest::Method::POST,
                &format!("/repos/{repo}/issues/{number}/comments"),
                "",
                Some(&json!({"body": body})),
            )
            .await?;
            Ok(json!({"status":"success","output":{"commented":true,"url":value["html_url"]}}))
        }
        "close" => {
            let Some(number) = q.number else {
                bail!("missing_argument: number is required for close");
            };
            let mut body = json!({"state": "closed"});
            if let Some(reason) = q.reason.as_deref().filter(|value| !value.trim().is_empty()) {
                body["state_reason"] = json!(if reason == "not_planned" {
                    "not_planned"
                } else {
                    "completed"
                });
            }
            let value = api(
                &credential.value,
                reqwest::Method::PATCH,
                &format!("/repos/{repo}/issues/{number}"),
                "",
                Some(&body),
            )
            .await?;
            Ok(
                json!({"status":"success","output":{"closed":value["state"] == "closed","number":number}}),
            )
        }
        other => bail!("action must be create, comment or close, not {other}"),
    }
}

async fn releases_write_tool(host: &dyn NativeHost, run: &Value, args: &Value) -> Result<Value> {
    let q: ReleasesWriteArgs = webagent_abilities::tool_arguments::read("gh_releases_write", args)?;
    let repo = repo_name(&q.repo)?;
    let tag = q.tag.trim();
    if tag.is_empty() || tag.len() > 200 || tag.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        bail!("invalid_arguments: tag is 1 to 200 characters without spaces");
    }
    let name = credential_name(q.credential.as_deref());
    let credential = match credential(host, Some(&name)).await? {
        Ok(credential) => credential,
        Err(refusal) => return Ok(refusal),
    };
    let agent = run["agent_id"].as_str().unwrap_or_default();
    match authorize_write(
        host.store(),
        &credential,
        agent,
        &repo,
        None,
        rules::Operation::Write,
    )
    .await?
    {
        Ok(()) => {}
        Err(deny) => return Ok(deny),
    }
    let mut body = json!({"tag_name": tag});
    if let Some(target) = q.target.as_deref().filter(|value| !value.trim().is_empty()) {
        body["target_commitish"] = json!(target);
    }
    if let Some(name) = q.name.as_deref() {
        body["name"] = json!(name);
    }
    if let Some(text) = q.body.as_deref() {
        body["body"] = json!(text);
    }
    if q.draft == Some(true) {
        body["draft"] = json!(true);
    }
    if q.prerelease == Some(true) {
        body["prerelease"] = json!(true);
    }
    let value = api(
        &credential.value,
        reqwest::Method::POST,
        &format!("/repos/{repo}/releases"),
        "",
        Some(&body),
    )
    .await?;
    Ok(json!({
        "status":"success",
        "output":{"tag":value["tag_name"],"url":value["html_url"],"draft":value["draft"]},
    }))
}

async fn repo_create_tool(host: &dyn NativeHost, run: &Value, args: &Value) -> Result<Value> {
    let q: RepoCreateArgs = webagent_abilities::tool_arguments::read("gh_repo_create", args)?;
    let name = q.name.trim();
    if name.is_empty()
        || name.len() > 100
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        bail!("invalid_arguments: name is 1 to 100 letters, digits, -, _ or .");
    }
    let credential = match credential(host, q.credential.as_deref()).await? {
        Ok(credential) => credential,
        Err(refusal) => return Ok(refusal),
    };
    let agent = run["agent_id"].as_str().unwrap_or_default();
    let grants = load_grants(host.store()).await?;
    let check = rules::Check {
        provider: "github",
        credential: Some(&credential.name),
        repo: None,
        repo_id: None,
        branch: None,
        operation: rules::Operation::CreateRepo,
        agent,
        now: now(),
    };
    if let Err(deny) = rules::authorize(&grants, &check) {
        return Ok(json!({
            "status": "error",
            "error_kind": "not_authorized",
            "output": format!(
                "{} Creating a repository needs a whole-account grant with create repositories \
                 ticked. Ask the user with gh_access_write action request.",
                deny.message()
            ),
            "next": "gh_access_write",
            "suggested": {"scope_kind": "account", "access": "read_write"},
        }));
    }
    let mut body = json!({"name": name});
    if let Some(description) = q.description.as_deref() {
        body["description"] = json!(description);
    }
    if q.private == Some(true) {
        body["private"] = json!(true);
    }
    let path = match q
        .org
        .as_deref()
        .map(str::trim)
        .filter(|org| !org.is_empty())
    {
        Some(org) => format!("/orgs/{org}/repos"),
        None => "/user/repos".to_owned(),
    };
    let value = api(
        &credential.value,
        reqwest::Method::POST,
        &path,
        "",
        Some(&body),
    )
    .await?;
    Ok(json!({
        "status":"success",
        "output":{
            "repo":value["full_name"],
            "url":value["html_url"],
            "private":value["private"],
        },
    }))
}
