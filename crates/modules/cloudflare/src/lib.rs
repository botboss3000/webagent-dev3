//! Cloudflare ability rules shared by the root adapter: API paths, response envelopes,
//! credential shape checks, account choice and HTML snippet insertion.
//!
//! Nothing here reaches the network, the vault or the sandbox. The adapter in
//! `host/cloudflare.rs` compiles into the main binary and calls these rules, so every one
//! of them is covered by ordinary tests without a Cloudflare account.

use anyhow::{anyhow, bail, Result};
use serde_json::Value;

pub mod pages;
pub mod storage;
pub mod workers;

/// The ability id and tool folder group.
pub const ABILITY: &str = "cloudflare";
/// The vault name used when a call names no credential.
pub const DEFAULT_CREDENTIAL: &str = "cloudflare";
/// The only origin a Cloudflare credential may be stored for.
pub const CREDENTIAL_ORIGIN: &str = "https://api.cloudflare.com";
/// The client origin every request goes to; nothing else is reachable.
pub const API_ORIGIN: &str = "https://api.cloudflare.com";
/// The API version prefix below [`API_ORIGIN`].
pub const API_PREFIX: &str = "/client/v4";

/// Tools this ability serves.
pub const TOOLS: &[&str] = &[
    "cf_connect",
    "cf_account_summary",
    "cf_pages_list",
    "cf_pages_get",
    "cf_pages_deployments",
    "cf_embed_snippet",
    "cf_pages_create",
    "cf_pages_deploy",
    "cf_pages_rollback",
    "cf_pages_delete_deployment",
    "cf_pages_domains",
    "cf_pages_domain_add",
    "cf_pages_domain_remove",
    "cf_pages_env",
    "cf_pages_env_set",
    "cf_pages_env_unset",
    "cf_pages_delete",
    "cf_workers_list",
    "cf_workers_get",
    "cf_workers_pull",
    "cf_workers_create",
    "cf_workers_deploy",
    "cf_workers_versions",
    "cf_workers_rollback",
    "cf_workers_routes",
    "cf_workers_route_add",
    "cf_workers_route_remove",
    "cf_workers_domains",
    "cf_workers_domain_add",
    "cf_workers_domain_remove",
    "cf_workers_subdomain",
    "cf_workers_cron",
    "cf_workers_cron_set",
    "cf_workers_delete",
    "cf_secret_set",
    "cf_secret_list",
    "cf_secret_delete",
    "cf_zones_list",
    "cf_dns_list",
    "cf_dns_upsert",
    "cf_dns_delete",
    "cf_cache_purge_urls",
    "cf_cache_purge_all",
    "cf_kv_namespaces",
    "cf_kv_create_namespace",
    "cf_kv_delete_namespace",
    "cf_kv_keys",
    "cf_kv_get",
    "cf_kv_put",
    "cf_kv_delete",
    "cf_d1_databases",
    "cf_d1_create",
    "cf_d1_delete",
    "cf_d1_query",
    "cf_d1_execute",
    "cf_queues",
    "cf_queue_create",
    "cf_queue_delete",
    "cf_queue_send",
    "cf_r2_buckets",
    "cf_r2_create_bucket",
    "cf_r2_delete_bucket",
];

fn resource_id(id: &str) -> Result<()> {
    if !valid_version_id(id) {
        bail!("Invalid Cloudflare resource ID");
    }
    Ok(())
}

/// `/zones/{zone}`.
pub fn zone_path(zone: &str) -> Result<String> {
    if !valid_zone(zone) {
        bail!("Invalid Cloudflare zone ID");
    }
    Ok(format!("/zones/{zone}"))
}

/// `/zones/{zone}/dns_records`.
pub fn dns_records_path(zone: &str) -> Result<String> {
    Ok(format!("{}/dns_records", zone_path(zone)?))
}

/// `/zones/{zone}/dns_records/{id}`.
pub fn dns_record_path(zone: &str, id: &str) -> Result<String> {
    resource_id(id)?;
    Ok(format!("{}/{id}", dns_records_path(zone)?))
}

/// `/zones/{zone}/purge_cache`.
pub fn purge_cache_path(zone: &str) -> Result<String> {
    Ok(format!("{}/purge_cache", zone_path(zone)?))
}

/// `/accounts/{account}/storage/kv/namespaces`.
pub fn kv_namespaces_path(account: &str) -> Result<String> {
    account_path(account, "/storage/kv/namespaces")
}

/// `/accounts/{account}/storage/kv/namespaces/{id}`.
pub fn kv_namespace_path(account: &str, id: &str) -> Result<String> {
    resource_id(id)?;
    Ok(format!("{}/{id}", kv_namespaces_path(account)?))
}

/// `/accounts/{account}/storage/kv/namespaces/{id}/keys`.
pub fn kv_keys_path(account: &str, id: &str) -> Result<String> {
    Ok(format!("{}/keys", kv_namespace_path(account, id)?))
}

/// `/accounts/{account}/storage/kv/namespaces/{id}/values/{key}`.
pub fn kv_value_path(account: &str, id: &str, key: &str) -> Result<String> {
    if !storage::valid_kv_key(key) {
        bail!("Invalid KV key");
    }
    Ok(format!(
        "{}/values/{}",
        kv_namespace_path(account, id)?,
        encode_component(key)
    ))
}

/// `/accounts/{account}/d1/database`.
pub fn d1_databases_path(account: &str) -> Result<String> {
    account_path(account, "/d1/database")
}

/// `/accounts/{account}/d1/database/{id}`.
pub fn d1_database_path(account: &str, id: &str) -> Result<String> {
    resource_id(id)?;
    Ok(format!("{}/{id}", d1_databases_path(account)?))
}

/// `/accounts/{account}/d1/database/{id}/query`.
pub fn d1_query_path(account: &str, id: &str) -> Result<String> {
    Ok(format!("{}/query", d1_database_path(account, id)?))
}

/// `/accounts/{account}/queues`.
pub fn queues_path(account: &str) -> Result<String> {
    account_path(account, "/queues")
}

/// `/accounts/{account}/queues/{id}`.
pub fn queue_path(account: &str, id: &str) -> Result<String> {
    resource_id(id)?;
    Ok(format!("{}/{id}", queues_path(account)?))
}

/// `/accounts/{account}/queues/{id}/messages`.
pub fn queue_messages_path(account: &str, id: &str) -> Result<String> {
    Ok(format!("{}/messages", queue_path(account, id)?))
}

/// `/accounts/{account}/r2/buckets`.
pub fn r2_buckets_path(account: &str) -> Result<String> {
    account_path(account, "/r2/buckets")
}

/// `/accounts/{account}/r2/buckets/{name}`.
pub fn r2_bucket_path(account: &str, name: &str) -> Result<String> {
    if !storage::valid_bucket(name) {
        bail!("Invalid R2 bucket name");
    }
    Ok(format!("{}/{name}", r2_buckets_path(account)?))
}

/// Whether `zone` is a 32-character hexadecimal zone ID.
#[must_use]
pub fn valid_zone(zone: &str) -> bool {
    zone.len() == 32 && zone.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Whether `id` could be a Cloudflare version or deployment ID (hex and hyphens).
#[must_use]
pub fn valid_version_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
}

fn account_path(account: &str, tail: &str) -> Result<String> {
    if !valid_account(account) {
        bail!("Invalid Cloudflare account ID");
    }
    Ok(format!("/accounts/{account}{tail}"))
}

/// `/accounts/{account}/workers/scripts`.
pub fn workers_scripts_path(account: &str) -> Result<String> {
    account_path(account, "/workers/scripts")
}

/// `/accounts/{account}/workers/scripts/{script}`.
pub fn worker_script_path(account: &str, script: &str) -> Result<String> {
    let base = workers_scripts_path(account)?;
    if !workers::valid_script_name(script) {
        bail!("Invalid Worker script name");
    }
    Ok(format!("{base}/{script}"))
}

/// A script setting path: `/accounts/{account}/workers/scripts/{script}/{tail}`.
pub fn worker_path(account: &str, script: &str, tail: &str) -> Result<String> {
    if !tail
        .trim_matches('/')
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'/')
        || tail.is_empty()
    {
        bail!("Invalid Worker path");
    }
    Ok(format!(
        "{}/{}",
        worker_script_path(account, script)?,
        tail.trim_matches('/')
    ))
}

/// `/accounts/{account}/workers/scripts/{script}/secrets/{secret}`.
pub fn worker_secret_path(account: &str, script: &str, secret: &str) -> Result<String> {
    if !valid_env_name(secret) {
        bail!("Invalid secret name");
    }
    Ok(format!(
        "{}/secrets/{secret}",
        worker_script_path(account, script)?
    ))
}

/// A secret binding name: a JavaScript identifier.
#[must_use]
pub fn valid_env_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// `/zones/{zone}/workers/routes/{id}`.
pub fn zone_route_path(zone: &str, id: &str) -> Result<String> {
    if !valid_version_id(id) {
        bail!("Invalid route ID");
    }
    Ok(format!("{}/{id}", zone_routes_path(zone)?))
}

/// `/accounts/{account}/workers/domains/{id}`.
pub fn worker_domain_path(account: &str, id: &str) -> Result<String> {
    if !valid_version_id(id) {
        bail!("Invalid custom-domain ID");
    }
    Ok(format!("{}/{id}", account_worker_domains_path(account)?))
}

/// `/accounts/{account}/workers/domains`.
pub fn account_worker_domains_path(account: &str) -> Result<String> {
    account_path(account, "/workers/domains")
}

/// `/accounts/{account}/workers/subdomain`.
pub fn account_worker_subdomain_path(account: &str) -> Result<String> {
    account_path(account, "/workers/subdomain")
}

/// `/zones/{zone}/workers/routes`.
pub fn zone_routes_path(zone: &str) -> Result<String> {
    if !valid_zone(zone) {
        bail!("Invalid Cloudflare zone ID");
    }
    Ok(format!("/zones/{zone}/workers/routes"))
}

/// The longest API error text kept; longer text is cut and marked.
pub const MAX_ERROR_CHARS: usize = 500;
/// The longest snippet one embed call inserts.
pub const MAX_SNIPPET_BYTES: usize = 64 * 1024;
/// The largest account list read from one response.
pub const MAX_ACCOUNTS: usize = 50;

/// What blocked a Cloudflare API call: the API's own code and its redacted message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiFailure {
    pub code: i64,
    pub message: String,
}

impl std::fmt::Display for ApiFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.message)
    }
}

impl std::error::Error for ApiFailure {}

/// One account the token can reach.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub name: String,
}

/// Whether `account` is a 32-character hexadecimal Cloudflare account ID.
#[must_use]
pub fn valid_account(account: &str) -> bool {
    account.len() == 32 && account.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Whether `project` is a valid Pages project name (lowercase letters, digits, hyphens).
#[must_use]
pub fn valid_project(project: &str) -> bool {
    !project.is_empty()
        && project.len() <= 63
        && project
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && project
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

/// The token verification path.
#[must_use]
pub fn verify_path() -> &'static str {
    "/user/tokens/verify"
}

/// The accounts path.
#[must_use]
pub fn accounts_path() -> &'static str {
    "/accounts"
}

/// `/accounts/{account}/pages/projects`.
pub fn pages_projects_path(account: &str) -> Result<String> {
    if !valid_account(account) {
        bail!("Invalid Cloudflare account ID");
    }
    Ok(format!("/accounts/{account}/pages/projects"))
}

/// `/accounts/{account}/pages/projects/{project}`.
pub fn pages_project_path(account: &str, project: &str) -> Result<String> {
    let base = pages_projects_path(account)?;
    if !valid_project(project) {
        bail!("Invalid Pages project name");
    }
    Ok(format!("{base}/{project}"))
}

/// `/accounts/{account}/pages/projects/{project}/deployments`.
pub fn pages_deployments_path(account: &str, project: &str) -> Result<String> {
    Ok(format!(
        "{}/deployments",
        pages_project_path(account, project)?
    ))
}

/// Percent-encode one query component (unreserved bytes stay, others become `%XX`).
#[must_use]
pub fn encode_component(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// `?a=1&b=2` with each value encoded; empty when there are no pairs.
#[must_use]
pub fn query(pairs: &[(&str, &str)]) -> String {
    if pairs.is_empty() {
        return String::new();
    }
    let encoded: Vec<String> = pairs
        .iter()
        .map(|(key, value)| format!("{}={}", encode_component(key), encode_component(value)))
        .collect();
    format!("?{}", encoded.join("&"))
}

/// Whether `token` looks like a Global API Key, which this ability never accepts.
#[must_use]
pub fn global_key_shaped(token: &str) -> bool {
    token.len() == 37 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Read `{success, result, errors}` and return `result`, or the API's redacted failure.
///
/// # Errors
/// When the body is not JSON or the API reports `success: false`.
pub fn envelope(body: &[u8], secret: &str) -> Result<Value, ApiFailure> {
    envelope_object(body, secret).map(|value| value["result"].clone())
}

/// The whole validated envelope, so a caller can also read `result_info` totals.
///
/// # Errors
/// When the body is not JSON or the API reports `success: false`.
pub fn envelope_object(body: &[u8], secret: &str) -> Result<Value, ApiFailure> {
    let value: Value = serde_json::from_slice(body).map_err(|_| ApiFailure {
        code: 0,
        message: "Cloudflare returned a response that is not JSON".into(),
    })?;
    if value["success"].as_bool() == Some(true) {
        return Ok(value);
    }
    let messages: Vec<String> = value["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|error| error["message"].as_str())
        .map(|message| redact(message, secret))
        .filter(|message| !message.is_empty())
        .collect();
    Err(ApiFailure {
        code: value["errors"]
            .as_array()
            .and_then(|errors| errors.first())
            .and_then(|error| error["code"].as_i64())
            .unwrap_or(0),
        message: if messages.is_empty() {
            "Cloudflare refused the request".into()
        } else {
            messages.join("; ")
        },
    })
}

/// Remove `secret` from `text` and bound it, so an error never echoes the token.
#[must_use]
pub fn redact(text: &str, secret: &str) -> String {
    let mut redacted = text.to_owned();
    if secret.len() >= 8 {
        redacted = redacted.replace(secret, "[redacted]");
    }
    if redacted.chars().count() > MAX_ERROR_CHARS {
        let mut cut: String = redacted.chars().take(MAX_ERROR_CHARS).collect();
        cut.push('…');
        redacted = cut;
    }
    redacted
}

/// The accounts in a `/accounts` result, bounded.
#[must_use]
pub fn read_accounts(result: &Value) -> Vec<Account> {
    result
        .as_array()
        .into_iter()
        .flatten()
        .take(MAX_ACCOUNTS)
        .filter_map(|account| {
            let id = account["id"].as_str()?;
            Some(Account {
                id: id.to_owned(),
                name: account["name"].as_str().unwrap_or(id).to_owned(),
            })
        })
        .collect()
}

/// The account a call acts on: the named one, or the only one the token reaches.
///
/// # Errors
/// When the token reaches several accounts and none is named, or the named one is absent.
pub fn choose_account(accounts: &[Account], requested: Option<&str>) -> Result<Account> {
    if let Some(requested) = requested.map(str::trim).filter(|name| !name.is_empty()) {
        return accounts
            .iter()
            .find(|account| account.id == requested || account.name == requested)
            .cloned()
            .ok_or_else(|| anyhow!("{}", account_choice(accounts, Some(requested))));
    }
    match accounts {
        [only] => Ok(only.clone()),
        [] => bail!("This Cloudflare token reaches no account"),
        _ => bail!("{}", account_choice(accounts, None)),
    }
}

/// The one-line choice text listing each account by name and ID.
#[must_use]
pub fn account_choice(accounts: &[Account], rejected: Option<&str>) -> String {
    let names: Vec<String> = accounts
        .iter()
        .map(|account| format!("\"{}\" ({})", account.name, account.id))
        .collect();
    match rejected {
        Some(rejected) => format!(
            "No account \"{rejected}\" here; choose one of: {}",
            names.join(", ")
        ),
        None => format!(
            "This credential reaches {} accounts; pass account_id or a name: {}",
            accounts.len(),
            names.join(", ")
        ),
    }
}

/// Where an embed snippet goes in an HTML file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Just before `</head>`.
    HeadEnd,
    /// Just before `</body>`, or at the end of a fragment without one.
    BodyEnd,
    /// Inside the `webagent:<id>` markers, created at the body end on first use.
    Marker(String),
}

/// Read a `placement` argument: `head_end`, `body_end` (the default) or `marker:<id>`.
///
/// # Errors
/// When the value is not one of those forms or the marker id is invalid.
pub fn placement(value: Option<&str>) -> Result<Placement> {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        None | Some("body_end") => Ok(Placement::BodyEnd),
        Some("head_end") => Ok(Placement::HeadEnd),
        Some(other) => match other.strip_prefix("marker:") {
            Some(id) if valid_marker(id) => Ok(Placement::Marker(id.to_owned())),
            Some(_) => bail!("marker:<id> needs 1 to 32 lowercase letters, digits or hyphens"),
            None => bail!("placement must be body_end, head_end or marker:<id>"),
        },
    }
}

fn valid_marker(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn marker_open(id: &str) -> String {
    format!("<!-- webagent:{id} -->")
}

fn marker_close(id: &str) -> String {
    format!("<!-- /webagent:{id} -->")
}

/// The file with `snippet` added, or `None` when it already contains that exact snippet.
///
/// # Errors
/// When the snippet is empty or too large, a placement marker cannot be found, or the
/// markers exist without a usable pair.
pub fn insert_snippet(html: &str, snippet: &str, placement: &Placement) -> Result<Option<String>> {
    if snippet.trim().is_empty() || snippet.len() > MAX_SNIPPET_BYTES {
        bail!("snippet must be 1 to {MAX_SNIPPET_BYTES} bytes");
    }
    if snippet.contains('\0') {
        bail!("snippet may not contain a NUL byte");
    }
    if html.contains(snippet) {
        return Ok(None);
    }
    let inserted = match placement {
        Placement::HeadEnd => {
            let at = find_ci(html, "</head>")
                .ok_or_else(|| anyhow!("The file has no </head>; use body_end"))?;
            insert_at(html, at, snippet)
        }
        Placement::BodyEnd => insert_before_body_end(html, snippet),
        Placement::Marker(id) => {
            let open = marker_open(id);
            let close = marker_close(id);
            match (html.find(&open), html.find(&close)) {
                (Some(start), Some(end)) if start < end => {
                    let content = format!("{open}\n{snippet}\n{close}");
                    let body = start + open.len();
                    format!("{}{content}{}", &html[..body], &html[end + close.len()..])
                }
                (None, None) => {
                    let wrapper = format!("{open}\n{snippet}\n{close}");
                    insert_before_body_end(html, &wrapper)
                }
                _ => bail!("Only one of the marker pair exists; fix the file by hand first"),
            }
        }
    };
    Ok(Some(inserted))
}

fn insert_before_body_end(html: &str, snippet: &str) -> String {
    match rfind_ci(html, "</body>") {
        Some(at) => insert_at(html, at, snippet),
        None => {
            let mut next = html.to_owned();
            if !next.ends_with('\n') {
                next.push('\n');
            }
            next.push_str(snippet);
            next.push('\n');
            next
        }
    }
}

fn insert_at(html: &str, at: usize, snippet: &str) -> String {
    let mut next = String::with_capacity(html.len() + snippet.len() + 1);
    next.push_str(&html[..at]);
    if at > 0 && !html[..at].ends_with('\n') {
        next.push('\n');
    }
    next.push_str(snippet);
    next.push('\n');
    next.push_str(&html[at..]);
    next
}

fn find_ci(haystack: &str, needle: &str) -> Option<usize> {
    let bytes = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || bytes.len() < needle.len() {
        return None;
    }
    (0..=bytes.len() - needle.len())
        .find(|&start| bytes[start..start + needle.len()].eq_ignore_ascii_case(needle))
}

fn rfind_ci(haystack: &str, needle: &str) -> Option<usize> {
    let bytes = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || bytes.len() < needle.len() {
        return None;
    }
    (0..=bytes.len() - needle.len())
        .rev()
        .find(|&start| bytes[start..start + needle.len()].eq_ignore_ascii_case(needle))
}

/// Whether `path` matches a glob: `*` stays in one folder, `**` crosses folders, `?` is
/// one character.
#[must_use]
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let path: Vec<char> = path.chars().collect();
    let mut memo = vec![vec![None; path.len() + 1]; pattern.len() + 1];
    glob(&pattern, &path, 0, 0, &mut memo)
}

fn glob(
    pattern: &[char],
    path: &[char],
    pi: usize,
    si: usize,
    memo: &mut [Vec<Option<bool>>],
) -> bool {
    if let Some(known) = memo[pi][si] {
        return known;
    }
    let answer = if pi == pattern.len() {
        si == path.len()
    } else if pattern[pi] == '*' && pattern.get(pi + 1) == Some(&'*') {
        if pattern.get(pi + 2) == Some(&'/') {
            glob(pattern, path, pi + 3, si, memo)
                || (si < path.len() && glob(pattern, path, pi, si + 1, memo))
        } else {
            glob(pattern, path, pi + 2, si, memo)
                || (si < path.len() && glob(pattern, path, pi, si + 1, memo))
        }
    } else if pattern[pi] == '*' {
        glob(pattern, path, pi + 1, si, memo)
            || (si < path.len() && path[si] != '/' && glob(pattern, path, pi, si + 1, memo))
    } else if si == path.len() {
        false
    } else if pattern[pi] == '?' {
        path[si] != '/' && glob(pattern, path, pi + 1, si + 1, memo)
    } else {
        pattern[pi] == path[si] && glob(pattern, path, pi + 1, si + 1, memo)
    };
    memo[pi][si] = Some(answer);
    answer
}

/// A compact unified diff of one file, limited to the changed region and three lines of
/// context. Whole-file replacement is not shown, so a large page stays readable.
#[must_use]
pub fn unified_diff(path: &str, before: &str, after: &str) -> String {
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    let mut prefix = 0;
    while prefix < old.len() && prefix < new.len() && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old.len() - prefix
        && suffix < new.len() - prefix
        && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let context = 3;
    let start = prefix.saturating_sub(context);
    let old_end = (old.len() - suffix + context).min(old.len());
    let new_end = (new.len() - suffix + context).min(new.len());
    let old_count = old_end.saturating_sub(start);
    let new_count = new_end.saturating_sub(start);
    let old_start = if old_count == 0 { start } else { start + 1 };
    let new_start = if new_count == 0 { start } else { start + 1 };
    let mut out = String::new();
    out.push_str(&format!("--- a/{path}\n+++ b/{path}\n"));
    out.push_str(&format!(
        "@@ -{old_start},{old_count} +{new_start},{new_count} @@\n"
    ));
    for line in &old[start..prefix] {
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
    for line in &old[prefix..old.len() - suffix] {
        out.push('-');
        out.push_str(line);
        out.push('\n');
    }
    for line in &new[prefix..new.len() - suffix] {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    for line in &old[old.len() - suffix..old_end] {
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests;
