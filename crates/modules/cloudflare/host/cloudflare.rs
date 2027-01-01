//! Root adapter for the Cloudflare ability: the caller's own vault token, requests only to
//! `api.cloudflare.com`, account choice, Pages reads and sandbox snippet edits.
//!
//! Rules (paths, envelopes, redaction, account choice, snippet insertion) live in
//! `webagent_cloudflare` and are tested without a Cloudflare account. This crate
//! (`webagent-cloudflare-host`) links into the main binary and never places the token in a
//! result, an error or a log.

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio_util::sync::CancellationToken;
use webagent_cloudflare as rules;
use webagent_native_tools::{Call, NativeHost};

/// Tools this adapter runs; each has its folder under the ability.
pub const TOOLS: &[&str] = rules::TOOLS;

#[cfg(any(test, feature = "test-support"))]
/// Argument types of this family's tools, checked against their tool.json by the root's test.
pub const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] = &[
    webagent_abilities::argument_type!("cf_account", AccountArgs),
    webagent_abilities::argument_type!("cf_pages_read", PagesReadArgs),
    webagent_abilities::argument_type!("cf_workers_read", WorkersReadArgs),
    webagent_abilities::argument_type!("cf_zone_read", ZoneReadArgs),
    webagent_abilities::argument_type!("cf_kv_read", KvReadArgs),
    webagent_abilities::argument_type!("cf_d1_read", D1ReadArgs),
    webagent_abilities::argument_type!("cf_queues_read", QueueListArgs),
    webagent_abilities::argument_type!("cf_r2_read", R2ListArgs),
    webagent_abilities::argument_type!("cf_pages_write", PagesWriteArgs),
    webagent_abilities::argument_type!("cf_workers_write", WorkersWriteArgs),
    webagent_abilities::argument_type!("cf_workers_pull", WorkerPullArgs),
    webagent_abilities::argument_type!("cf_kv_write", KvWriteArgs),
    webagent_abilities::argument_type!("cf_d1_write", D1WriteArgs),
    webagent_abilities::argument_type!("cf_queue_write", QueueWriteArgs),
    webagent_abilities::argument_type!("cf_r2_write", R2CreateArgs),
    webagent_abilities::argument_type!("cf_cache_purge", CacheUrlsArgs),
    webagent_abilities::argument_type!("cf_embed_snippet", EmbedArgs),
    webagent_abilities::argument_type!("cf_pages_deploy", PagesDeployArgs),
    webagent_abilities::argument_type!("cf_workers_release", WorkersReleaseArgs),
    webagent_abilities::argument_type!("cf_dns_write", DnsWriteArgs),
    webagent_abilities::argument_type!("cf_cache_purge_all", CacheAllArgs),
    webagent_abilities::argument_type!("cf_pages_delete", PagesDeleteArgs),
    webagent_abilities::argument_type!("cf_workers_delete", WorkersDeleteArgs),
    webagent_abilities::argument_type!("cf_storage_delete", StorageDeleteArgs),
];

/// The largest response body read from Cloudflare.
const MAX_BODY: usize = 8 * 1024 * 1024;
/// The state cache key prefix, in the caller's own store.
const STATE: &str = "cloudflare:state:";
/// Where the user creates the scoped API token the credential box asks for.
const TOKEN_PAGE: &str = "https://dash.cloudflare.com/profile/api-tokens";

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
        "pages_max_files",
        "pages_max_file_mib",
        "upload_batch_bytes",
        "deploy_poll_seconds",
        "worker_max_modules",
        "worker_max_module_mib",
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
struct CreateArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    name: String,
    #[serde(default)]
    production_branch: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeployArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    project: String,
    folder: String,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    force: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RollbackArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    project: String,
    deployment_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteDeploymentArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    project: String,
    deployment_id: String,
    confirm_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DomainsArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    project: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DomainAddArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    project: String,
    domain: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DomainRemoveArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    project: String,
    domain: String,
    confirm_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvListArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    project: String,
    #[serde(default)]
    environment: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvSetArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    project: String,
    #[serde(default)]
    environment: Option<String>,
    name: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvUnsetArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    project: String,
    #[serde(default)]
    environment: Option<String>,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteProjectArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    project: String,
    confirm_name: String,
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

/// One argument set across the actions of a merged tool.
#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PagesReadArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    deploy_env: Option<String>,
    #[serde(default)]
    environment: Option<String>,
    #[serde(default)]
    page: Option<u64>,
    #[serde(default)]
    per_page: Option<u64>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkersReadArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    zone: Option<String>,
    #[serde(default)]
    script: Option<String>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ZoneReadArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    zone: Option<String>,
    #[serde(default, rename = "type")]
    record_type: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KvReadArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    namespace_id: Option<String>,
    #[serde(default)]
    prefix: Option<String>,
    #[serde(default)]
    limit: Option<u64>,
    #[serde(default)]
    key: Option<String>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct D1ReadArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    database_id: Option<String>,
    #[serde(default)]
    sql: Option<String>,
    #[serde(default)]
    params: Option<Vec<Value>>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PagesWriteArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    production_branch: Option<String>,
    #[serde(default)]
    domain: Option<String>,
    #[serde(default)]
    environment: Option<String>,
    #[serde(default)]
    env_name: Option<String>,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    secret_name: Option<String>,
    #[serde(default)]
    vault_key: Option<String>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkersWriteArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    folder: Option<String>,
    #[serde(default)]
    template: Option<String>,
    #[serde(default)]
    compatibility_date: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    zone: Option<String>,
    #[serde(default)]
    pattern: Option<String>,
    #[serde(default)]
    script: Option<String>,
    #[serde(default)]
    zone_id: Option<String>,
    #[serde(default)]
    hostname: Option<String>,
    #[serde(default)]
    crons: Option<Vec<String>>,
    #[serde(default)]
    secret_name: Option<String>,
    #[serde(default)]
    vault_key: Option<String>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KvWriteArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    namespace_id: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    expiration_ttl: Option<u64>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct D1WriteArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    database_id: Option<String>,
    #[serde(default)]
    sql: Option<String>,
    #[serde(default)]
    params: Option<Vec<Value>>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QueueWriteArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    queue_id: Option<String>,
    #[serde(default)]
    body: Option<String>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PagesDeployArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    folder: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    force: Option<bool>,
    #[serde(default)]
    deployment_id: Option<String>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkersReleaseArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    folder: Option<String>,
    #[serde(default)]
    rollout_percent: Option<u64>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    version_id: Option<String>,
    #[serde(default)]
    percentage: Option<u64>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DnsWriteArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    zone: Option<String>,
    #[serde(default, rename = "type")]
    record_type: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    ttl: Option<u64>,
    #[serde(default)]
    proxied: Option<bool>,
    #[serde(default)]
    priority: Option<u64>,
    #[serde(default)]
    record_id: Option<String>,
    #[serde(default)]
    confirm_name: Option<String>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PagesDeleteArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    domain: Option<String>,
    #[serde(default)]
    deployment_id: Option<String>,
    #[serde(default)]
    confirm_name: Option<String>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkersDeleteArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    zone: Option<String>,
    #[serde(default)]
    route_id: Option<String>,
    #[serde(default)]
    domain_id: Option<String>,
    #[serde(default)]
    secret_name: Option<String>,
    #[serde(default)]
    confirm_name: Option<String>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StorageDeleteArgs {
    action: String,
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    namespace_id: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    database_id: Option<String>,
    #[serde(default)]
    queue_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    confirm_name: Option<String>,
}

/// The arguments one action's implementation accepts, copied from the merged call.
fn picked(args: &Value, keys: &[&str]) -> Value {
    let mut object = serde_json::Map::new();
    if let Some(source) = args.as_object() {
        for key in keys {
            if let Some(value) = source.get(*key) {
                object.insert((*key).to_owned(), value.clone());
            }
        }
    }
    Value::Object(object)
}

/// `value` with `key` set to `text`.
fn with_text(mut value: Value, key: &str, text: &str) -> Value {
    if let Some(object) = value.as_object_mut() {
        object.insert(key.to_owned(), json!(text));
    }
    value
}

/// The actions each merged tool accepts.
const ACTIONS: &[(&str, &[&str])] = &[
    ("cf_account", &["connect", "summary"]),
    (
        "cf_pages_read",
        &["projects", "project", "deployments", "domains", "env"],
    ),
    (
        "cf_workers_read",
        &[
            "list", "get", "versions", "routes", "domains", "cron", "secrets",
        ],
    ),
    ("cf_zone_read", &["zones", "records"]),
    ("cf_kv_read", &["namespaces", "keys", "get"]),
    ("cf_d1_read", &["databases", "query"]),
    (
        "cf_pages_write",
        &["create", "domain_add", "env_set", "env_unset", "secret_set"],
    ),
    (
        "cf_workers_write",
        &[
            "create",
            "subdomain",
            "route_add",
            "domain_add",
            "cron_set",
            "secret_set",
        ],
    ),
    ("cf_kv_write", &["create_namespace", "put"]),
    ("cf_d1_write", &["create", "execute"]),
    ("cf_queue_write", &["create", "send"]),
    ("cf_pages_deploy", &["deploy", "rollback"]),
    ("cf_workers_release", &["deploy", "rollback"]),
    ("cf_dns_write", &["upsert", "delete"]),
    ("cf_pages_delete", &["project", "domain", "deployment"]),
    (
        "cf_workers_delete",
        &["worker", "route", "domain", "secret"],
    ),
    (
        "cf_storage_delete",
        &[
            "kv_namespace",
            "kv_key",
            "d1_database",
            "queue",
            "r2_bucket",
        ],
    ),
];

/// The fields each action needs beyond the schema's `action`.
const REQUIRED: &[(&str, &str, &[&str])] = &[
    ("cf_pages_read", "project", &["project"]),
    ("cf_pages_read", "deployments", &["project"]),
    ("cf_pages_read", "domains", &["project"]),
    ("cf_pages_read", "env", &["project"]),
    ("cf_workers_read", "get", &["name"]),
    ("cf_workers_read", "versions", &["name"]),
    ("cf_workers_read", "routes", &["zone"]),
    ("cf_workers_read", "cron", &["name"]),
    ("cf_workers_read", "secrets", &["name"]),
    ("cf_zone_read", "records", &["zone"]),
    ("cf_kv_read", "keys", &["namespace_id"]),
    ("cf_kv_read", "get", &["namespace_id", "key"]),
    ("cf_d1_read", "query", &["database_id", "sql"]),
    ("cf_pages_write", "create", &["name"]),
    ("cf_pages_write", "domain_add", &["project", "domain"]),
    (
        "cf_pages_write",
        "env_set",
        &["project", "env_name", "value"],
    ),
    ("cf_pages_write", "env_unset", &["project", "env_name"]),
    (
        "cf_pages_write",
        "secret_set",
        &["project", "secret_name", "vault_key"],
    ),
    ("cf_workers_write", "create", &["name"]),
    ("cf_workers_write", "subdomain", &["name", "enabled"]),
    (
        "cf_workers_write",
        "route_add",
        &["zone", "pattern", "script"],
    ),
    (
        "cf_workers_write",
        "domain_add",
        &["zone_id", "hostname", "script"],
    ),
    ("cf_workers_write", "cron_set", &["name", "crons"]),
    (
        "cf_workers_write",
        "secret_set",
        &["name", "secret_name", "vault_key"],
    ),
    ("cf_kv_write", "create_namespace", &["title"]),
    ("cf_kv_write", "put", &["namespace_id", "key", "value"]),
    ("cf_d1_write", "create", &["name"]),
    ("cf_d1_write", "execute", &["database_id", "sql"]),
    ("cf_queue_write", "create", &["name"]),
    ("cf_queue_write", "send", &["queue_id", "body"]),
    ("cf_pages_deploy", "deploy", &["project", "folder"]),
    ("cf_pages_deploy", "rollback", &["project", "deployment_id"]),
    ("cf_workers_release", "deploy", &["name", "folder"]),
    ("cf_workers_release", "rollback", &["name", "version_id"]),
    (
        "cf_dns_write",
        "upsert",
        &["zone", "type", "name", "content"],
    ),
    (
        "cf_dns_write",
        "delete",
        &["zone", "record_id", "confirm_name"],
    ),
    ("cf_pages_delete", "project", &["project", "confirm_name"]),
    (
        "cf_pages_delete",
        "domain",
        &["project", "domain", "confirm_name"],
    ),
    (
        "cf_pages_delete",
        "deployment",
        &["project", "deployment_id", "confirm_name"],
    ),
    ("cf_workers_delete", "worker", &["name", "confirm_name"]),
    (
        "cf_workers_delete",
        "route",
        &["zone", "route_id", "confirm_name"],
    ),
    (
        "cf_workers_delete",
        "domain",
        &["domain_id", "confirm_name"],
    ),
    (
        "cf_workers_delete",
        "secret",
        &["name", "secret_name", "confirm_name"],
    ),
    (
        "cf_storage_delete",
        "kv_namespace",
        &["namespace_id", "confirm_name"],
    ),
    (
        "cf_storage_delete",
        "kv_key",
        &["namespace_id", "key", "confirm_name"],
    ),
    (
        "cf_storage_delete",
        "d1_database",
        &["database_id", "confirm_name"],
    ),
    ("cf_storage_delete", "queue", &["queue_id", "confirm_name"]),
    ("cf_storage_delete", "r2_bucket", &["name", "confirm_name"]),
];

/// The structured refusal for a missing field, so the engine adds the action hint.
fn missing(fields: &[&str]) -> Value {
    json!({
        "status": "error",
        "error_kind": "missing_argument",
        "output": format!("This action needs {}.", fields.join(" and "))
    })
}

/// A refusal the engine can attach this call's `action` hint to.
fn action_problem(tool: &str, args: &Value) -> Option<Value> {
    let Some((_, allowed)) = ACTIONS.iter().find(|(name, _)| *name == tool) else {
        return None;
    };
    let Some(action) = args["action"].as_str() else {
        return Some(json!({
            "status": "error",
            "error_kind": "missing_argument",
            "output": "This tool needs action."
        }));
    };
    if !allowed.contains(&action) {
        return Some(json!({
            "status": "error",
            "error_kind": "unsupported",
            "output": format!("action must be {}, not {action}", allowed.join(", "))
        }));
    }
    let Some((_, _, fields)) = REQUIRED
        .iter()
        .find(|(name, value, _)| *name == tool && *value == action)
    else {
        return None;
    };
    let absent: Vec<&str> = fields
        .iter()
        .copied()
        .filter(|key| {
            args.get(*key).is_none_or(|field| {
                field.is_null() || field.as_str().is_some_and(|text| text.trim().is_empty())
            })
        })
        .collect();
    (!absent.is_empty()).then(|| missing(&absent))
}

/// Run one Cloudflare tool under fresh run authority at `call`'s position.
///
/// A build-time boundary (`webagent_boundary::future`): with `dev-boundaries` on, the body is
/// compiled once, here, not again in every crate that awaits it; off (stable), it is the
/// plain future and inlines as before.
pub fn execute<'a>(
    host: &'a dyn NativeHost,
    call: Call<'a>,
    name: &'a str,
    args: &'a Value,
    cancel: CancellationToken,
) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
    webagent_boundary::future(execute_body(host, call, name, args, cancel))
}

async fn execute_body(
    host: &dyn NativeHost,
    call: Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let run = host.authorize(call, name, args, &cancel).await?;
    if let Some(reply) = action_problem(name, args) {
        return Ok(reply);
    }
    // cf_account connect handles a missing key itself, by opening the credential box.
    // A key outside the agent's reach is never read: connect opens the box with that reason.
    let connecting = name == "cf_account" && args["action"] == "connect";
    let outside = key_outside_reach(host, call.sid, name, args).await?;
    if let Some(reply) = outside.clone().filter(|_| !connecting) {
        return Ok(reply);
    }
    match name {
        "cf_account" => account_tool(host, call, &run, args, outside).await,
        "cf_pages_read" => pages_read_tool(host, args).await,
        "cf_workers_read" => workers_read_tool(host, args).await,
        "cf_zone_read" => zone_read_tool(host, args).await,
        "cf_kv_read" => kv_read_tool(host, args).await,
        "cf_d1_read" => d1_read_tool(host, args).await,
        "cf_queues_read" => queues(host, &picked(args, &["credential", "account_id"])).await,
        "cf_r2_read" => r2_buckets(host, &picked(args, &["credential", "account_id"])).await,
        "cf_pages_write" => pages_write_tool(host, args).await,
        "cf_workers_write" => workers_write_tool(host, call, &run, args, cancel).await,
        "cf_workers_pull" => workers_pull(host, call, &run, args, cancel).await,
        "cf_kv_write" => kv_write_tool(host, args).await,
        "cf_d1_write" => d1_write_tool(host, args).await,
        "cf_queue_write" => queue_write_tool(host, args).await,
        "cf_r2_write" => {
            r2_create_bucket(host, &picked(args, &["credential", "account_id", "name"])).await
        }
        "cf_cache_purge" => {
            cache_purge_urls(
                host,
                &picked(args, &["credential", "account_id", "zone", "urls"]),
            )
            .await
        }
        "cf_embed_snippet" => embed(host, call, &run, args, cancel).await,
        "cf_pages_deploy" => pages_deploy_tool(host, call, &run, args, cancel).await,
        "cf_workers_release" => workers_release_tool(host, call, &run, args, cancel).await,
        "cf_dns_write" => dns_write_tool(host, args).await,
        "cf_cache_purge_all" => {
            cache_purge_all(
                host,
                &picked(args, &["credential", "account_id", "zone", "confirm_name"]),
            )
            .await
        }
        "cf_pages_delete" => pages_delete_tool(host, args).await,
        "cf_workers_delete" => workers_delete_tool(host, args).await,
        "cf_storage_delete" => storage_delete_tool(host, args).await,
        _ => Err(anyhow!("Unknown Cloudflare tool")),
    }
}

async fn account_tool(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    args: &Value,
    outside: Option<Value>,
) -> Result<Value> {
    let q: AccountArgs = webagent_abilities::tool_arguments::read("cf_account", args)?;
    match q.action.as_str() {
        "connect" => connect(host, call, run, &picked(args, &["credential"]), outside).await,
        "summary" => summary(host, &picked(args, &["credential", "account_id"])).await,
        other => bail!("action must be connect or summary, not {other}"),
    }
}

async fn pages_read_tool(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let q: PagesReadArgs = webagent_abilities::tool_arguments::read("cf_pages_read", args)?;
    match q.action.as_str() {
        "projects" => pages_list(host, &picked(args, &["credential", "account_id"])).await,
        "project" => {
            pages_get(
                host,
                &picked(args, &["credential", "account_id", "project"]),
            )
            .await
        }
        "deployments" => {
            let value = picked(
                args,
                &["credential", "account_id", "project", "page", "per_page"],
            );
            let value = match args.get("deploy_env") {
                Some(env) => with_text(value, "env", env.as_str().unwrap_or_default()),
                None => value,
            };
            pages_deployments(host, &value).await
        }
        "domains" => {
            pages_domains(
                host,
                &picked(args, &["credential", "account_id", "project"]),
            )
            .await
        }
        "env" => {
            pages_env(
                host,
                &picked(
                    args,
                    &["credential", "account_id", "project", "environment"],
                ),
            )
            .await
        }
        other => {
            bail!("action must be projects, project, deployments, domains or env, not {other}")
        }
    }
}

async fn workers_read_tool(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let q: WorkersReadArgs = webagent_abilities::tool_arguments::read("cf_workers_read", args)?;
    match q.action.as_str() {
        "list" => workers_list(host, &picked(args, &["credential", "account_id"])).await,
        "get" => workers_get(host, &picked(args, &["credential", "account_id", "name"])).await,
        "versions" => {
            workers_versions(host, &picked(args, &["credential", "account_id", "name"])).await
        }
        "routes" => {
            workers_routes(
                host,
                &picked(args, &["credential", "account_id", "zone", "script"]),
            )
            .await
        }
        "domains" => {
            workers_domains(host, &picked(args, &["credential", "account_id", "script"])).await
        }
        "cron" => workers_cron(host, &picked(args, &["credential", "account_id", "name"])).await,
        "secrets" => {
            let value = picked(args, &["credential", "account_id", "name"]);
            secret_list(host, &with_text(value, "target", "worker")).await
        }
        other => bail!(
            "action must be list, get, versions, routes, domains, cron or secrets, not {other}"
        ),
    }
}

async fn zone_read_tool(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let q: ZoneReadArgs = webagent_abilities::tool_arguments::read("cf_zone_read", args)?;
    match q.action.as_str() {
        "zones" => zones_list(host, &picked(args, &["credential", "account_id"])).await,
        "records" => {
            dns_list(
                host,
                &picked(args, &["credential", "account_id", "zone", "type", "name"]),
            )
            .await
        }
        other => bail!("action must be zones or records, not {other}"),
    }
}

async fn kv_read_tool(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let q: KvReadArgs = webagent_abilities::tool_arguments::read("cf_kv_read", args)?;
    match q.action.as_str() {
        "namespaces" => kv_namespaces(host, &picked(args, &["credential", "account_id"])).await,
        "keys" => {
            kv_keys(
                host,
                &picked(
                    args,
                    &[
                        "credential",
                        "account_id",
                        "namespace_id",
                        "prefix",
                        "limit",
                    ],
                ),
            )
            .await
        }
        "get" => {
            kv_get(
                host,
                &picked(args, &["credential", "account_id", "namespace_id", "key"]),
            )
            .await
        }
        other => bail!("action must be namespaces, keys or get, not {other}"),
    }
}

async fn d1_read_tool(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let q: D1ReadArgs = webagent_abilities::tool_arguments::read("cf_d1_read", args)?;
    match q.action.as_str() {
        "databases" => d1_databases(host, &picked(args, &["credential", "account_id"])).await,
        "query" => {
            d1_query(
                host,
                &picked(
                    args,
                    &["credential", "account_id", "database_id", "sql", "params"],
                ),
            )
            .await
        }
        other => bail!("action must be databases or query, not {other}"),
    }
}

async fn pages_write_tool(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let q: PagesWriteArgs = webagent_abilities::tool_arguments::read("cf_pages_write", args)?;
    match q.action.as_str() {
        "create" => {
            pages_create(
                host,
                &picked(
                    args,
                    &["credential", "account_id", "name", "production_branch"],
                ),
            )
            .await
        }
        "domain_add" => {
            pages_domain_add(
                host,
                &picked(args, &["credential", "account_id", "project", "domain"]),
            )
            .await
        }
        "env_set" => {
            let mut value = picked(
                args,
                &[
                    "credential",
                    "account_id",
                    "project",
                    "environment",
                    "value",
                ],
            );
            if let Some(name) = args.get("env_name") {
                value = with_text(value, "name", name.as_str().unwrap_or_default());
            }
            pages_env_set(host, &value).await
        }
        "env_unset" => {
            let mut value = picked(
                args,
                &["credential", "account_id", "project", "environment"],
            );
            if let Some(name) = args.get("env_name") {
                value = with_text(value, "name", name.as_str().unwrap_or_default());
            }
            pages_env_unset(host, &value).await
        }
        "secret_set" => {
            let mut value = picked(
                args,
                &[
                    "credential",
                    "account_id",
                    "project",
                    "secret_name",
                    "vault_key",
                ],
            );
            value = with_text(value, "target", "pages");
            if let Some(project) = args.get("project") {
                value = with_text(value, "name", project.as_str().unwrap_or_default());
            }
            secret_set(host, &value).await
        }
        other => bail!(
            "action must be create, domain_add, env_set, env_unset or secret_set, not {other}"
        ),
    }
}

async fn workers_write_tool(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let q: WorkersWriteArgs = webagent_abilities::tool_arguments::read("cf_workers_write", args)?;
    match q.action.as_str() {
        "create" => {
            workers_create(
                host,
                call,
                run,
                &picked(
                    args,
                    &["credential", "account_id", "name", "folder", "template", "compatibility_date"],
                ),
                cancel,
            )
            .await
        }
        "subdomain" => workers_subdomain(
            host,
            &picked(args, &["credential", "account_id", "name", "enabled"]),
        )
        .await,
        "route_add" => worker_route_add(
            host,
            &picked(args, &["credential", "account_id", "zone", "pattern", "script"]),
        )
        .await,
        "domain_add" => worker_domain_add(
            host,
            &picked(args, &["credential", "account_id", "zone_id", "hostname", "script"]),
        )
        .await,
        "cron_set" => workers_cron_set(
            host,
            &picked(args, &["credential", "account_id", "name", "crons"]),
        )
        .await,
        "secret_set" => {
            let mut value = picked(args, &["credential", "account_id", "name", "secret_name", "vault_key"]);
            value = with_text(value, "target", "worker");
            secret_set(host, &value).await
        }
        other => bail!(
            "action must be create, subdomain, route_add, domain_add, cron_set or secret_set, not {other}"
        ),
    }
}

async fn kv_write_tool(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let q: KvWriteArgs = webagent_abilities::tool_arguments::read("cf_kv_write", args)?;
    match q.action.as_str() {
        "create_namespace" => {
            kv_create_namespace(host, &picked(args, &["credential", "account_id", "title"])).await
        }
        "put" => {
            kv_put(
                host,
                &picked(
                    args,
                    &[
                        "credential",
                        "account_id",
                        "namespace_id",
                        "key",
                        "value",
                        "expiration_ttl",
                    ],
                ),
            )
            .await
        }
        other => bail!("action must be create_namespace or put, not {other}"),
    }
}

async fn d1_write_tool(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let q: D1WriteArgs = webagent_abilities::tool_arguments::read("cf_d1_write", args)?;
    match q.action.as_str() {
        "create" => d1_create(host, &picked(args, &["credential", "account_id", "name"])).await,
        "execute" => {
            d1_execute(
                host,
                &picked(
                    args,
                    &["credential", "account_id", "database_id", "sql", "params"],
                ),
            )
            .await
        }
        other => bail!("action must be create or execute, not {other}"),
    }
}

async fn queue_write_tool(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let q: QueueWriteArgs = webagent_abilities::tool_arguments::read("cf_queue_write", args)?;
    match q.action.as_str() {
        "create" => queue_create(host, &picked(args, &["credential", "account_id", "name"])).await,
        "send" => {
            queue_send(
                host,
                &picked(args, &["credential", "account_id", "queue_id", "body"]),
            )
            .await
        }
        other => bail!("action must be create or send, not {other}"),
    }
}

async fn pages_deploy_tool(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let q: PagesDeployArgs = webagent_abilities::tool_arguments::read("cf_pages_deploy", args)?;
    match q.action.as_str() {
        "deploy" => {
            pages_deploy(
                host,
                call,
                run,
                &picked(
                    args,
                    &[
                        "credential",
                        "account_id",
                        "project",
                        "folder",
                        "branch",
                        "message",
                        "force",
                    ],
                ),
                cancel,
            )
            .await
        }
        "rollback" => {
            pages_rollback(
                host,
                &picked(
                    args,
                    &["credential", "account_id", "project", "deployment_id"],
                ),
            )
            .await
        }
        other => bail!("action must be deploy or rollback, not {other}"),
    }
}

async fn workers_release_tool(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let q: WorkersReleaseArgs =
        webagent_abilities::tool_arguments::read("cf_workers_release", args)?;
    match q.action.as_str() {
        "deploy" => {
            workers_deploy(
                host,
                call,
                run,
                &picked(
                    args,
                    &[
                        "credential",
                        "account_id",
                        "name",
                        "folder",
                        "rollout_percent",
                        "message",
                    ],
                ),
                cancel,
            )
            .await
        }
        "rollback" => {
            workers_rollback(
                host,
                &picked(
                    args,
                    &[
                        "credential",
                        "account_id",
                        "name",
                        "version_id",
                        "percentage",
                    ],
                ),
            )
            .await
        }
        other => bail!("action must be deploy or rollback, not {other}"),
    }
}

async fn dns_write_tool(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let q: DnsWriteArgs = webagent_abilities::tool_arguments::read("cf_dns_write", args)?;
    match q.action.as_str() {
        "upsert" => {
            dns_upsert(
                host,
                &picked(
                    args,
                    &[
                        "credential",
                        "account_id",
                        "zone",
                        "type",
                        "name",
                        "content",
                        "ttl",
                        "proxied",
                        "priority",
                    ],
                ),
            )
            .await
        }
        "delete" => {
            dns_delete(
                host,
                &picked(
                    args,
                    &[
                        "credential",
                        "account_id",
                        "zone",
                        "record_id",
                        "confirm_name",
                    ],
                ),
            )
            .await
        }
        other => bail!("action must be upsert or delete, not {other}"),
    }
}

async fn pages_delete_tool(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let q: PagesDeleteArgs = webagent_abilities::tool_arguments::read("cf_pages_delete", args)?;
    match q.action.as_str() {
        "project" => {
            pages_delete(
                host,
                &picked(
                    args,
                    &["credential", "account_id", "project", "confirm_name"],
                ),
            )
            .await
        }
        "domain" => {
            pages_domain_remove(
                host,
                &picked(
                    args,
                    &[
                        "credential",
                        "account_id",
                        "project",
                        "domain",
                        "confirm_name",
                    ],
                ),
            )
            .await
        }
        "deployment" => {
            pages_delete_deployment(
                host,
                &picked(
                    args,
                    &[
                        "credential",
                        "account_id",
                        "project",
                        "deployment_id",
                        "confirm_name",
                    ],
                ),
            )
            .await
        }
        other => bail!("action must be project, domain or deployment, not {other}"),
    }
}

async fn workers_delete_tool(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let q: WorkersDeleteArgs = webagent_abilities::tool_arguments::read("cf_workers_delete", args)?;
    match q.action.as_str() {
        "worker" => {
            workers_delete(
                host,
                &picked(args, &["credential", "account_id", "name", "confirm_name"]),
            )
            .await
        }
        "route" => {
            worker_route_remove(
                host,
                &picked(
                    args,
                    &[
                        "credential",
                        "account_id",
                        "zone",
                        "route_id",
                        "confirm_name",
                    ],
                ),
            )
            .await
        }
        "domain" => {
            worker_domain_remove(
                host,
                &picked(
                    args,
                    &["credential", "account_id", "domain_id", "confirm_name"],
                ),
            )
            .await
        }
        "secret" => {
            let value = picked(
                args,
                &[
                    "credential",
                    "account_id",
                    "name",
                    "secret_name",
                    "confirm_name",
                ],
            );
            secret_delete(host, &with_text(value, "target", "worker")).await
        }
        other => bail!("action must be worker, route, domain or secret, not {other}"),
    }
}

async fn storage_delete_tool(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let q: StorageDeleteArgs = webagent_abilities::tool_arguments::read("cf_storage_delete", args)?;
    match q.action.as_str() {
        "kv_namespace" => {
            kv_delete_namespace(
                host,
                &picked(
                    args,
                    &["credential", "account_id", "namespace_id", "confirm_name"],
                ),
            )
            .await
        }
        "kv_key" => {
            kv_delete(
                host,
                &picked(
                    args,
                    &[
                        "credential",
                        "account_id",
                        "namespace_id",
                        "key",
                        "confirm_name",
                    ],
                ),
            )
            .await
        }
        "d1_database" => {
            d1_delete(
                host,
                &picked(
                    args,
                    &["credential", "account_id", "database_id", "confirm_name"],
                ),
            )
            .await
        }
        "queue" => {
            queue_delete(
                host,
                &picked(
                    args,
                    &["credential", "account_id", "queue_id", "confirm_name"],
                ),
            )
            .await
        }
        "r2_bucket" => {
            r2_delete_bucket(
                host,
                &picked(args, &["credential", "account_id", "name", "confirm_name"]),
            )
            .await
        }
        other => bail!(
            "action must be kv_namespace, kv_key, d1_database, queue or r2_bucket, not {other}"
        ),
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
        .user_agent(webagent_configuration::brand::user_agent())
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
            "{detail} cf_account connect opens a box for the user to save a scoped Cloudflare \
             API token as credential \"{name}\" (never a Global API Key). {}",
            webagent_native_tools::vault::MISSING_HINT
        ),
        "credential": name,
        "next": "cf_account connect",
        // Answered before any request to Cloudflare.
        "no_effect": true
    })
}

/// The vault entry a `credential` argument names, or the default one.
fn credential_name(requested: Option<&str>) -> String {
    requested
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(rules::DEFAULT_CREDENTIAL)
        .to_owned()
}

/// PERSONAL-REACH: on another owner's agent only keys saved through that owner's agents work.
/// Every key this family reads is the one `credential` names (or the default) or `vault_key`,
/// both taken from the call's top-level arguments, so one check here covers every tool but
/// `cf_embed_snippet`, which edits sandbox files and reads no key. A key that is missing and
/// one saved through other agents get the same answer.
async fn key_outside_reach(
    host: &dyn NativeHost,
    sid: &str,
    name: &str,
    args: &Value,
) -> Result<Option<Value>> {
    if name == "cf_embed_snippet" {
        return Ok(None);
    }
    let (reach, _) = webagent_native_tools::personal_reach(host, sid).await?;
    if reach.all() {
        return Ok(None);
    }
    let token = credential_name(args["credential"].as_str());
    let value = args["vault_key"].as_str().map(str::to_owned);
    for (key, is_token) in [(Some(token), true), (value, false)] {
        let Some(key) = key.filter(|key| webagent_native_tools::vault::valid_name(key)) else {
            continue;
        };
        let usable = host
            .store()
            .get(&format!("core_vault:{key}"))
            .await?
            .is_some_and(|entry| reach.admits(entry["owner"].as_str()));
        if usable {
            continue;
        }
        let detail = format!(
            "No credential named \"{key}\" is available to this agent. If that name is refused, \
             use another name and pass that name."
        );
        return Ok(Some(if is_token {
            credential_refusal("credential_missing", &key, &detail)
        } else {
            json!({"status": "error", "error_kind": "credential_missing", "no_effect": true,
                "output": format!(
                "{detail} {} Use a name this agent can use.",
                webagent_native_tools::vault::MISSING_HINT
            )})
        }));
    }
    Ok(None)
}

/// The caller's credential, resolved only in an owner-private conversation.
async fn credential(
    host: &dyn NativeHost,
    requested: Option<&str>,
) -> Result<std::result::Result<Credential, Value>> {
    let name = credential_name(requested);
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
    // A website sign-in saved from the app's browser is no token, whatever its origin.
    if origin != rules::CREDENTIAL_ORIGIN || record["purpose"] == "sign_in" {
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

    /// Make one request with `token` and return the whole validated envelope.
    async fn send(
        &self,
        token: &str,
        method: reqwest::Method,
        path: &str,
        query: &str,
        json: Option<&Value>,
        raw: Option<(&str, Vec<u8>)>,
    ) -> Result<Value> {
        let url = format!("{}{}{path}{query}", rules::API_ORIGIN, rules::API_PREFIX);
        let mut request = client()?
            .request(method, url)
            .header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"))
            .header(reqwest::header::ACCEPT, "application/json");
        if let Some(body) = json {
            request = request.json(body);
        }
        if let Some((content_type, bytes)) = raw {
            request = request
                .header(reqwest::header::CONTENT_TYPE, content_type)
                .body(bytes);
        }
        let response = request.send().await.map_err(|error| {
            anyhow!(
                "Cloudflare request failed: {}",
                rules::redact(&error.to_string(), token)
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
                rules::redact(&error.to_string(), token)
            )
        })?;
        if bytes.len() > MAX_BODY {
            bail!("Cloudflare response is larger than {MAX_BODY} bytes");
        }
        rules::envelope_object(&bytes, token).map_err(|failure| {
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

    /// One account-token JSON call.
    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &str,
        body: Option<&Value>,
    ) -> Result<Value> {
        self.send(&self.token, method, path, query, body, None)
            .await
    }

    /// One call with a raw body, such as the multipart deployment form.
    async fn send_raw(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> Result<Value> {
        self.send(
            &self.token,
            method,
            path,
            query,
            None,
            Some((content_type, body)),
        )
        .await
    }

    /// Download a script body and its content type (never JSON).
    async fn download(&self, path: &str) -> Result<(String, Vec<u8>)> {
        let url = format!("{}{}{path}", rules::API_ORIGIN, rules::API_PREFIX);
        let response = client()?
            .get(url)
            .header(
                reqwest::header::AUTHORIZATION,
                format!("Bearer {}", self.token),
            )
            .header(reqwest::header::ACCEPT, "multipart/form-data")
            .send()
            .await
            .map_err(|error| {
                anyhow!(
                    "Cloudflare request failed: {}",
                    rules::redact(&error.to_string(), &self.token)
                )
            })?;
        let status = response.status();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let bytes = response.bytes().await.map_err(|error| {
            anyhow!(
                "Cloudflare response failed: {}",
                rules::redact(&error.to_string(), &self.token)
            )
        })?;
        if !status.is_success() {
            if let Err(failure) = rules::envelope_object(&bytes, &self.token) {
                bail!("Cloudflare API error {}: {}", failure.code, failure.message);
            }
            bail!("Cloudflare refused the download (HTTP {})", status.as_u16());
        }
        if bytes.len() > MAX_BODY {
            bail!("The download is larger than {MAX_BODY} bytes");
        }
        Ok((content_type, bytes.to_vec()))
    }

    /// One Pages asset call with the short-lived upload JWT.
    async fn jwt(&self, jwt: &str, path: &str, body: &Value) -> Result<Value> {
        self.send(jwt, reqwest::Method::POST, path, "", Some(body), None)
            .await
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

/// Verify the saved token, or, when it is missing or unusable, open the credential box for
/// it with the fixed name, origin, label and token page.
/// `outside` is the refusal for a saved key this agent may not reach: then the key is not read.
async fn connect(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    args: &Value,
    outside: Option<Value>,
) -> Result<Value> {
    let args: ConnectArgs = webagent_abilities::tool_arguments::read("cf_connect", args)?;
    let found = match outside {
        Some(reply) => Err(reply),
        None => credential(host, args.credential.as_deref()).await?,
    };
    let credential = match found {
        Ok(credential) => credential,
        Err(reply) => {
            let name = credential_name(args.credential.as_deref());
            let mut opened = webagent_native_tools::vault::open_form(
                host,
                call,
                run,
                "cf_account",
                &name,
                rules::CREDENTIAL_ORIGIN,
                "Cloudflare API token",
                Some(TOKEN_PAGE),
            )
            .await?;
            opened["output"]["reason"] = reply["output"].clone();
            opened["output"]["next"] = json!(
                "The user saves a scoped Cloudflare API token (never a Global API Key) in the box \
                 shown in this chat; then call cf_account connect again."
            );
            return Ok(opened);
        }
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

/// Every file beneath `folder` as (path relative to the folder, sandbox path, bytes).
async fn walk(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    cancel: &CancellationToken,
    folder: &str,
    max_depth: usize,
    max_files: usize,
) -> Result<Vec<(String, String, u64)>> {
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
                    let bytes = entry["bytes"].as_u64().unwrap_or(0);
                    files.push((relative, child, bytes));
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
    let matched: Vec<(String, String, u64)> = files
        .into_iter()
        .filter(|(relative, _, _)| rules::glob_match(pattern, relative))
        .collect();
    let mut changed = Vec::new();
    let mut skipped = Vec::new();
    let mut unchanged = 0usize;
    let mut diff = String::new();
    let mut diff_cut = false;
    for (relative, path, _) in matched {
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

const MIB: u64 = 1024 * 1024;
/// The most bytes one `sandbox_blob` read returns.
const BLOB_CHUNK: u64 = MIB;
/// The largest manifest written back into the sandbox; a bigger site deploys without one.
const MANIFEST_WRITE_MAX: usize = 480 * 1024;

fn valid_deployment_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
}

fn valid_domain(domain: &str) -> bool {
    let domain = domain.trim().to_ascii_lowercase();
    !domain.is_empty()
        && domain.len() <= 253
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
}

fn valid_env_name(name: &str) -> bool {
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

async fn blob_read(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    cancel: &CancellationToken,
    path: &str,
    offset: u64,
    limit: u64,
) -> Result<(Vec<u8>, bool)> {
    let request = json!({"action": "read", "path": path, "offset": offset, "limit": limit});
    let response = host
        .worker("sandbox_blob", &request, call.sid, run, cancel.clone())
        .await?;
    if response["status"] != "success" {
        bail!(
            "{}",
            response["output"]
                .as_str()
                .unwrap_or("The sandbox file could not be read")
        );
    }
    let data = response["output"]["data"].as_str().unwrap_or_default();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .context("Sandbox returned invalid bytes")?;
    Ok((bytes, response["output"]["eof"] == true))
}

async fn read_file(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    cancel: &CancellationToken,
    path: &str,
    size: u64,
) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut offset = 0u64;
    loop {
        let (chunk, eof) = blob_read(host, call, run, cancel, path, offset, BLOB_CHUNK).await?;
        if chunk.is_empty() {
            break;
        }
        offset += chunk.len() as u64;
        bytes.extend_from_slice(&chunk);
        if eof {
            break;
        }
    }
    if bytes.len() as u64 != size {
        bail!("{path} changed while it was read; list the folder again");
    }
    Ok(bytes)
}

async fn read_text_opt(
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

async fn write_text(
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

async fn fetch_project(api: &Api, account: &rules::Account, project: &str) -> Result<Value> {
    let path = rules::pages_project_path(&account.id, project)?;
    Ok(api.get(&path, "").await?["result"].clone())
}

fn current_production(project: &Value) -> String {
    project["canonical_deployment"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn asset(path: String, bytes: Vec<u8>) -> rules::pages::Asset {
    let key = rules::pages::asset_key(&bytes, &path);
    rules::pages::Asset { path, bytes, key }
}

fn boundary(project: &str, total: usize) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(project.as_bytes());
    hasher.update(now().to_string().as_bytes());
    hasher.update(total.to_string().as_bytes());
    format!("----WebAgent{}", hex::encode(hasher.finalize()))
}

async fn pages_create(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: CreateArgs = webagent_abilities::tool_arguments::read("cf_pages_create", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let name = args.name.trim().to_owned();
    if !rules::valid_project(&name) {
        bail!(
            "name must be lowercase letters, digits and hyphens, beginning with a letter or digit"
        );
    }
    let branch = args
        .production_branch
        .as_deref()
        .unwrap_or("main")
        .trim()
        .to_owned();
    if branch.is_empty()
        || branch.len() > 256
        || branch.chars().any(|character| character.is_control())
    {
        bail!("production_branch must be 1 to 256 characters of text");
    }
    let path = rules::pages_projects_path(&account.id)?;
    let body = json!({"name": name, "production_branch": branch});
    let project = api
        .call(reqwest::Method::POST, &path, "", Some(&body))
        .await?["result"]
        .clone();
    Ok(json!({
        "status": "success",
        "output": {
            "account": {"id": account.id, "name": account.name},
            "project": compact_project(&project),
            "next": "Deploy a sandbox folder with cf_pages_deploy; it defaults to the production branch."
        }
    }))
}

async fn pages_deploy(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let args: DeployArgs = webagent_abilities::tool_arguments::read("cf_pages_deploy", args)?;
    let folder = sandbox_folder(&args.folder)?;
    if host
        .dependency(call.sid, run, "sandbox_file")
        .await
        .is_err()
    {
        return Ok(json!({
            "status": "denied",
            "output": "cf_pages_deploy reads this conversation's sandbox through sandbox_file, which this agent cannot use now"
        }));
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let limits = limits()?;
    let max_files = limits["pages_max_files"].as_u64().unwrap_or(20000) as usize;
    let max_file = limits["pages_max_file_mib"].as_u64().unwrap_or(25) * MIB;
    let batch_bytes = limits["upload_batch_bytes"].as_u64().unwrap_or(6 * MIB);
    let poll_seconds = limits["deploy_poll_seconds"].as_u64().unwrap_or(120);
    let project = fetch_project(&api, &account, &args.project).await?;
    if project["source"].is_object() {
        return Ok(json!({
            "status": "error",
            "error_kind": "git_project",
            "output": "This Pages project is built by Cloudflare from its repository; a direct upload would be overwritten by the next Git build. Use a direct-upload project instead, or ask the user how the repository should be changed."
        }));
    }
    let production = project["production_branch"]
        .as_str()
        .unwrap_or("main")
        .to_owned();
    let branch = args
        .branch
        .as_deref()
        .unwrap_or(&production)
        .trim()
        .to_owned();
    if branch.is_empty()
        || branch.len() > 256
        || branch.chars().any(|character| character.is_control())
    {
        bail!("branch must be 1 to 256 characters of text");
    }
    let is_production = branch == production;
    let previous = current_production(&project);
    let manifest_path = join_path(&folder, rules::pages::MANIFEST_FILE);
    let manifest = match read_text_opt(host, call, run, &cancel, &manifest_path).await? {
        Some(text) => {
            let manifest = rules::pages::Manifest::read(text.as_bytes())?;
            if manifest.project != args.project {
                bail!(
                    ".cf-manifest.json records project {}, not {}",
                    manifest.project,
                    args.project
                );
            }
            Some(manifest)
        }
        None => None,
    };
    let listed = walk(
        host,
        call,
        run,
        &cancel,
        &folder,
        limits["embed_max_depth"].as_u64().unwrap_or(12) as usize,
        max_files,
    )
    .await?;
    let mut assets = Vec::new();
    let mut specials: Vec<(String, Vec<u8>)> = Vec::new();
    for (relative, path, size) in listed {
        if !rules::pages::deployable(&relative) {
            continue;
        }
        if size > max_file {
            bail!(
                "{relative} is larger than {} MB; Pages refuses it",
                max_file / MIB
            );
        }
        let bytes = read_file(host, call, run, &cancel, &path, size).await?;
        if rules::pages::SPECIAL_FILES.contains(&relative.as_str()) {
            specials.push((relative, bytes));
        } else {
            assets.push(asset(relative, bytes));
        }
    }
    if assets.is_empty() && !specials.iter().any(|(name, _)| name == "_worker.js") {
        bail!("{folder} has no deployable files");
    }
    if assets.len() > max_files {
        bail!("More than {max_files} files; split the site");
    }
    let diff = rules::pages::diff(manifest.as_ref(), &assets);
    if is_production && args.force != Some(true) {
        if let Some(manifest) = &manifest {
            if manifest.stale(&previous) {
                return Ok(json!({
                    "status": "error",
                    "error_kind": "stale_base",
                    "output": format!(
                        "Production moved since .cf-manifest.json was written (deployment {} is current, the folder records {}). A deploy would overwrite the newer deployment. Ask the user; only then call again with force: true.",
                        previous, manifest.deployment_id
                    ),
                    "current_deployment_id": previous,
                    "manifest_deployment_id": manifest.deployment_id
                }));
            }
        }
    }
    let upload = api
        .get(
            &format!(
                "{}/upload-token",
                rules::pages_project_path(&account.id, &args.project)?
            ),
            "",
        )
        .await?["result"]["jwt"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("Cloudflare did not return an upload token"))?;
    let all_hashes: Vec<Value> = assets.iter().map(|asset| json!(asset.key)).collect();
    let missing: std::collections::HashSet<String> = api
        .jwt(
            &upload,
            "/pages/assets/check-missing",
            &json!({"hashes": all_hashes}),
        )
        .await?["result"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut uploaded = 0usize;
    let mut waiting: Vec<&rules::pages::Asset> = assets
        .iter()
        .filter(|asset| missing.contains(&asset.key))
        .collect();
    waiting.sort_by_key(|asset| std::cmp::Reverse(asset.bytes.len()));
    let mut batches: Vec<Vec<Value>> = Vec::new();
    let mut batch: Vec<Value> = Vec::new();
    let mut batch_size = 0u64;
    for asset in waiting {
        let encoded = base64::engine::general_purpose::STANDARD.encode(&asset.bytes);
        let part = json!({
            "key": asset.key,
            "value": encoded,
            "metadata": {"contentType": rules::pages::content_type(&asset.path)},
            "base64": true
        });
        let encoded_len = asset.bytes.len() as u64 * 4 / 3 + 1;
        if !batch.is_empty() && (batch_size + encoded_len > batch_bytes || batch.len() >= 100) {
            batches.push(std::mem::take(&mut batch));
            batch_size = 0;
        }
        batch_size += encoded_len;
        batch.push(part);
    }
    if !batch.is_empty() {
        batches.push(batch);
    }
    for batch in batches {
        let count = batch.len();
        api.jwt(&upload, "/pages/assets/upload", &json!(batch))
            .await?;
        uploaded += count;
    }
    api.jwt(
        &upload,
        "/pages/assets/upsert-hashes",
        &json!({"hashes": all_hashes}),
    )
    .await?;
    let manifest_map: serde_json::Map<String, Value> = assets
        .iter()
        .map(|asset| (format!("/{}", asset.path), json!(asset.key)))
        .collect();
    let manifest_text = serde_json::to_string(&manifest_map)?;
    let message = args
        .message
        .as_deref()
        .unwrap_or("Deployed by an agent")
        .trim()
        .to_owned();
    if message.is_empty() || message.len() > 500 || message.chars().any(char::is_control) {
        bail!("message must be 1 to 500 characters of text");
    }
    let boundary = boundary(&args.project, assets.len());
    let fields = [
        ("branch", branch.as_str()),
        ("commit_message", message.as_str()),
        ("commit_dirty", "true"),
        ("manifest", manifest_text.as_str()),
    ];
    let files: Vec<rules::pages::FormFile<'_>> = specials
        .iter()
        .map(|(name, bytes)| rules::pages::FormFile {
            name,
            filename: Some(name),
            content_type: Some("text/plain"),
            bytes,
        })
        .collect();
    let form = rules::pages::multipart(&boundary, &fields, &files);
    let deployments = rules::pages_deployments_path(&account.id, &args.project)?;
    let created = api
        .send_raw(
            reqwest::Method::POST,
            &deployments,
            "",
            &format!("multipart/form-data; boundary={boundary}"),
            form,
        )
        .await?["result"]
        .clone();
    let id = created["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("Cloudflare did not return a deployment ID"))?;
    let deployment = poll_deployment(&api, &deployments, &id, poll_seconds, &cancel).await?;
    let url = deployment["url"].as_str().unwrap_or_default().to_owned();
    let next_manifest = rules::pages::Manifest {
        version: rules::pages::MANIFEST_VERSION,
        project: args.project.clone(),
        account_id: account.id.clone(),
        deployment_id: id.clone(),
        deployment_url: url.clone(),
        branch: branch.clone(),
        created_at: now(),
        files: assets
            .iter()
            .map(|asset| {
                (
                    asset.path.clone(),
                    rules::pages::FileEntry {
                        hash: asset.key.clone(),
                        bytes: asset.bytes.len() as u64,
                    },
                )
            })
            .collect(),
    };
    let manifest_bytes = next_manifest.to_bytes()?;
    let manifest_written = manifest_bytes.len() <= MANIFEST_WRITE_MAX;
    if manifest_written {
        write_text(
            host,
            call,
            run,
            &cancel,
            &manifest_path,
            &String::from_utf8_lossy(&manifest_bytes),
        )
        .await?;
    }
    Ok(json!({
        "status": "success",
        "output": {
            "account": {"id": account.id, "name": account.name},
            "project": args.project,
            "deployment_id": id,
            "url": url,
            "environment": deployment["environment"],
            "branch": branch,
            "previous_production": if previous.is_empty() { Value::Null } else { json!(previous) },
            "files": {"total": assets.len(), "uploaded": uploaded, "reused": assets.len() - uploaded},
            "diff": diff.summary(20),
            "manifest_written": manifest_written,
            "forced": args.force == Some(true),
            "next": "Open the URL, then roll back with cf_pages_rollback if it is wrong."
        }
    }))
}

async fn poll_deployment(
    api: &Api,
    deployments: &str,
    id: &str,
    seconds: u64,
    cancel: &CancellationToken,
) -> Result<Value> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    loop {
        let deployment = api.get(&format!("{deployments}/{id}"), "").await?["result"].clone();
        let stage = deployment["latest_stage"]["status"]
            .as_str()
            .unwrap_or_default();
        if stage == "success" {
            return Ok(deployment);
        }
        if matches!(stage, "failure" | "canceled") {
            bail!("Deployment {id} ended {stage}; check cf_pages_deployments for the stage log");
        }
        if std::time::Instant::now() >= deadline {
            bail!("Deployment {id} is still building; check cf_pages_deployments before retrying");
        }
        tokio::select! {
            () = cancel.cancelled() => bail!("Deployment {id} check cancelled; it may still be building"),
            () = tokio::time::sleep(std::time::Duration::from_secs(2)) => {}
        }
    }
}

async fn pages_rollback(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: RollbackArgs = webagent_abilities::tool_arguments::read("cf_pages_rollback", args)?;
    if !valid_deployment_id(&args.deployment_id) {
        bail!("deployment_id must be a deployment ID from cf_pages_deployments");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let project = fetch_project(&api, &account, &args.project).await?;
    let previous = current_production(&project);
    let path = format!(
        "{}/deployments/{}/rollback",
        rules::pages_project_path(&account.id, &args.project)?,
        args.deployment_id
    );
    let deployment = api.call(reqwest::Method::POST, &path, "", None).await?["result"].clone();
    Ok(json!({
        "status": "success",
        "output": {
            "project": args.project,
            "previous_production": if previous.is_empty() { Value::Null } else { json!(previous) },
            "deployment": compact_deployment(&deployment)
        }
    }))
}

async fn pages_delete_deployment(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: DeleteDeploymentArgs =
        webagent_abilities::tool_arguments::read("cf_pages_delete_deployment", args)?;
    if !valid_deployment_id(&args.deployment_id) {
        bail!("deployment_id must be a deployment ID from cf_pages_deployments");
    }
    if args.confirm_name != args.deployment_id {
        bail!("confirm_name must equal the deployment ID");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let project = fetch_project(&api, &account, &args.project).await?;
    if current_production(&project) == args.deployment_id {
        bail!("That is the current production deployment; roll back to another one instead");
    }
    let path = format!(
        "{}/deployments/{}",
        rules::pages_project_path(&account.id, &args.project)?,
        args.deployment_id
    );
    api.call(reqwest::Method::DELETE, &path, "", None).await?;
    Ok(json!({
        "status": "success",
        "output": {"project": args.project, "deleted_deployment": args.deployment_id}
    }))
}

async fn pages_domains(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: DomainsArgs = webagent_abilities::tool_arguments::read("cf_pages_domains", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let path = rules::pages_project_path(&account.id, &args.project)?;
    let envelope = api.get(&format!("{path}/domains"), "").await?;
    let domains: Vec<Value> = envelope["result"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|domain| {
            json!({
                "name": domain["name"],
                "status": domain["status"],
                "verification_data": domain["verification_data"]
            })
        })
        .collect();
    Ok(json!({
        "status": "success",
        "output": {"project": args.project, "domains": domains}
    }))
}

fn domain_argument(domain: &str) -> Result<String> {
    if !valid_domain(domain) {
        bail!("domain must be a hostname such as www.example.com");
    }
    Ok(domain.trim().to_ascii_lowercase())
}

async fn pages_domain_add(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: DomainAddArgs =
        webagent_abilities::tool_arguments::read("cf_pages_domain_add", args)?;
    let domain = domain_argument(&args.domain)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let path = rules::pages_project_path(&account.id, &args.project)?;
    let added = api
        .call(
            reqwest::Method::POST,
            &format!("{path}/domains"),
            "",
            Some(&json!({"name": domain})),
        )
        .await?["result"]
        .clone();
    Ok(json!({
        "status": "success",
        "output": {
            "project": args.project,
            "domain": domain,
            "status_detail": added["status"],
            "next": "The domain needs a DNS record and its certificate issued; check cf_pages_domains."
        }
    }))
}

async fn pages_domain_remove(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: DomainRemoveArgs =
        webagent_abilities::tool_arguments::read("cf_pages_domain_remove", args)?;
    let domain = domain_argument(&args.domain)?;
    if args.confirm_name != domain {
        bail!("confirm_name must equal the domain being removed");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let path = rules::pages_project_path(&account.id, &args.project)?;
    api.call(
        reqwest::Method::DELETE,
        &format!("{path}/domains/{domain}"),
        "",
        None,
    )
    .await?;
    Ok(json!({
        "status": "success",
        "output": {"project": args.project, "removed_domain": domain}
    }))
}

fn environment(value: Option<&str>) -> Result<&str> {
    let environment = value.unwrap_or("production");
    if matches!(environment, "production" | "preview") {
        Ok(environment)
    } else {
        bail!("environment must be production or preview")
    }
}

async fn pages_env(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: EnvListArgs = webagent_abilities::tool_arguments::read("cf_pages_env", args)?;
    let environment = environment(args.environment.as_deref())?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let path = rules::pages_project_path(&account.id, &args.project)?;
    let project = api.get(&path, "").await?["result"].clone();
    let variables = &project["deployment_configs"][environment]["env_vars"];
    let listed: Vec<Value> = variables
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, variable)| {
            if variable["type"].as_str() == Some("secret_text") {
                json!({"name": name, "secret": true})
            } else {
                json!({"name": name, "value": variable["value"], "secret": false})
            }
        })
        .collect();
    Ok(json!({
        "status": "success",
        "output": {"project": args.project, "environment": environment, "variables": listed}
    }))
}

async fn env_write(
    host: &dyn NativeHost,
    credential: Option<&str>,
    account_id: Option<&str>,
    project: &str,
    environment: &str,
    name: &str,
    variable: Value,
) -> Result<Value> {
    let (_credential, api, account) = match pages_scope(host, credential, account_id).await? {
        Ok(scope) => scope,
        Err(reply) => return Ok(reply),
    };
    let path = rules::pages_project_path(&account.id, project)?;
    let body = json!({"deployment_configs": {(environment): {"env_vars": {(name): variable}}}});
    api.call(reqwest::Method::PATCH, &path, "", Some(&body))
        .await?;
    Ok(json!({
        "status": "success",
        "output": {
            "project": project,
            "environment": environment,
            "name": name,
            "next": "Secret values belong in cf_secret_set, not here."
        }
    }))
}

async fn pages_env_set(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: EnvSetArgs = webagent_abilities::tool_arguments::read("cf_pages_env_set", args)?;
    let environment = environment(args.environment.as_deref())?;
    if !valid_env_name(args.name.trim()) {
        bail!("name must be an environment variable name such as API_URL");
    }
    if args.value.contains('\0') || args.value.len() > 4096 {
        bail!("value must be 1 to 4096 bytes of text");
    }
    let variable = json!({"value": args.value, "type": "plain_text"});
    env_write(
        host,
        args.credential.as_deref(),
        args.account_id.as_deref(),
        &args.project,
        environment,
        args.name.trim(),
        variable,
    )
    .await
}

async fn pages_env_unset(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: EnvUnsetArgs = webagent_abilities::tool_arguments::read("cf_pages_env_unset", args)?;
    let environment = environment(args.environment.as_deref())?;
    if !valid_env_name(args.name.trim()) {
        bail!("name must be an environment variable name such as API_URL");
    }
    env_write(
        host,
        args.credential.as_deref(),
        args.account_id.as_deref(),
        &args.project,
        environment,
        args.name.trim(),
        Value::Null,
    )
    .await
}

async fn pages_delete(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: DeleteProjectArgs =
        webagent_abilities::tool_arguments::read("cf_pages_delete", args)?;
    if args.confirm_name != args.project {
        bail!("confirm_name must equal the project name");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let path = rules::pages_project_path(&account.id, &args.project)?;
    api.call(reqwest::Method::DELETE, &path, "", None).await?;
    Ok(json!({
        "status": "success",
        "output": {"account": {"id": account.id, "name": account.name}, "deleted_project": args.project}
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerListArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerGetArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerPullArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    name: String,
    folder: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerCreateArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    name: String,
    #[serde(default)]
    folder: Option<String>,
    #[serde(default)]
    template: Option<String>,
    #[serde(default)]
    compatibility_date: Option<String>,
}

#[expect(
    dead_code,
    reason = "argument contract: deny_unknown_fields accepts what tool.json allows; the action reads only some fields"
)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerDeployArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    name: String,
    folder: String,
    #[serde(default)]
    rollout_percent: Option<u64>,
    #[serde(default)]
    message: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerVersionsArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerRollbackArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    name: String,
    version_id: String,
    #[serde(default)]
    percentage: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerRoutesArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    zone: String,
    #[serde(default)]
    script: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerRouteAddArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    zone: String,
    pattern: String,
    script: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerRouteRemoveArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    zone: String,
    route_id: String,
    confirm_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerDomainsArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    script: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerDomainAddArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    zone_id: String,
    hostname: String,
    script: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerDomainRemoveArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    domain_id: String,
    confirm_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerSubdomainArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    name: String,
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerCronArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerCronSetArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    name: String,
    crons: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerDeleteArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    name: String,
    confirm_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SecretSetArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    target: String,
    name: String,
    secret_name: String,
    vault_key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SecretListArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    target: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SecretDeleteArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    target: String,
    name: String,
    secret_name: String,
    confirm_name: String,
}

async fn download_script(
    api: &Api,
    account: &rules::Account,
    name: &str,
) -> Result<(String, Vec<u8>)> {
    let path = rules::worker_script_path(&account.id, name)?;
    api.download(&path).await
}

/// The Worker's current settings, if the script exists.
async fn worker_settings(api: &Api, account: &rules::Account, name: &str) -> Result<Option<Value>> {
    let path = rules::worker_path(&account.id, name, "settings")?;
    match api.call(reqwest::Method::GET, &path, "", None).await {
        Ok(envelope) => Ok(Some(envelope["result"].clone())),
        Err(error) => {
            let text = format!("{error}").to_ascii_lowercase();
            if text.contains("10007") || text.contains("not found") {
                Ok(None)
            } else {
                Err(error)
            }
        }
    }
}

fn worker_bindings(settings: &Value) -> Vec<Value> {
    settings["bindings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|binding| {
            binding["type"].as_str() != Some("secret_text") || binding["text"].is_null()
        })
        .map(|binding| {
            let mut binding = binding.clone();
            if let Some(object) = binding.as_object_mut() {
                object.remove("text");
            }
            binding
        })
        .collect()
}

async fn upload_worker(
    api: &Api,
    account: &rules::Account,
    name: &str,
    config: &rules::workers::Config,
    modules: &[(String, Vec<u8>)],
    version: bool,
) -> Result<Value> {
    let metadata = config.metadata().to_string();
    let boundary = boundary(&format!("worker-{name}"), modules.len());
    let mut parts: Vec<rules::pages::FormFile<'_>> = Vec::with_capacity(modules.len() + 1);
    parts.push(rules::pages::FormFile {
        name: "metadata",
        filename: None,
        content_type: Some("application/json"),
        bytes: metadata.as_bytes(),
    });
    for (file, bytes) in modules {
        parts.push(rules::pages::FormFile {
            name: file,
            filename: Some(file),
            content_type: Some(rules::workers::module_content_type(file)),
            bytes,
        });
    }
    let form = rules::pages::multipart(&boundary, &[], &parts);
    let (method, path) = if version {
        (
            reqwest::Method::POST,
            rules::worker_path(&account.id, name, "versions")?,
        )
    } else {
        (
            reqwest::Method::PUT,
            rules::worker_script_path(&account.id, name)?,
        )
    };
    let envelope = api
        .send_raw(
            method,
            &path,
            "",
            &format!("multipart/form-data; boundary={boundary}"),
            form,
        )
        .await?;
    Ok(envelope["result"].clone())
}

async fn read_worker_folder(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    cancel: &CancellationToken,
    folder: &str,
    max_files: usize,
    max_file: u64,
) -> Result<(rules::workers::Config, Vec<(String, Vec<u8>)>)> {
    let config_path = join_path(folder, "worker.json");
    let text = read_text_opt(host, call, run, cancel, &config_path)
        .await?
        .ok_or_else(|| anyhow!("{folder} has no worker.json; create one with main, bindings and compatibility_date"))?;
    let config = rules::workers::Config::read(text.as_bytes())?;
    let listed = walk(host, call, run, cancel, folder, 12, max_files).await?;
    let mut modules = Vec::new();
    for (relative, path, size) in listed {
        if relative == "worker.json" || !rules::pages::deployable(&relative) {
            continue;
        }
        if relative.contains('/') {
            bail!("Module {relative} is nested; put every module in the folder root");
        }
        if !rules::workers::valid_module_name(&relative) {
            bail!("{relative} is not a valid module file name");
        }
        if size > max_file {
            bail!("{relative} is larger than {} MB", max_file / MIB);
        }
        modules.push((
            relative,
            read_file(host, call, run, cancel, &path, size).await?,
        ));
    }
    if !modules.iter().any(|(name, _)| name == &config.main) {
        bail!(
            "{} names main {}, which is not in the folder",
            config_path,
            config.main
        );
    }
    Ok((config, modules))
}

fn worker_requirements(config: &rules::workers::Config) -> Vec<String> {
    config.secrets().into_iter().map(str::to_owned).collect()
}

async fn workers_list(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: WorkerListArgs = webagent_abilities::tool_arguments::read("cf_workers_list", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let scripts = api
        .get(&rules::workers_scripts_path(&account.id)?, "")
        .await?;
    let scripts: Vec<Value> = scripts["result"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|script| {
            json!({
                "name": script["id"],
                "created_on": script["created_on"],
                "modified_on": script["modified_on"],
                "etag": script["etag"]
            })
        })
        .collect();
    let subdomain = api
        .get(&rules::account_worker_subdomain_path(&account.id)?, "")
        .await
        .ok()
        .and_then(|envelope| envelope["result"]["subdomain"].as_str().map(str::to_owned));
    let domains = api
        .get(&rules::account_worker_domains_path(&account.id)?, "")
        .await
        .ok()
        .and_then(|envelope| envelope["result"].as_array().cloned())
        .unwrap_or_default();
    let domains: Vec<Value> = domains
        .iter()
        .map(|domain| {
            json!({
                "id": domain["id"],
                "hostname": domain["hostname"],
                "service": domain["service"],
                "zone_name": domain["zone_name"]
            })
        })
        .collect();
    Ok(json!({
        "status": "success",
        "output": {
            "account": {"id": account.id, "name": account.name},
            "scripts": scripts,
            "workers_dev": subdomain.as_ref().map(|subdomain| format!("https://{subdomain}.workers.dev")),
            "custom_domains": domains,
            "note": "Zone routes are listed by cf_workers_routes with a zone ID."
        }
    }))
}

async fn workers_get(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: WorkerGetArgs = webagent_abilities::tool_arguments::read("cf_workers_get", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let settings = worker_settings(&api, &account, &args.name)
        .await?
        .ok_or_else(|| anyhow!("No Worker script named {}", args.name))?;
    let schedules = api
        .get(
            &rules::worker_path(&account.id, &args.name, "schedules")?,
            "",
        )
        .await
        .ok()
        .and_then(|envelope| envelope["result"]["schedules"].as_array().cloned())
        .unwrap_or_default();
    Ok(json!({
        "status": "success",
        "output": {
            "name": args.name,
            "bindings": settings["bindings"],
            "compatibility_date": settings["compatibility_date"],
            "compatibility_flags": settings["compatibility_flags"],
            "usage_model": settings["usage_model"],
            "observability": settings["observability"],
            "crons": schedules,
            "next": "cf_workers_pull downloads the script into the sandbox; cf_workers_deploy uploads a new version."
        }
    }))
}

async fn workers_pull(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let args: WorkerPullArgs = webagent_abilities::tool_arguments::read("cf_workers_pull", args)?;
    let folder = sandbox_folder(&args.folder)?;
    if host
        .dependency(call.sid, run, "sandbox_file")
        .await
        .is_err()
    {
        return Ok(json!({
            "status": "denied",
            "output": "cf_workers_pull writes this conversation's sandbox through sandbox_file, which this agent cannot use now"
        }));
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let settings = worker_settings(&api, &account, &args.name)
        .await?
        .ok_or_else(|| anyhow!("No Worker script named {}", args.name))?;
    let (content_type, body) = download_script(&api, &account, &args.name).await?;
    let parts = if content_type.contains("multipart") {
        rules::workers::parse_multipart(&content_type, &body)?
    } else {
        vec![rules::workers::Part {
            name: "index.js".into(),
            filename: Some("index.js".into()),
            content_type: Some("application/javascript+module".into()),
            bytes: body.clone(),
        }]
    };
    let mut written = Vec::new();
    let mut skipped = Vec::new();
    let mut main: Option<String> = None;
    for part in &parts {
        let file = part.filename.clone().unwrap_or_else(|| part.name.clone());
        if !rules::workers::valid_module_name(&file) {
            skipped.push(json!({"name": file, "reason": "not a plain module file name"}));
            continue;
        }
        let Ok(text) = std::str::from_utf8(&part.bytes) else {
            skipped
                .push(json!({"name": file, "reason": "binary module parts cannot be written yet"}));
            continue;
        };
        write_text(host, call, run, &cancel, &join_path(&folder, &file), text).await?;
        if main.is_none() && (file.ends_with(".js") || file.ends_with(".mjs")) {
            main = Some(file.clone());
        }
        written.push(file);
    }
    let main = main
        .or_else(|| written.first().cloned())
        .ok_or_else(|| anyhow!("The download held no text module to use as main"))?;
    let worker = json!({
        "main": main,
        "compatibility_date": settings["compatibility_date"],
        "compatibility_flags": settings["compatibility_flags"],
        "bindings": worker_bindings(&settings)
    });
    write_text(
        host,
        call,
        run,
        &cancel,
        &join_path(&folder, "worker.json"),
        &serde_json::to_string_pretty(&worker)?,
    )
    .await?;
    Ok(json!({
        "status": "success",
        "output": {
            "worker": args.name,
            "folder": folder,
            "main": main,
            "written": written,
            "skipped": skipped
        }
    }))
}

async fn workers_create(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let args: WorkerCreateArgs =
        webagent_abilities::tool_arguments::read("cf_workers_create", args)?;
    if !rules::workers::valid_script_name(&args.name) {
        bail!("name must use letters, digits, \"_\" and \"-\"");
    }
    if host
        .dependency(call.sid, run, "sandbox_file")
        .await
        .is_err()
    {
        return Ok(json!({
            "status": "denied",
            "output": "cf_workers_create reads this conversation's sandbox through sandbox_file, which this agent cannot use now"
        }));
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    if worker_settings(&api, &account, &args.name).await?.is_some() {
        bail!(
            "A Worker named {} already exists; deploy to it instead",
            args.name
        );
    }
    let limits = limits()?;
    let max_files = limits["worker_max_modules"].as_u64().unwrap_or(32) as usize;
    let max_file = limits["worker_max_module_mib"].as_u64().unwrap_or(10) * MIB;
    let folder = args
        .folder
        .as_deref()
        .map(sandbox_folder)
        .transpose()?
        .unwrap_or_else(|| format!("workers/{}", args.name));
    let (config, modules) = if let Some(name) = args.template.as_deref() {
        let template = rules::workers::template(name).ok_or_else(|| {
            anyhow!("template must be hello, json-api, static-redirect or kv-cache")
        })?;
        for (file, source) in &template.files {
            write_text(host, call, run, &cancel, &join_path(&folder, file), source).await?;
        }
        let worker = json!({
            "main": template.main,
            "compatibility_date": args.compatibility_date,
            "bindings": []
        });
        write_text(
            host,
            call,
            run,
            &cancel,
            &join_path(&folder, "worker.json"),
            &serde_json::to_string_pretty(&worker)?,
        )
        .await?;
        read_worker_folder(host, call, run, &cancel, &folder, max_files, max_file).await?
    } else {
        read_worker_folder(host, call, run, &cancel, &folder, max_files, max_file).await?
    };
    let result = upload_worker(&api, &account, &args.name, &config, &modules, false).await?;
    Ok(json!({
        "status": "success",
        "output": {
            "name": args.name,
            "folder": folder,
            "id": result["id"],
            "etag": result["etag"],
            "modules": modules.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>(),
            "secrets_required": worker_requirements(&config),
            "next": "Set declared secrets with cf_secret_set, then enable a route or workers.dev subdomain."
        }
    }))
}

async fn worker_versions(api: &Api, account: &rules::Account, name: &str) -> Result<Vec<Value>> {
    let path = rules::worker_path(&account.id, name, "versions")?;
    let envelope = api.get(&path, "").await?;
    Ok(envelope["result"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|version| {
            json!({
                "id": version["id"],
                "created_on": version["created_on"],
                "message": version["annotations"]["workers/message"]
            })
        })
        .collect())
}

async fn workers_versions(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: WorkerVersionsArgs =
        webagent_abilities::tool_arguments::read("cf_workers_versions", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let path = rules::worker_path(&account.id, &args.name, "deployments")?;
    let deployments = api.get(&path, "").await?;
    let deployments: Vec<Value> = deployments["result"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|deployment| {
            json!({
                "id": deployment["id"],
                "created_on": deployment["created_on"],
                "strategy": deployment["strategy"],
                "versions": deployment["versions"]
            })
        })
        .collect();
    Ok(json!({
        "status": "success",
        "output": {
            "name": args.name,
            "versions": worker_versions(&api, &account, &args.name).await.unwrap_or_default(),
            "deployments": deployments
        }
    }))
}

async fn workers_deploy(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let args: WorkerDeployArgs =
        webagent_abilities::tool_arguments::read("cf_workers_deploy", args)?;
    if !rules::workers::valid_script_name(&args.name) {
        bail!("name must use letters, digits, \"_\" and \"-\"");
    }
    if args
        .rollout_percent
        .is_some_and(|percent| percent == 0 || percent > 100)
    {
        bail!("rollout_percent must be 1 to 100");
    }
    let folder = sandbox_folder(&args.folder)?;
    if host
        .dependency(call.sid, run, "sandbox_file")
        .await
        .is_err()
    {
        return Ok(json!({
            "status": "denied",
            "output": "cf_workers_deploy reads this conversation's sandbox through sandbox_file, which this agent cannot use now"
        }));
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let limits = limits()?;
    let max_files = limits["worker_max_modules"].as_u64().unwrap_or(32) as usize;
    let max_file = limits["worker_max_module_mib"].as_u64().unwrap_or(10) * MIB;
    let (config, modules) =
        read_worker_folder(host, call, run, &cancel, &folder, max_files, max_file).await?;
    let previous = worker_versions(&api, &account, &args.name)
        .await
        .ok()
        .and_then(|versions| {
            versions
                .first()
                .and_then(|version| version["id"].clone().as_str().map(str::to_owned))
        });
    let percent = args.rollout_percent.unwrap_or(100);
    let result = if percent >= 100 {
        upload_worker(&api, &account, &args.name, &config, &modules, false).await?
    } else {
        let version = upload_worker(&api, &account, &args.name, &config, &modules, true).await?;
        let version_id = version["id"]
            .as_str()
            .ok_or_else(|| anyhow!("Cloudflare did not return a version ID"))?;
        let body = json!({
            "strategy": "percentage",
            "versions": [{"version_id": version_id, "percentage": percent}]
        });
        let path = rules::worker_path(&account.id, &args.name, "deployments")?;
        let deployed = api
            .call(reqwest::Method::POST, &path, "", Some(&body))
            .await?["result"]
            .clone();
        json!({"version_id": version_id, "deployment": deployed, "percentage": percent})
    };
    Ok(json!({
        "status": "success",
        "output": {
            "name": args.name,
            "folder": folder,
            "modules": modules.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>(),
            "previous_version": previous,
            "result": result,
            "secrets_required": worker_requirements(&config),
            "next": "Set declared secrets with cf_secret_set, and enable a route or workers.dev subdomain."
        }
    }))
}

async fn workers_rollback(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: WorkerRollbackArgs =
        webagent_abilities::tool_arguments::read("cf_workers_rollback", args)?;
    if !rules::valid_version_id(&args.version_id) {
        bail!("version_id must be a version ID from cf_workers_versions");
    }
    let percentage = args.percentage.unwrap_or(100).clamp(1, 100);
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let versions = worker_versions(&api, &account, &args.name).await?;
    if !versions
        .iter()
        .any(|version| version["id"] == args.version_id)
    {
        bail!("No version {} for {}", args.version_id, args.name);
    }
    let body = json!({
        "strategy": "percentage",
        "versions": [{"version_id": args.version_id, "percentage": percentage}]
    });
    let path = rules::worker_path(&account.id, &args.name, "deployments")?;
    let deployed = api
        .call(reqwest::Method::POST, &path, "", Some(&body))
        .await?["result"]
        .clone();
    Ok(json!({
        "status": "success",
        "output": {
            "name": args.name,
            "version_id": args.version_id,
            "percentage": percentage,
            "deployment": deployed
        }
    }))
}

async fn workers_routes(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: WorkerRoutesArgs =
        webagent_abilities::tool_arguments::read("cf_workers_routes", args)?;
    let (_credential, api, _account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let envelope = api.get(&rules::zone_routes_path(&args.zone)?, "").await?;
    let routes: Vec<Value> = envelope["result"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|route| {
            args.script
                .as_deref()
                .is_none_or(|script| route["script"].as_str() == Some(script))
        })
        .map(|route| {
            json!({
                "id": route["id"],
                "pattern": route["pattern"],
                "script": route["script"]
            })
        })
        .collect();
    Ok(json!({
        "status": "success",
        "output": {"zone": args.zone, "routes": routes}
    }))
}

fn route_pattern(pattern: &str) -> Result<&str> {
    if pattern.trim().is_empty()
        || pattern.len() > 256
        || pattern
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
        || !pattern.contains('/')
    {
        bail!("pattern must be a route such as example.com/*");
    }
    Ok(pattern)
}

async fn worker_route_add(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: WorkerRouteAddArgs =
        webagent_abilities::tool_arguments::read("cf_workers_route_add", args)?;
    let pattern = route_pattern(args.pattern.trim())?;
    if !rules::workers::valid_script_name(&args.script) {
        bail!("script must be a Worker name");
    }
    let (_credential, api, _account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let route = api
        .call(
            reqwest::Method::POST,
            &rules::zone_routes_path(&args.zone)?,
            "",
            Some(&json!({"pattern": pattern, "script": args.script})),
        )
        .await?["result"]
        .clone();
    Ok(json!({
        "status": "success",
        "output": {"zone": args.zone, "route": {"id": route["id"], "pattern": route["pattern"], "script": route["script"]}}
    }))
}

async fn worker_route_remove(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: WorkerRouteRemoveArgs =
        webagent_abilities::tool_arguments::read("cf_workers_route_remove", args)?;
    if args.confirm_name != args.route_id {
        bail!("confirm_name must equal the route ID");
    }
    let (_credential, api, _account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    api.call(
        reqwest::Method::DELETE,
        &rules::zone_route_path(&args.zone, &args.route_id)?,
        "",
        None,
    )
    .await?;
    Ok(json!({
        "status": "success",
        "output": {"zone": args.zone, "removed_route": args.route_id}
    }))
}

async fn workers_domains(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: WorkerDomainsArgs =
        webagent_abilities::tool_arguments::read("cf_workers_domains", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let envelope = api
        .get(&rules::account_worker_domains_path(&account.id)?, "")
        .await?;
    let domains: Vec<Value> = envelope["result"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|domain| {
            args.script
                .as_deref()
                .is_none_or(|script| domain["service"].as_str() == Some(script))
        })
        .map(|domain| {
            json!({
                "id": domain["id"],
                "hostname": domain["hostname"],
                "service": domain["service"],
                "zone_name": domain["zone_name"],
                "environment": domain["environment"]
            })
        })
        .collect();
    Ok(json!({
        "status": "success",
        "output": {"account": {"id": account.id, "name": account.name}, "domains": domains}
    }))
}

async fn worker_domain_add(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: WorkerDomainAddArgs =
        webagent_abilities::tool_arguments::read("cf_workers_domain_add", args)?;
    if !rules::valid_zone(&args.zone_id) {
        bail!("zone_id must be a Cloudflare zone ID");
    }
    let hostname = domain_argument(&args.hostname)?;
    if !rules::workers::valid_script_name(&args.script) {
        bail!("script must be a Worker name");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let domain = api
        .call(
            reqwest::Method::PUT,
            &rules::account_worker_domains_path(&account.id)?,
            "",
            Some(&json!({
                "zone_id": args.zone_id,
                "hostname": hostname,
                "service": args.script,
                "environment": "production"
            })),
        )
        .await?["result"]
        .clone();
    Ok(json!({
        "status": "success",
        "output": {"hostname": hostname, "script": args.script, "domain": domain}
    }))
}

async fn worker_domain_remove(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: WorkerDomainRemoveArgs =
        webagent_abilities::tool_arguments::read("cf_workers_domain_remove", args)?;
    if args.confirm_name != args.domain_id {
        bail!("confirm_name must equal the custom-domain ID");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    api.call(
        reqwest::Method::DELETE,
        &rules::worker_domain_path(&account.id, &args.domain_id)?,
        "",
        None,
    )
    .await?;
    Ok(json!({
        "status": "success",
        "output": {"removed_domain": args.domain_id}
    }))
}

async fn workers_subdomain(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: WorkerSubdomainArgs =
        webagent_abilities::tool_arguments::read("cf_workers_subdomain", args)?;
    if !rules::workers::valid_script_name(&args.name) {
        bail!("name must use letters, digits, \"_\" and \"-\"");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    api.call(
        reqwest::Method::POST,
        &rules::worker_path(&account.id, &args.name, "subdomain")?,
        "",
        Some(&json!({"enabled": args.enabled})),
    )
    .await?;
    let subdomain = api
        .get(&rules::account_worker_subdomain_path(&account.id)?, "")
        .await
        .ok()
        .and_then(|envelope| envelope["result"]["subdomain"].as_str().map(str::to_owned));
    Ok(json!({
        "status": "success",
        "output": {
            "name": args.name,
            "enabled": args.enabled,
            "url": if args.enabled {
                subdomain.map(|subdomain| format!("https://{}.{}.workers.dev", args.name, subdomain))
            } else {
                None
            }
        }
    }))
}

async fn workers_cron(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: WorkerCronArgs = webagent_abilities::tool_arguments::read("cf_workers_cron", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let envelope = api
        .get(
            &rules::worker_path(&account.id, &args.name, "schedules")?,
            "",
        )
        .await?;
    Ok(json!({
        "status": "success",
        "output": {"name": args.name, "crons": envelope["result"]["schedules"]}
    }))
}

async fn workers_cron_set(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: WorkerCronSetArgs =
        webagent_abilities::tool_arguments::read("cf_workers_cron_set", args)?;
    if args.crons.len() > 8 {
        bail!("At most 8 cron triggers are supported");
    }
    for cron in &args.crons {
        if cron.trim().is_empty() || cron.len() > 64 || cron.chars().any(char::is_control) {
            bail!("Each cron trigger must be 1 to 64 characters");
        }
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    api.call(
        reqwest::Method::PUT,
        &rules::worker_path(&account.id, &args.name, "schedules")?,
        "",
        Some(&json!({"crons": args.crons})),
    )
    .await?;
    Ok(json!({
        "status": "success",
        "output": {"name": args.name, "crons": args.crons}
    }))
}

async fn workers_delete(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: WorkerDeleteArgs =
        webagent_abilities::tool_arguments::read("cf_workers_delete", args)?;
    if args.confirm_name != args.name {
        bail!("confirm_name must equal the Worker name");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    api.call(
        reqwest::Method::DELETE,
        &rules::worker_script_path(&account.id, &args.name)?,
        "",
        None,
    )
    .await?;
    Ok(json!({
        "status": "success",
        "output": {"deleted_worker": args.name}
    }))
}

/// The secret value for `name` from the caller's vault; never returned.
async fn vault_value(
    host: &dyn NativeHost,
    name: &str,
) -> Result<std::result::Result<String, Value>> {
    if !webagent_native_tools::vault::valid_name(name) {
        bail!("vault_key must be 1 to 64 letters, digits, \"_\" or \"-\"");
    }
    let store = host.store();
    if host.actor() != store.current_user_id() {
        bail!("Use an owner-private conversation for secrets");
    }
    let record = store
        .get(&format!("core_vault:{name}"))
        .await?
        .unwrap_or(Value::Null);
    let value = record["value"].as_str().filter(|value| !value.is_empty());
    let Some(value) = value else {
        return Ok(Err(json!({
            "status": "error",
            "error_kind": "credential_missing",
            "output": format!(
                "No credential named \"{name}\" is stored. {}",
                webagent_native_tools::vault::MISSING_HINT
            ),
            "credential": name
        })));
    };
    if record["origin"].as_str() != Some(rules::CREDENTIAL_ORIGIN) || record["purpose"] == "sign_in"
    {
        return Ok(Err(json!({
            "status": "error",
            "error_kind": "credential_rejected",
            "output": format!("Credential \"{name}\" was saved for another origin."),
            "credential": name
        })));
    }
    Ok(Ok(value.to_owned()))
}

fn secret_target(target: &str) -> Result<&str> {
    if matches!(target, "worker" | "pages") {
        Ok(target)
    } else {
        bail!("target must be worker or pages")
    }
}

async fn secret_set(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: SecretSetArgs = webagent_abilities::tool_arguments::read("cf_secret_set", args)?;
    let target = secret_target(&args.target)?;
    if !rules::valid_env_name(&args.secret_name) {
        bail!("secret_name must be a JavaScript identifier such as API_KEY");
    }
    let value = match vault_value(host, &args.vault_key).await? {
        Ok(value) => value,
        Err(reply) => return Ok(reply),
    };
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    if target == "worker" {
        if !rules::workers::valid_script_name(&args.name) {
            bail!("name must be a Worker name");
        }
        api.call(
            reqwest::Method::PUT,
            &rules::worker_path(&account.id, &args.name, "secrets")?,
            "",
            Some(&json!({"name": args.secret_name, "text": value, "type": "secret_text"})),
        )
        .await?;
    } else {
        let path = rules::pages_project_path(&account.id, &args.name)?;
        let body = json!({
            "deployment_configs": {"production": {"env_vars": {(args.secret_name.clone()): {"value": value, "type": "secret_text"}}}}
        });
        api.call(reqwest::Method::PATCH, &path, "", Some(&body))
            .await?;
    }
    Ok(json!({
        "status": "success",
        "output": {
            "target": target,
            "name": args.name,
            "secret_name": args.secret_name,
            "next": "The value stays in the vault; it is never shown here."
        }
    }))
}

async fn secret_list(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: SecretListArgs = webagent_abilities::tool_arguments::read("cf_secret_list", args)?;
    let target = secret_target(&args.target)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let names: Vec<Value> = if target == "worker" {
        if !rules::workers::valid_script_name(&args.name) {
            bail!("name must be a Worker name");
        }
        api.get(&rules::worker_path(&account.id, &args.name, "secrets")?, "")
            .await?["result"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|secret| secret["name"].as_str())
            .map(|name| json!(name))
            .collect()
    } else {
        let path = rules::pages_project_path(&account.id, &args.name)?;
        let project = api.get(&path, "").await?["result"].clone();
        project["deployment_configs"]["production"]["env_vars"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, variable)| variable["type"].as_str() == Some("secret_text"))
            .map(|(name, _)| json!(name))
            .collect()
    };
    Ok(json!({
        "status": "success",
        "output": {"target": target, "name": args.name, "secrets": names}
    }))
}

async fn secret_delete(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: SecretDeleteArgs =
        webagent_abilities::tool_arguments::read("cf_secret_delete", args)?;
    let target = secret_target(&args.target)?;
    if !rules::valid_env_name(&args.secret_name) {
        bail!("secret_name must be a JavaScript identifier such as API_KEY");
    }
    if args.confirm_name != args.secret_name {
        bail!("confirm_name must equal the secret name");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    if target == "worker" {
        api.call(
            reqwest::Method::DELETE,
            &rules::worker_secret_path(&account.id, &args.name, &args.secret_name)?,
            "",
            None,
        )
        .await?;
    } else {
        let path = rules::pages_project_path(&account.id, &args.name)?;
        let body = json!({
            "deployment_configs": {"production": {"env_vars": {(args.secret_name.clone()): Value::Null}}}
        });
        api.call(reqwest::Method::PATCH, &path, "", Some(&body))
            .await?;
    }
    Ok(json!({
        "status": "success",
        "output": {"target": target, "name": args.name, "deleted_secret": args.secret_name}
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ZoneListArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DnsListArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    zone: String,
    #[serde(default, rename = "type")]
    record_type: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DnsUpsertArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    zone: String,
    #[serde(rename = "type")]
    record_type: String,
    name: String,
    content: String,
    #[serde(default)]
    ttl: Option<u64>,
    #[serde(default)]
    proxied: Option<bool>,
    #[serde(default)]
    priority: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DnsDeleteArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    zone: String,
    record_id: String,
    confirm_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CacheUrlsArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    zone: String,
    urls: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CacheAllArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    zone: String,
    confirm_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KvListArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KvCreateArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    title: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KvDeleteNamespaceArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    namespace_id: String,
    confirm_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KvKeysArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    namespace_id: String,
    #[serde(default)]
    prefix: Option<String>,
    #[serde(default)]
    limit: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KvGetArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    namespace_id: String,
    key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KvPutArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    namespace_id: String,
    key: String,
    value: String,
    #[serde(default)]
    expiration_ttl: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KvDeleteArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    namespace_id: String,
    key: String,
    confirm_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct D1ListArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct D1CreateArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct D1DeleteArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    database_id: String,
    confirm_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct D1SqlArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    database_id: String,
    sql: String,
    #[serde(default)]
    params: Option<Vec<Value>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QueueListArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QueueCreateArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QueueDeleteArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    queue_id: String,
    confirm_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QueueSendArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    queue_id: String,
    body: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct R2ListArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct R2CreateArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct R2DeleteArgs {
    #[serde(default)]
    credential: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    name: String,
    confirm_name: String,
}

/// The zone's ID and name, from an ID or a domain name.
async fn resolve_zone(api: &Api, zone: &str) -> Result<(String, String)> {
    let zone = zone.trim();
    if rules::valid_zone(zone) {
        let envelope = api.get(&rules::zone_path(zone)?, "").await?;
        let name = envelope["result"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        return Ok((zone.to_owned(), name));
    }
    if !rules::storage::valid_record_name(zone) {
        bail!("zone must be a zone ID or a domain name");
    }
    let envelope = api.get("/zones", &rules::query(&[("name", zone)])).await?;
    let first = envelope["result"]
        .as_array()
        .and_then(|zones| zones.first())
        .ok_or_else(|| anyhow!("No zone named {zone} is reachable with this token"))?;
    let id = first["id"]
        .as_str()
        .ok_or_else(|| anyhow!("Cloudflare returned a zone without an ID"))?;
    Ok((
        id.to_owned(),
        first["name"].as_str().unwrap_or(zone).to_owned(),
    ))
}

/// The full record name for `name` below `zone`: `@` is the apex, a bare label is a
/// subdomain of the zone, and a full hostname is kept.
fn full_record_name(name: &str, zone: &str) -> String {
    let name = name.trim().trim_end_matches('.').to_ascii_lowercase();
    if name == "@" || name.is_empty() {
        return zone.to_ascii_lowercase();
    }
    if name == zone.to_ascii_lowercase()
        || name.ends_with(&format!(".{}", zone.to_ascii_lowercase()))
    {
        return name;
    }
    format!("{name}.{}", zone.to_ascii_lowercase())
}

fn compact_record(record: &Value) -> Value {
    json!({
        "id": record["id"],
        "type": record["type"],
        "name": record["name"],
        "content": record["content"],
        "ttl": record["ttl"],
        "proxied": record["proxied"],
        "priority": record["priority"]
    })
}

async fn zones_list(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: ZoneListArgs = webagent_abilities::tool_arguments::read("cf_zones_list", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let envelope = api
        .get(
            "/zones",
            &rules::query(&[("account.id", &account.id), ("per_page", "50")]),
        )
        .await?;
    let zones: Vec<Value> = envelope["result"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|zone| {
            json!({
                "id": zone["id"],
                "name": zone["name"],
                "status": zone["status"],
                "plan": zone["plan"]["name"],
                "name_servers": zone["name_servers"]
            })
        })
        .collect();
    Ok(json!({
        "status": "success",
        "output": {"account": {"id": account.id, "name": account.name}, "zones": zones, "total_count": total(&envelope)}
    }))
}

async fn dns_list(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: DnsListArgs = webagent_abilities::tool_arguments::read("cf_dns_list", args)?;
    let (_credential, api, _account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let (zone_id, zone_name) = resolve_zone(&api, &args.zone).await?;
    let mut pairs: Vec<(String, String)> = vec![("per_page".into(), "100".into())];
    if let Some(record_type) = args.record_type.as_deref() {
        let record_type = rules::storage::record_type(record_type)
            .ok_or_else(|| anyhow!("Unsupported record type"))?;
        pairs.push(("type".into(), record_type));
    }
    if let Some(name) = args.name.as_deref() {
        if !rules::storage::valid_record_name(name) {
            bail!("name must be a record name");
        }
        pairs.push(("name".into(), full_record_name(name, &zone_name)));
    }
    let pairs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    let envelope = api
        .get(&rules::dns_records_path(&zone_id)?, &rules::query(&pairs))
        .await?;
    let records: Vec<Value> = envelope["result"]
        .as_array()
        .into_iter()
        .flatten()
        .map(compact_record)
        .collect();
    Ok(json!({
        "status": "success",
        "output": {"zone": {"id": zone_id, "name": zone_name}, "records": records, "total_count": total(&envelope)}
    }))
}

async fn dns_upsert(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: DnsUpsertArgs = webagent_abilities::tool_arguments::read("cf_dns_upsert", args)?;
    let record_type = rules::storage::record_type(&args.record_type)
        .ok_or_else(|| anyhow!("Unsupported record type"))?;
    if !rules::storage::valid_record_name(&args.name) {
        bail!("name must be a record name");
    }
    if args.content.trim().is_empty() || args.content.len() > 2048 {
        bail!("content must be 1 to 2048 bytes");
    }
    let (_credential, api, _account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let (zone_id, zone_name) = resolve_zone(&api, &args.zone).await?;
    let name = full_record_name(&args.name, &zone_name);
    let mut body = json!({
        "type": record_type,
        "name": name,
        "content": args.content,
        "ttl": args.ttl.unwrap_or(1)
    });
    if let Some(proxied) = args.proxied {
        body["proxied"] = json!(proxied);
    }
    if let Some(priority) = args.priority {
        body["priority"] = json!(priority);
    }
    let existing = api
        .get(
            &rules::dns_records_path(&zone_id)?,
            &rules::query(&[("type", &record_type), ("name", &name)]),
        )
        .await?;
    let before = existing["result"]
        .as_array()
        .and_then(|records| records.first())
        .map(compact_record);
    let record = if let Some(id) = before.as_ref().and_then(|record| record["id"].as_str()) {
        api.call(
            reqwest::Method::PUT,
            &rules::dns_record_path(&zone_id, id)?,
            "",
            Some(&body),
        )
        .await?["result"]
            .clone()
    } else {
        api.call(
            reqwest::Method::POST,
            &rules::dns_records_path(&zone_id)?,
            "",
            Some(&body),
        )
        .await?["result"]
            .clone()
    };
    let action = if before.is_some() {
        "updated"
    } else {
        "created"
    };
    Ok(json!({
        "status": "success",
        "output": {
            "zone": {"id": zone_id, "name": zone_name},
            "action": action,
            "before": before,
            "record": compact_record(&record)
        }
    }))
}

async fn dns_delete(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: DnsDeleteArgs = webagent_abilities::tool_arguments::read("cf_dns_delete", args)?;
    let (_credential, api, _account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let (zone_id, zone_name) = resolve_zone(&api, &args.zone).await?;
    if !rules::valid_version_id(&args.record_id) {
        bail!("record_id must be a DNS record ID");
    }
    let path = rules::dns_record_path(&zone_id, &args.record_id)?;
    let record = api.get(&path, "").await?["result"].clone();
    let name = record["name"].as_str().unwrap_or_default();
    if args.confirm_name != name {
        bail!("confirm_name must equal the record name ({name})");
    }
    api.call(reqwest::Method::DELETE, &path, "", None).await?;
    Ok(json!({
        "status": "success",
        "output": {"zone": {"id": zone_id, "name": zone_name}, "deleted": compact_record(&record)}
    }))
}

async fn cache_purge_urls(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: CacheUrlsArgs =
        webagent_abilities::tool_arguments::read("cf_cache_purge_urls", args)?;
    if args.urls.is_empty() || args.urls.len() > 30 {
        bail!("urls must hold 1 to 30 URLs");
    }
    for url in &args.urls {
        if !(url.starts_with("http://") || url.starts_with("https://")) || url.len() > 2048 {
            bail!("Each URL must start with http:// or https:// and be at most 2048 bytes");
        }
    }
    let (_credential, api, _account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let (zone_id, zone_name) = resolve_zone(&api, &args.zone).await?;
    api.call(
        reqwest::Method::POST,
        &rules::purge_cache_path(&zone_id)?,
        "",
        Some(&json!({"files": args.urls})),
    )
    .await?;
    Ok(json!({
        "status": "success",
        "output": {"zone": {"id": zone_id, "name": zone_name}, "purged_urls": args.urls}
    }))
}

async fn cache_purge_all(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: CacheAllArgs = webagent_abilities::tool_arguments::read("cf_cache_purge_all", args)?;
    let (_credential, api, _account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let (zone_id, zone_name) = resolve_zone(&api, &args.zone).await?;
    if args.confirm_name != zone_name {
        bail!("confirm_name must equal the zone name ({zone_name})");
    }
    api.call(
        reqwest::Method::POST,
        &rules::purge_cache_path(&zone_id)?,
        "",
        Some(&json!({"purge_everything": true})),
    )
    .await?;
    Ok(json!({
        "status": "success",
        "output": {"zone": {"id": zone_id, "name": zone_name}, "purged_everything": true}
    }))
}

async fn kv_namespaces(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: KvListArgs = webagent_abilities::tool_arguments::read("cf_kv_namespaces", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let envelope = api
        .get(&rules::kv_namespaces_path(&account.id)?, "?per_page=100")
        .await?;
    let namespaces: Vec<Value> = envelope["result"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|namespace| json!({"id": namespace["id"], "title": namespace["title"]}))
        .collect();
    Ok(json!({
        "status": "success",
        "output": {"account": {"id": account.id, "name": account.name}, "namespaces": namespaces, "total_count": total(&envelope)}
    }))
}

async fn kv_create_namespace(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: KvCreateArgs =
        webagent_abilities::tool_arguments::read("cf_kv_create_namespace", args)?;
    let title = args.title.trim();
    if title.is_empty() || title.len() > 64 || title.chars().any(char::is_control) {
        bail!("title must be 1 to 64 characters of text");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let namespace = api
        .call(
            reqwest::Method::POST,
            &rules::kv_namespaces_path(&account.id)?,
            "",
            Some(&json!({"title": title})),
        )
        .await?["result"]
        .clone();
    Ok(json!({
        "status": "success",
        "output": {"namespace": {"id": namespace["id"], "title": namespace["title"]}}
    }))
}

/// The namespace's title, or an error naming the missing ID.
async fn namespace_title(api: &Api, account: &rules::Account, id: &str) -> Result<String> {
    let envelope = api
        .get(&rules::kv_namespaces_path(&account.id)?, "?per_page=100")
        .await?;
    envelope["result"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|namespace| namespace["id"].as_str() == Some(id))
        .and_then(|namespace| namespace["title"].as_str().map(str::to_owned))
        .ok_or_else(|| anyhow!("No KV namespace {id} in this account"))
}

async fn kv_delete_namespace(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: KvDeleteNamespaceArgs =
        webagent_abilities::tool_arguments::read("cf_kv_delete_namespace", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let title = namespace_title(&api, &account, &args.namespace_id).await?;
    if args.confirm_name != title {
        bail!("confirm_name must equal the namespace title ({title})");
    }
    api.call(
        reqwest::Method::DELETE,
        &rules::kv_namespace_path(&account.id, &args.namespace_id)?,
        "",
        None,
    )
    .await?;
    Ok(json!({
        "status": "success",
        "output": {"deleted_namespace": {"id": args.namespace_id, "title": title}}
    }))
}

async fn kv_keys(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: KvKeysArgs = webagent_abilities::tool_arguments::read("cf_kv_keys", args)?;
    let limit = args.limit.unwrap_or(100).clamp(1, 1000).to_string();
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let mut pairs: Vec<(&str, &str)> = vec![("limit", &limit)];
    if let Some(prefix) = args.prefix.as_deref().filter(|prefix| !prefix.is_empty()) {
        if prefix.len() > 512 || prefix.chars().any(char::is_control) {
            bail!("prefix must be at most 512 bytes without control characters");
        }
        pairs.push(("prefix", prefix));
    }
    let envelope = api
        .get(
            &rules::kv_keys_path(&account.id, &args.namespace_id)?,
            &rules::query(&pairs),
        )
        .await?;
    let keys: Vec<Value> = envelope["result"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|key| json!({"name": key["name"], "expiration": key["expiration"], "metadata": key["metadata"]}))
        .collect();
    Ok(json!({
        "status": "success",
        "output": {"namespace_id": args.namespace_id, "keys": keys}
    }))
}

async fn kv_get(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: KvGetArgs = webagent_abilities::tool_arguments::read("cf_kv_get", args)?;
    if !rules::storage::valid_kv_key(&args.key) {
        bail!("key must be 1 to 512 bytes without control characters");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let (_content_type, bytes) = download_script_like(
        &api,
        &rules::kv_value_path(&account.id, &args.namespace_id, &args.key)?,
    )
    .await?;
    let (value, encoding) = match std::str::from_utf8(&bytes) {
        Ok(text) => (text.to_owned(), "utf-8"),
        Err(_) => (
            base64::engine::general_purpose::STANDARD.encode(&bytes),
            "base64",
        ),
    };
    Ok(json!({
        "status": "success",
        "output": {
            "namespace_id": args.namespace_id,
            "key": args.key,
            "value": value,
            "encoding": encoding,
            "bytes": bytes.len()
        }
    }))
}

/// Download bytes from an API path (KV values are raw, not JSON).
async fn download_script_like(api: &Api, path: &str) -> Result<(String, Vec<u8>)> {
    api.download(path).await
}

async fn kv_put(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: KvPutArgs = webagent_abilities::tool_arguments::read("cf_kv_put", args)?;
    if !rules::storage::valid_kv_key(&args.key) {
        bail!("key must be 1 to 512 bytes without control characters");
    }
    if args.value.len() > 256 * 1024 {
        bail!("value must be at most 256 KB inline");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let query = match args.expiration_ttl {
        Some(ttl) if ttl > 0 => rules::query(&[("expiration_ttl", &ttl.to_string())]),
        _ => String::new(),
    };
    api.send_raw(
        reqwest::Method::PUT,
        &rules::kv_value_path(&account.id, &args.namespace_id, &args.key)?,
        &query,
        "text/plain; charset=utf-8",
        args.value.clone().into_bytes(),
    )
    .await?;
    Ok(json!({
        "status": "success",
        "output": {"namespace_id": args.namespace_id, "key": args.key, "bytes": args.value.len()}
    }))
}

async fn kv_delete(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: KvDeleteArgs = webagent_abilities::tool_arguments::read("cf_kv_delete", args)?;
    if !rules::storage::valid_kv_key(&args.key) {
        bail!("key must be 1 to 512 bytes without control characters");
    }
    if args.confirm_name != args.key {
        bail!("confirm_name must equal the key");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    api.call(
        reqwest::Method::DELETE,
        &rules::kv_value_path(&account.id, &args.namespace_id, &args.key)?,
        "",
        None,
    )
    .await?;
    Ok(json!({
        "status": "success",
        "output": {"deleted_key": args.key, "namespace_id": args.namespace_id}
    }))
}

async fn d1_databases(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: D1ListArgs = webagent_abilities::tool_arguments::read("cf_d1_databases", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let envelope = api
        .get(&rules::d1_databases_path(&account.id)?, "?per_page=100")
        .await?;
    let databases: Vec<Value> = envelope["result"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|database| {
            json!({
                "id": database["uuid"],
                "name": database["name"],
                "created_at": database["created_at"],
                "num_tables": database["num_tables"]
            })
        })
        .collect();
    Ok(json!({
        "status": "success",
        "output": {"account": {"id": account.id, "name": account.name}, "databases": databases, "total_count": total(&envelope)}
    }))
}

async fn d1_create(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: D1CreateArgs = webagent_abilities::tool_arguments::read("cf_d1_create", args)?;
    let name = args.name.trim();
    if name.is_empty() || name.len() > 64 || name.chars().any(char::is_control) {
        bail!("name must be 1 to 64 characters of text");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let database = api
        .call(
            reqwest::Method::POST,
            &rules::d1_databases_path(&account.id)?,
            "",
            Some(&json!({"name": name})),
        )
        .await?["result"]
        .clone();
    Ok(json!({
        "status": "success",
        "output": {"database": {"id": database["uuid"], "name": database["name"]}}
    }))
}

async fn d1_delete(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: D1DeleteArgs = webagent_abilities::tool_arguments::read("cf_d1_delete", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let envelope = api
        .get(&rules::d1_databases_path(&account.id)?, "?per_page=100")
        .await?;
    let name = envelope["result"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|database| database["uuid"].as_str() == Some(args.database_id.as_str()))
        .and_then(|database| database["name"].as_str())
        .ok_or_else(|| anyhow!("No D1 database {} in this account", args.database_id))?;
    if args.confirm_name != name {
        bail!("confirm_name must equal the database name ({name})");
    }
    api.call(
        reqwest::Method::DELETE,
        &rules::d1_database_path(&account.id, &args.database_id)?,
        "",
        None,
    )
    .await?;
    Ok(json!({
        "status": "success",
        "output": {"deleted_database": {"id": args.database_id, "name": name}}
    }))
}

async fn d1_run(host: &dyn NativeHost, args: &Value, name: &str, read_only: bool) -> Result<Value> {
    let args: D1SqlArgs = webagent_abilities::tool_arguments::read(name, args)?;
    if args.sql.trim().is_empty() || args.sql.len() > 100_000 {
        bail!("sql must be 1 to 100000 bytes");
    }
    if read_only {
        rules::storage::read_only_sql(&args.sql)?;
    }
    let params = args.params.unwrap_or_default();
    if params.len() > 100 {
        bail!("At most 100 parameters are supported");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let mut body = json!({"sql": args.sql});
    if !params.is_empty() {
        body["params"] = json!(params);
    }
    let envelope = api
        .call(
            reqwest::Method::POST,
            &rules::d1_query_path(&account.id, &args.database_id)?,
            "",
            Some(&body),
        )
        .await?;
    let max_rows = limits()?["d1_max_rows"].as_u64().unwrap_or(1000) as usize;
    let mut rows = 0usize;
    let mut truncated = false;
    let results: Vec<Value> = envelope["result"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|statement| {
            let mut values = statement["results"].as_array().cloned().unwrap_or_default();
            if rows + values.len() > max_rows {
                values.truncate(max_rows.saturating_sub(rows));
                truncated = true;
            }
            rows += values.len();
            json!({
                "success": statement["success"],
                "results": values,
                "meta": statement["meta"]
            })
        })
        .collect();
    Ok(json!({
        "status": "success",
        "output": {"database_id": args.database_id, "results": results, "row_count": rows, "truncated": truncated}
    }))
}

async fn d1_query(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    d1_run(host, args, "cf_d1_query", true).await
}

async fn d1_execute(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    d1_run(host, args, "cf_d1_execute", false).await
}

async fn queues(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: QueueListArgs = webagent_abilities::tool_arguments::read("cf_queues", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let envelope = api.get(&rules::queues_path(&account.id)?, "").await?;
    let queues: Vec<Value> = envelope["result"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|queue| {
            json!({
                "id": queue["queue_id"],
                "name": queue["queue_name"],
                "created_on": queue["created_on"],
                "producers_total_count": queue["producers_total_count"],
                "consumers_total_count": queue["consumers_total_count"]
            })
        })
        .collect();
    Ok(json!({
        "status": "success",
        "output": {"account": {"id": account.id, "name": account.name}, "queues": queues}
    }))
}

async fn queue_create(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: QueueCreateArgs = webagent_abilities::tool_arguments::read("cf_queue_create", args)?;
    if !rules::storage::valid_queue_name(args.name.trim()) {
        bail!("name must use letters, digits, \"_\" and \"-\"");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let queue = api
        .call(
            reqwest::Method::POST,
            &rules::queues_path(&account.id)?,
            "",
            Some(&json!({"queue_name": args.name.trim()})),
        )
        .await?["result"]
        .clone();
    Ok(json!({
        "status": "success",
        "output": {"queue": {"id": queue["queue_id"], "name": queue["queue_name"]}}
    }))
}

async fn queue_delete(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: QueueDeleteArgs = webagent_abilities::tool_arguments::read("cf_queue_delete", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let envelope = api.get(&rules::queues_path(&account.id)?, "").await?;
    let name = envelope["result"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|queue| queue["queue_id"].as_str() == Some(args.queue_id.as_str()))
        .and_then(|queue| queue["queue_name"].as_str())
        .ok_or_else(|| anyhow!("No queue {} in this account", args.queue_id))?;
    if args.confirm_name != name {
        bail!("confirm_name must equal the queue name ({name})");
    }
    api.call(
        reqwest::Method::DELETE,
        &rules::queue_path(&account.id, &args.queue_id)?,
        "",
        None,
    )
    .await?;
    Ok(json!({
        "status": "success",
        "output": {"deleted_queue": {"id": args.queue_id, "name": name}}
    }))
}

async fn queue_send(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: QueueSendArgs = webagent_abilities::tool_arguments::read("cf_queue_send", args)?;
    if args.body.is_empty() || args.body.len() > 100 * 1024 {
        bail!("body must be 1 to 102400 bytes");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let message = api
        .call(
            reqwest::Method::POST,
            &rules::queue_messages_path(&account.id, &args.queue_id)?,
            "",
            Some(&json!({"body": args.body, "content_type": "text"})),
        )
        .await?["result"]
        .clone();
    Ok(json!({
        "status": "success",
        "output": {"queue_id": args.queue_id, "message": message}
    }))
}

async fn r2_buckets(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: R2ListArgs = webagent_abilities::tool_arguments::read("cf_r2_buckets", args)?;
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    let envelope = api.get(&rules::r2_buckets_path(&account.id)?, "").await?;
    let buckets: Vec<Value> = envelope["result"]["buckets"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|bucket| json!({"name": bucket["name"], "created": bucket["creation_date"], "location": bucket["location"]}))
        .collect();
    Ok(json!({
        "status": "success",
        "output": {"account": {"id": account.id, "name": account.name}, "buckets": buckets}
    }))
}

async fn r2_create_bucket(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: R2CreateArgs = webagent_abilities::tool_arguments::read("cf_r2_create_bucket", args)?;
    if !rules::storage::valid_bucket(&args.name) {
        bail!("name must be 3 to 63 lowercase letters, digits and hyphens");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    api.call(
        reqwest::Method::POST,
        &rules::r2_buckets_path(&account.id)?,
        "",
        Some(&json!({"name": args.name})),
    )
    .await?;
    Ok(json!({
        "status": "success",
        "output": {"bucket": args.name}
    }))
}

async fn r2_delete_bucket(host: &dyn NativeHost, args: &Value) -> Result<Value> {
    let args: R2DeleteArgs = webagent_abilities::tool_arguments::read("cf_r2_delete_bucket", args)?;
    if !rules::storage::valid_bucket(&args.name) {
        bail!("name must be 3 to 63 lowercase letters, digits and hyphens");
    }
    if args.confirm_name != args.name {
        bail!("confirm_name must equal the bucket name");
    }
    let (_credential, api, account) =
        match pages_scope(host, args.credential.as_deref(), args.account_id.as_deref()).await? {
            Ok(scope) => scope,
            Err(reply) => return Ok(reply),
        };
    api.call(
        reqwest::Method::DELETE,
        &rules::r2_bucket_path(&account.id, &args.name)?,
        "",
        None,
    )
    .await?;
    Ok(json!({
        "status": "success",
        "output": {"deleted_bucket": args.name}
    }))
}
