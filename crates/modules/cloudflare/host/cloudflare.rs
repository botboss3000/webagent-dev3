//! Root adapter for the Cloudflare ability: the caller's own vault token, requests only to
//! `api.cloudflare.com`, account choice, Pages reads and sandbox snippet edits.
//!
//! Rules (paths, envelopes, redaction, account choice, snippet insertion) live in
//! `webagent_cloudflare` and are tested without a Cloudflare account. This file compiles
//! into the main binary and never places the token in a result, an error or a log.

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio_util::sync::CancellationToken;
use webagent_cloudflare as rules;
use webagent_native_tools::{Call, NativeHost};

/// Tools this adapter runs; each has its folder under the ability.
pub const TOOLS: &[&str] = rules::TOOLS;

/// Argument types of this family's tools, checked against their tool.json by the crate test.
pub const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] = &[
    webagent_abilities::argument_type!("cf_connect", ConnectArgs),
    webagent_abilities::argument_type!("cf_account_summary", SummaryArgs),
    webagent_abilities::argument_type!("cf_pages_list", ListArgs),
    webagent_abilities::argument_type!("cf_pages_get", GetArgs),
    webagent_abilities::argument_type!("cf_pages_deployments", DeploymentsArgs),
    webagent_abilities::argument_type!("cf_embed_snippet", EmbedArgs),
];

const USER_AGENT: &str = "WebAgent-v3/1.0 (+https://webagent.live)";
/// The largest response body read from Cloudflare.
const MAX_BODY: usize = 8 * 1024 * 1024;
/// The state cache key prefix, in the caller's own store.
const STATE: &str = "cloudflare:state:";

/// The ability's limits (`abilities/Developer/cloudflare/limits.json`), read on every call
/// so an edit applies at the next one.
///
/// # Errors
/// When the file is missing or a limit used here is not a whole number.
fn limits() -> Result<Value> {
    let root = webagent_abilities::tool_definitions::root()
        .ok_or_else(|| anyhow!("Cloudflare limits unavailable"))?;
    let path = root.join("Developer/cloudflare/limits.json");
    let limits: Value = serde_json::from_slice(
        &std::fs::read(&path)
            .with_context(|| format!("Cloudflare limits unavailable: {}", path.display()))?,
    )
    .context("Cloudflare limits invalid")?;
    for key in [
        "snippet_max_bytes",
        "embed_max_files",
        "embed_max_depth",
        "embed_max_diff_bytes",
    ] {
        if limits[key].as_u64().is_none() {
            bail!("Cloudflare limit {key} must be a whole number");
        }
    }
    Ok(limits)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectArgs {
    #[serde(default)]
    credential: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SummaryArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    project: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeploymentsArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    project: String,
    #[serde(default)]
    env: Option<String>,
    #[serde(default)]
    page: Option<u64>,
    #[serde(default)]
    per_page: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmbedArgs {
    folder: String,
    snippet: String,
    #[serde(default)]
    placement: Option<String>,
    #[serde(default)]
    pages: Option<String>,
}

/// Whether this adapter runs `name`.
#[must_use]
pub fn owns(name: &str) -> bool {
    TOOLS.contains(&name)
}

/// Run one Cloudflare tool under fresh run authority at `call`'s position.
pub async fn execute(
    host: &dyn NativeHost,
    call: Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let run = host.authorize(call, name, args, &cancel).await?;
    match name {
        "cf_connect" => connect(host, args).await,
        "cf_account_summary" => summary(host, args).await,
        "cf_pages_list" => pages_list(host, args).await,
        "cf_pages_get" => pages_get(host, args).await,
        "cf_pages_deployments" => pages_deployments(host, args).await,
        "cf_embed_snippet" => embed(host, call, &run, args, cancel).await,
        _ => Err(anyhow!("Unknown Cloudflare tool")),
    }
}

/// One resolved credential. The value never leaves this module except as a request header.
struct Credential {
    name: String,
    value: String,
    revision: u64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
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
        .ok_or_else(|| anyhow!("Cloudflare client unavailable"))
}

/// What a tool returns when the credential is missing or unusable.
fn credential_refusal(kind: &str, name: &str, detail: &str) -> Value {
    json!({
        "status": "error",
        "error_kind": kind,
        "output": format!(
            "{detail} Store a Cloudflare API token as credential \"{name}\": call request_credential \
             with name \"{name}\", origin \"{}\", label \"Cloudflare API token\" and \
             create_url \"https://dash.cloudflare.com/profile/api-tokens\". Use a scoped API \
             token, never a Global API Key.",
            rules::CREDENTIAL_ORIGIN
        ),
        "credential": name,
        "next": "request_credential"
    })
}

/// The caller's credential, resolved only in an owner-private conversation.
async fn credential(
    host: &dyn NativeHost,
    requested: Option<&str>,
) -> Result<std::result::Result<Credential, Value>> {
    let name = requested
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(rules::DEFAULT_CREDENTIAL)
        .to_owned();
    if !webagent_native_tools::vault::valid_name(&name) {
        bail!("credential must be 1 to 64 letters, digits, \"_\" or \"-\"");
    }
    let store = host.store();
    if host.actor() != store.current_user_id() {
        bail!("Use an owner-private conversation for your Cloudflare credential");
    }
    let record = store
        .get(&format!("core_vault:{name}"))
        .await?
        .unwrap_or(Value::Null);
    let value = record["value"]
        .as_str()
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let Some(value) = value else {
        return Ok(Err(credential_refusal(
            "credential_missing",
            &name,
            &format!("No credential named \"{name}\" is stored."),
        )));
    };
    let origin = record["origin"].as_str().unwrap_or_default();
    if origin != rules::CREDENTIAL_ORIGIN {
        return Ok(Err(credential_refusal(
            "credential_rejected",
            &name,
            &format!(
                "Credential \"{name}\" was saved for a different origin (\"{}\").",
                rules::redact(origin, &value)
            ),
        )));
    }
    if rules::global_key_shaped(&value) {
        return Ok(Err(credential_refusal(
            "credential_rejected",
            &name,
            "That value looks like a Global API Key, which is never used here.",
        )));
    }
    Ok(Ok(Credential {
        revision: record["revision"].as_u64().unwrap_or(0),
        name,
        value,
    }))
}

/// One authenticated conversation with the Cloudflare API.
struct Api {
    token: String,
}

impl Api {
    fn new(token: &str) -> Self {
        Self {
            token: token.to_owned(),
        }
    }

    /// Make one request and return the whole validated envelope.
    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &str,
        body: Option<&Value>,
    ) -> Result<Value> {
        let url = format!("{}{}{path}{query}", rules::API_ORIGIN, rules::API_PREFIX);
        let mut request = client()?
            .request(method, url)
            .header(
                reqwest::header::AUTHORIZATION,
                format!("Bearer {}", self.token),
            )
            .header(reqwest::header::ACCEPT, "application/json");
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().await.map_err(|error| {
            anyhow!(
                "Cloudflare request failed: {}",
                rules::redact(&error.to_string(), &self.token)
            )
        })?;
        let status = response.status();
        if response
            .content_length()
            .is_some_and(|length| length as usize > MAX_BODY)
        {
            bail!("Cloudflare response is larger than {MAX_BODY} bytes");
        }
        let bytes = response.bytes().await.map_err(|error| {
            anyhow!(
                "Cloudflare response failed: {}",
                rules::redact(&error.to_string(), &self.token)
            )
        })?;
        if bytes.len() > MAX_BODY {
            bail!("Cloudflare response is larger than {MAX_BODY} bytes");
        }
        rules::envelope_object(&bytes, &self.token).map_err(|failure| {
            let message = failure.message.clone();
            if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                anyhow!("rate_limited: Cloudflare asked to slow down; retry later ({message})")
            } else if status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::FORBIDDEN
            {
                anyhow!(
                    "credential_rejected: the token is invalid or lacks a permission ({message})"
                )
            } else {
                anyhow!("Cloudflare API error {}: {message}", failure.code)
            }
        })
    }

    async fn get(&self, path: &str, query: &str) -> Result<Value> {
        self.call(reqwest::Method::GET, path, query, None).await
    }
}

/// The accounts a credential reaches, cached by credential revision in the caller's store.
async fn accounts(
    host: &dyn NativeHost,
    api: &Api,
    credential: &Credential,
) -> Result<Vec<rules::Account>> {
    let key = format!("{STATE}{}", credential.name);
    let cached = host.store().get(&key).await?.unwrap_or(Value::Null);
    if cached["revision"].as_u64() == Some(credential.revision) {
        let accounts = rules::read_accounts(&cached["accounts"]);
        if !accounts.is_empty() {
            return Ok(accounts);
        }
    }
    let envelope = api.get(rules::accounts_path(), "").await?;
    let accounts = rules::read_accounts(&envelope["result"]);
    let listed: Vec<Value> = accounts
        .iter()
        .map(|account| json!({"id": account.id, "name": account.name}))
        .collect();
    host.store()
        .put(
            &key,
            &json!({
                "revision": credential.revision,
                "status": cached["status"],
                "accounts": listed,
                "checked_at": now()
            }),
        )
        .await?;
    Ok(accounts)
}

/// The account a call acts on, or the reply naming the choices.
async fn account(
    host: &dyn NativeHost,
    api: &Api,
    credential: &Credential,
    requested: Option<&str>,
) -> Result<std::result::Result<rules::Account, Value>> {
    let accounts = accounts(host, api, credential).await?;
    match rules::choose_account(&accounts, requested) {
        Ok(account) => Ok(Ok(account)),
        Err(error) => Ok(Err(json!({
            "status": "error",
            "error_kind": "account_required",
            "output": format!("{error}"),
            "accounts": accounts
                .iter()
                .map(|account| json!({"id": account.id, "name": account.name}))
                .collect::<Vec<_>>()
        }))),
    }
}

async fn connect(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: ConnectArgs = webagent_abilities::tool_arguments::read("cf_connect", args)?;
    let credential = match credential(host, args.credential.as_deref()).await? {
        Ok(credential) => credential,
        Err(reply) => return Ok(reply),
    };
    let api = Api::new(&credential.value);
    let verify = api.get(rules::verify_path(), "").await?;
    let listed = api.get(rules::accounts_path(), "").await?;
    let accounts = rules::read_accounts(&listed["result"]);
    let status = verify["status"].as_str().unwrap_or("unknown").to_owned();
    let listed: Vec<Value> = accounts
        .iter()
        .map(|account| json!({"id": account.id, "name": account.name}))
        .collect();
    host.store()
        .put(
            &format!("{STATE}{}", credential.name),
            &json!({
                "revision": credential.revision,
                "status": status,
                "accounts": listed,
                "checked_at": now()
            }),
        )
        .await?;
    let selected = if accounts.len() == 1 {
        json!(accounts[0].id)
    } else {
        Value::Null
    };
    Ok(json!({
        "status": "success",
        "output": {
            "credential": credential.name,
            "token_status": status,
            "accounts": listed,
            "account_id": selected,
            "next": if accounts.len() > 1 {
                "Pass account_id (or an account name) to account tools."
            } else {
                "Saved the account in this credential's state."
            }
        }
    }))
}

fn total(envelope: &Value) -> usize {
    envelope["result_info"]["total_count"]
        .as_u64()
        .map(|count| count as usize)
        .or_else(|| envelope["result"].as_array().map(Vec::len))
        .unwrap_or(0)
}

fn buckets(envelope: &Value) -> usize {
    envelope["result"]["buckets"]
        .as_array()
        .map(Vec::len)
        .or_else(|| envelope["result"].as_array().map(Vec::len))
        .unwrap_or(0)
}

/// One summary section: its count, or why it could not be read.
fn section(result: Result<Value>, count: fn(&Value) -> usize) -> Value {
    match result {
        Ok(envelope) => json!({"count": count(&envelope)}),
        Err(error) => json!({"error": format!("{error}")}),
    }
}

async fn summary(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: SummaryArgs = webagent_abilities::tool_arguments::read("cf_account_summary", args)?;
    let credential = match credential(host, args.credential.as_deref()).await? {
        Ok(credential) => credential,
        Err(reply) => return Ok(reply),
    };
    let api = Api::new(&credential.value);
    let account = match account(host, &api, &credential, args.account_id.as_deref()).await? {
        Ok(account) => account,
        Err(reply) => return Ok(reply),
    };
    let id = account.id.clone();
    let pages_path = rules::pages_projects_path(&id)?;
    let workers = format!("/accounts/{id}/workers/scripts");
    let zones = format!(
        "/zones{}",
        rules::query(&[("account.id", &id), ("per_page", "1")])
    );
    let kv = format!("/accounts/{id}/storage/kv/namespaces?per_page=1");
    let r2 = format!("/accounts/{id}/r2/buckets");
    let d1 = format!("/accounts/{id}/d1/database?per_page=1");
    let (pages, workers, zones, kv, r2, d1) = tokio::join!(
        api.get(&pages_path, "?per_page=1"),
        api.get(&workers, ""),
        api.get(&zones, ""),
        api.get(&kv, ""),
        api.get(&r2, ""),
        api.get(&d1, ""),
    );
    Ok(json!({
        "status": "success",
        "output": {
            "account": {"id": account.id, "name": account.name},
            "pages_projects": section(pages, total),
            "workers_scripts": section(workers, total),
            "zones": section(zones, total),
            "kv_namespaces": section(kv, total),
            "r2_buckets": section(r2, buckets),
            "d1_databases": section(d1, total)
        }
    }))
}

fn branch(deployment: &Value) -> Value {
    let branch = deployment["deployment_trigger"]["metadata"]["branch"]
        .as_str()
        .or_else(|| deployment["branch"].as_str());
    branch.map_or(Value::Null, |branch| json!(branch))
}

fn stage(deployment: &Value) -> Value {
    let status = deployment["latest_stage"]["status"]
        .as_str()
        .or_else(|| {
            deployment["stages"]
                .as_array()
                .and_then(|stages| stages.last())
                .and_then(|stage| stage["status"].as_str())
        })
        .unwrap_or_default();
    json!(status)
}

fn compact_deployment(deployment: &Value) -> Value {
    json!({
        "id": deployment["id"],
        "short_id": deployment["short_id"],
        "url": deployment["url"],
        "environment": deployment["environment"],
        "branch": branch(deployment),
        "created_on": deployment["created_on"],
        "stage": stage(deployment)
    })
}

fn compact_project(project: &Value) -> Value {
    let source = project["source"]["type"]
        .as_str()
        .map_or_else(|| json!("direct_upload"), |source| json!(source));
    let latest = if project["latest_deployment"].is_object() {
        compact_deployment(&project["latest_deployment"])
    } else {
        Value::Null
    };
    json!({
        "name": project["name"],
        "subdomain": project["subdomain"],
        "domains": project["domains"],
        "production_branch": project["production_branch"],
        "created_on": project["created_on"],
        "source": source,
        "latest_deployment": latest
    })
}

/// Resolve the credential and account a Pages tool acts on.
async fn pages_scope(
    host: &dyn NativeHost,
    credential_name: Option<&str>,
    account_id: Option<&str>,
) -> Result<std::result::Result<(Credential, Api, rules::Account), Value>> {
    let credential = match credential(host, credential_name).await? {
        Ok(credential) => credential,
        Err(reply) => return Ok(Err(reply)),
    };
    let api = Api::new(&credential.value);
    let account = match account(host, &api, &credential, account_id).await? {
        Ok(account) => account,
        Err(reply) => return Ok(Err(reply)),
    };
    Ok(Ok((credential, api, account)))
}

async fn pages_list(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: ListArgs = webagent_abilities::tool_arguments::read("cf_pages_list", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let path = rules::pages_projects_path(&account.id)?;
    let envelope = api.get(&path, "?per_page=100").await?;
    let projects: Vec<Value> = envelope["result"]
        .as_array()
        .into_iter()
        .flatten()
        .map(compact_project)
        .collect();
    Ok(json!({
        "status": "success",
        "output": {
            "account": {"id": account.id, "name": account.name},
            "projects": projects,
            "total_count": total(&envelope),
            "truncated": total(&envelope) > projects.len()
        }
    }))
}

async fn pages_get(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: GetArgs = webagent_abilities::tool_arguments::read("cf_pages_get", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let project_path = rules::pages_project_path(&account.id, &args.project)?;
    let deployments_path = rules::pages_deployments_path(&account.id, &args.project)?;
    let (project, deployments) = tokio::join!(
        api.get(&project_path, ""),
        api.get(&deployments_path, "?per_page=10"),
    );
    let project = project?;
    let deployments = deployments?;
    let latest: Vec<Value> = deployments["result"]
        .as_array()
        .into_iter()
        .flatten()
        .map(compact_deployment)
        .collect();
    Ok(json!({
        "status": "success",
        "output": {
            "account": {"id": account.id, "name": account.name},
            "project": compact_project(&project["result"]),
            "deployments": latest
        }
    }))
}

async fn pages_deployments(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: DeploymentsArgs =
        webagent_abilities::tool_arguments::read("cf_pages_deployments", args)?;
    if let Some(env) = args.env.as_deref() {
        if !matches!(env, "production" | "preview") {
            bail!("env must be production or preview");
        }
    }
    let page = args.page.unwrap_or(1).clamp(1, 1000);
    let per_page = args.per_page.unwrap_or(10).clamp(1, 50);
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let path = rules::pages_deployments_path(&account.id, &args.project)?;
    let page_text = page.to_string();
    let per_page_text = per_page.to_string();
    let mut pairs: Vec<(&str, &str)> = vec![("page", &page_text), ("per_page", &per_page_text)];
    if let Some(env) = args.env.as_deref() {
        pairs.push(("env", env));
    }
    let envelope = api.get(&path, &rules::query(&pairs)).await?;
    let deployments: Vec<Value> = envelope["result"]
        .as_array()
        .into_iter()
        .flatten()
        .map(compact_deployment)
        .collect();
    Ok(json!({
        "status": "success",
        "output": {
            "account": {"id": account.id, "name": account.name},
            "project": args.project,
            "deployments": deployments,
            "total_count": total(&envelope),
            "page": page,
            "per_page": per_page
        }
    }))
}

/// A folder argument relative to the sandbox, refusing escapes and the read-only saved tree.
fn sandbox_folder(folder: &str) -> Result<String> {
    let folder = folder.trim();
    if folder.starts_with('/') {
        bail!("folder must be relative to this conversation's sandbox");
    }
    let trimmed = folder.trim_matches('/');
    if trimmed.is_empty() || trimmed == "." {
        return Ok(String::new());
    }
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.iter().any(|part| {
        part.is_empty()
            || *part == "."
            || *part == ".."
            || part.chars().any(|c| c.is_control() || c == '\\')
    }) {
        bail!("folder must be a plain relative path inside the sandbox");
    }
    if parts[0] == "saved" {
        bail!("saved/ holds the agent's saved elements and is read-only");
    }
    Ok(trimmed.to_owned())
}

fn join_path(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// Every file beneath `folder` as (path relative to the folder, sandbox path).
async fn walk(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    cancel: &CancellationToken,
    folder: &str,
    max_depth: usize,
    max_files: usize,
) -> Result<Vec<(String, String)>> {
    let mut files = Vec::new();
    let mut stack = vec![(folder.to_owned(), String::new(), 0usize)];
    while let Some((path, prefix, depth)) = stack.pop() {
        if depth > max_depth {
            bail!("folder nests deeper than {max_depth} levels");
        }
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
        if response["output"]["truncated"] == true {
            bail!("A folder holds more than 500 entries; move the site into smaller folders");
        }
        for entry in response["output"]["entries"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let Some(name) = entry["name"].as_str() else {
                continue;
            };
            let relative = if prefix.is_empty() {
                name.to_owned()
            } else {
                format!("{prefix}/{name}")
            };
            let child = join_path(&path, name);
            match entry["kind"].as_str().unwrap_or_default() {
                "folder" => stack.push((child, relative, depth + 1)),
                "file" => {
                    if files.len() == max_files {
                        bail!(
                            "More than {max_files} files under this folder; narrow the pages glob"
                        );
                    }
                    files.push((relative, child));
                }
                _ => {}
            }
        }
    }
    files.sort();
    Ok(files)
}

async fn embed(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let args: EmbedArgs = webagent_abilities::tool_arguments::read("cf_embed_snippet", args)?;
    let folder = sandbox_folder(&args.folder)?;
    let placement = rules::placement(args.placement.as_deref())?;
    let limits = limits()?;
    let max_snippet = limits["snippet_max_bytes"].as_u64().unwrap_or(65536) as usize;
    if args.snippet.len() > max_snippet {
        bail!("snippet must be at most {max_snippet} bytes");
    }
    let max_files = limits["embed_max_files"].as_u64().unwrap_or(2000) as usize;
    let max_depth = limits["embed_max_depth"].as_u64().unwrap_or(12) as usize;
    let max_diff = limits["embed_max_diff_bytes"].as_u64().unwrap_or(32768) as usize;
    let pattern = args
        .pages
        .as_deref()
        .map(str::trim)
        .filter(|pattern| !pattern.is_empty())
        .unwrap_or("**/*.html");
    if pattern.len() > 200 {
        bail!("pages glob must be at most 200 characters");
    }
    // The helper reaches the sandbox only when this agent may use sandbox_file now.
    if host
        .dependency(call.sid, run, "sandbox_file")
        .await
        .is_err()
    {
        return Ok(json!({
            "status": "denied",
            "output": "cf_embed_snippet edits sandbox files through sandbox_file, which this agent cannot use now"
        }));
    }
    let files = walk(host, call, run, &cancel, &folder, max_depth, max_files).await?;
    let matched: Vec<(String, String)> = files
        .into_iter()
        .filter(|(relative, _)| rules::glob_match(pattern, relative))
        .collect();
    let mut changed = Vec::new();
    let mut skipped = Vec::new();
    let mut unchanged = 0usize;
    let mut diff = String::new();
    let mut diff_cut = false;
    for (relative, path) in matched {
        let request = json!({"action": "read", "path": path});
        let response = host
            .worker("sandbox_file", &request, call.sid, run, cancel.clone())
            .await?;
        if response["status"] != "success" {
            skipped.push(json!({
                "path": relative,
                "reason": response["output"].as_str().unwrap_or("read failed")
            }));
            continue;
        }
        if response["truncated"] == true {
            skipped.push(json!({"path": relative, "reason": "larger than one sandbox read"}));
            continue;
        }
        let Some(before) = response["output"].as_str() else {
            skipped.push(json!({"path": relative, "reason": "not UTF-8 text"}));
            continue;
        };
        match rules::insert_snippet(before, &args.snippet, &placement)? {
            None => unchanged += 1,
            Some(after) => {
                let write = json!({"action": "write", "path": path, "content": after});
                let written = host
                    .worker("sandbox_file", &write, call.sid, run, cancel.clone())
                    .await?;
                if written["status"] != "success" {
                    skipped.push(json!({
                        "path": relative,
                        "reason": written["output"].as_str().unwrap_or("write failed")
                    }));
                    continue;
                }
                if !diff_cut {
                    let hunk = rules::unified_diff(&join_path(&folder, &relative), before, &after);
                    if diff.len() + hunk.len() > max_diff {
                        diff_cut = true;
                    } else {
                        diff.push_str(&hunk);
                    }
                }
                changed.push(relative);
            }
        }
    }
    Ok(json!({
        "status": "success",
        "output": {
            "folder": folder,
            "matched": changed.len() + unchanged + skipped.len(),
            "changed": changed,
            "unchanged": unchanged,
            "skipped": skipped,
            "diff": diff,
            "diff_truncated": diff_cut
        }
    }))
}
