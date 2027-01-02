//! Additive split of nondefault agent records from the original shared agent DB (moved below the
//! root in root split A1; the root names it `agent_storage`).
//! The default agent keeps its existing path and all legacy rows remain for rollback.
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use std::path::Path;
use webagent_access as access;

#[cfg(test)]
use webagent_access_host_storage::AccessPolicyStore;
#[cfg(test)]
use webagent_access_host_storage::AccessRepositoryStore;
#[cfg(test)]
use webagent_access_host_storage::AccountsInit;
#[cfg(test)]
use webagent_access_host_storage::CapabilityStore;
use webagent_accounts_host::AccountsStore;
use webagent_storage_host::{agent_short_names, agent_start, agent_stop};
use webagent_store_host::store::StoreExt;
use webagent_store_host::Store;

pub mod look;
pub mod start;

const MARKER: &str = "storage:agent_split_v1";

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct AgentRow {
    id: String,
    name: String,
    description: String,
    provider: String,
    model: String,
    status: String,
    metadata: Vec<u8>,
    revision: i64,
    created_at: i64,
    updated_at: i64,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct ConnectionRow {
    id: String,
    agent_id: String,
    connection_type: String,
    section: String,
    enabled: i64,
    config: Vec<u8>,
    revision: i64,
    created_at: i64,
    updated_at: i64,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct PromptRow {
    id: String,
    agent_id: String,
    slot_name: String,
    order_index: i64,
    lock: i64,
    merge_mode: String,
    content: Vec<u8>,
    revision: i64,
    updated_at: i64,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct DocRow {
    key: String,
    value: Vec<u8>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct Snapshot {
    agent: AgentRow,
    connections: Vec<ConnectionRow>,
    prompts: Vec<PromptRow>,
    docs: Vec<DocRow>,
}

pub use webagent_storage_host::agent_plane::open_agent_pool;

async fn snapshot(connection: &mut sqlx::SqliteConnection, id: &str) -> Result<Option<Snapshot>> {
    let row = sqlx::query("SELECT id,name,description,provider,model,status,metadata,revision,created_at,updated_at FROM agents WHERE id=?")
        .bind(id).fetch_optional(&mut *connection).await?;
    let Some(row) = row else { return Ok(None) };
    let agent = AgentRow {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        description: row.try_get("description")?,
        provider: row.try_get("provider")?,
        model: row.try_get("model")?,
        status: row.try_get("status")?,
        metadata: row.try_get("metadata")?,
        revision: row.try_get("revision")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    };
    let connections=sqlx::query("SELECT id,agent_id,connection_type,section,enabled,config,revision,created_at,updated_at FROM agent_connections WHERE agent_id=? ORDER BY id")
        .bind(id).fetch_all(&mut *connection).await?.into_iter().map(|row| Ok(ConnectionRow {
            id:row.try_get("id")?,agent_id:row.try_get("agent_id")?,connection_type:row.try_get("connection_type")?,
            section:row.try_get("section")?,enabled:row.try_get("enabled")?,config:row.try_get("config")?,
            revision:row.try_get("revision")?,created_at:row.try_get("created_at")?,updated_at:row.try_get("updated_at")?
        })).collect::<Result<Vec<_>>>()?;
    let prompts=sqlx::query("SELECT id,agent_id,slot_name,order_index,lock,merge_mode,content,revision,updated_at FROM agent_prompts WHERE agent_id=? ORDER BY id")
        .bind(id).fetch_all(&mut *connection).await?.into_iter().map(|row| Ok(PromptRow {
            id:row.try_get("id")?,agent_id:row.try_get("agent_id")?,slot_name:row.try_get("slot_name")?,
            order_index:row.try_get("order_index")?,lock:row.try_get("lock")?,merge_mode:row.try_get("merge_mode")?,
            content:row.try_get("content")?,revision:row.try_get("revision")?,updated_at:row.try_get("updated_at")?
        })).collect::<Result<Vec<_>>>()?;
    let prefix = format!("agent:{id}:");
    let root_key = format!("agent:{id}");
    let ability_key = format!("agent_abilities:{id}");
    let docs = sqlx::query(
        "SELECT key,value FROM docs WHERE substr(key,1,?)=? OR key=? OR key=? ORDER BY key",
    )
    .bind(prefix.len() as i64)
    .bind(prefix)
    .bind(root_key)
    .bind(ability_key)
    .fetch_all(&mut *connection)
    .await?
    .into_iter()
    .map(|row| {
        Ok(DocRow {
            key: row.try_get("key")?,
            value: row.try_get("value")?,
        })
    })
    .collect::<Result<Vec<_>>>()?;
    Ok(Some(Snapshot {
        agent,
        connections,
        prompts,
        docs,
    }))
}

async fn copy_snapshot(pool: &SqlitePool, source: &Snapshot) -> Result<()> {
    let mut tx = pool.begin().await?;
    let a = &source.agent;
    sqlx::query("INSERT OR IGNORE INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at,avatar_color) VALUES(?,?,?,?,?,?,?,?,?,?,?)")
        .bind(&a.id).bind(&a.name).bind(&a.description).bind(&a.provider).bind(&a.model)
        .bind(&a.status).bind(&a.metadata).bind(a.revision).bind(a.created_at).bind(a.updated_at)
        .bind(webagent_agents::avatar::color_for(&a.id))
        .execute(&mut *tx).await?;
    for c in &source.connections {
        sqlx::query("INSERT OR IGNORE INTO agent_connections(id,agent_id,connection_type,section,enabled,config,revision,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?)")
            .bind(&c.id).bind(&c.agent_id).bind(&c.connection_type).bind(&c.section)
            .bind(c.enabled).bind(&c.config).bind(c.revision).bind(c.created_at).bind(c.updated_at)
            .execute(&mut *tx).await?;
    }
    for p in &source.prompts {
        sqlx::query("INSERT OR IGNORE INTO agent_prompts(id,agent_id,slot_name,order_index,lock,merge_mode,content,revision,updated_at) VALUES(?,?,?,?,?,?,?,?,?)")
            .bind(&p.id).bind(&p.agent_id).bind(&p.slot_name).bind(p.order_index).bind(p.lock)
            .bind(&p.merge_mode).bind(&p.content).bind(p.revision).bind(p.updated_at)
            .execute(&mut *tx).await?;
    }
    for d in &source.docs {
        sqlx::query("INSERT OR IGNORE INTO docs(key,value) VALUES(?,?)")
            .bind(&d.key)
            .bind(&d.value)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    let destination = snapshot(&mut *pool.acquire().await?, &a.id)
        .await?
        .ok_or_else(|| anyhow!("Agent copy missing after commit"))?;
    if destination != *source {
        bail!("Agent destination conflicts with source");
    }
    let other: Option<String> = sqlx::query_scalar("SELECT id FROM agents WHERE id<>? LIMIT 1")
        .bind(&a.id)
        .fetch_optional(pool)
        .await?;
    if other.is_some() {
        bail!("Agent destination contains another agent");
    }
    let keys = sqlx::query("SELECT key FROM docs ORDER BY key")
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|row| row.get::<String, _>("key"))
        .collect::<Vec<_>>();
    let expected = source
        .docs
        .iter()
        .map(|doc| doc.key.clone())
        .collect::<Vec<_>>();
    if keys != expected {
        bail!("Agent destination contains unexpected documents");
    }
    Ok(())
}

/// Keep the name in the open database of `id` as its last known one, shown while it is stopped.
async fn keep_name(store: &Store, pool: &SqlitePool, id: &str) -> Result<()> {
    let name: String = sqlx::query_scalar("SELECT name FROM agents WHERE id=?")
        .bind(id)
        .fetch_one(pool)
        .await?;
    agent_start::remember_name(&store.app_pool, id, &name).await
}

/// Says which agent stopped the start: the ID only, never a name or content.
fn refused(id: &str) -> String {
    format!("The start check refused agent {id}")
}

async fn validate_destination(
    store: &Store,
    pool: &SqlitePool,
    id: &str,
    owner: &str,
) -> Result<()> {
    // One state of the database: a row another process adds between two of these reads would
    // look like a foreign one.
    let mut tx = pool.begin().await?;
    let value = snapshot(&mut tx, id)
        .await?
        .ok_or_else(|| anyhow!("Migrated agent database is missing its agent"))?;
    let metadata: Value = store.unseal(&value.agent.metadata)?;
    if metadata["owner_id"].as_str() != Some(owner) {
        bail!("Agent owner conflicts with directory");
    }
    if value.agent.revision < 0
        || !metadata.is_object()
        || value
            .connections
            .iter()
            .any(|row| row.agent_id != id || row.revision < 1)
        || value
            .prompts
            .iter()
            .any(|row| row.agent_id != id || row.revision < 1)
    {
        bail!("Invalid agent record");
    }
    for row in &value.connections {
        store.unseal(&row.config)?;
    }
    for row in &value.prompts {
        store.unseal(&row.content)?;
    }
    let prefix = format!("agent:{id}:");
    let root_key = format!("agent:{id}");
    let ability_key = format!("agent_abilities:{id}");
    for row in &value.docs {
        if !row.key.starts_with(&prefix) && row.key != root_key && row.key != ability_key {
            bail!("Foreign agent document");
        }
        store.unseal(&row.value)?;
    }
    // The first deployed ability policy slice wrote encrypted audit receipts
    // without an agent namespace. Preserve them without accepting foreign docs.
    let legacy_audits=sqlx::query("SELECT key,value FROM docs WHERE key LIKE 'capability_audit:%' OR key LIKE 'ability_policy_audit:%' OR key LIKE 'ability_visibility_audit:%'")
        .fetch_all(&mut *tx).await?;
    for row in &legacy_audits {
        let key: String = row.try_get("key")?;
        let (kind, suffix) = key
            .split_once(':')
            .ok_or_else(|| anyhow!("Invalid agent audit key"))?;
        if !matches!(
            kind,
            "capability_audit" | "ability_policy_audit" | "ability_visibility_audit"
        ) || suffix.is_empty()
            || !suffix.bytes().all(|b| b.is_ascii_digit())
        {
            bail!("Invalid agent audit key");
        }
        let revision: u64 = suffix.parse()?;
        let receipt = store.unseal(&row.try_get::<Vec<u8>, _>("value")?)?;
        if revision == 0
            || receipt["revision"].as_u64() != Some(revision)
            || receipt["agent_id"].as_str() != Some(id)
            || !receipt["actor_id"].as_str().is_some_and(access::valid_id)
            || (kind == "capability_audit"
                && !receipt["level_id"].as_str().is_some_and(access::valid_id))
        {
            bail!("Foreign or invalid agent audit receipt");
        }
    }
    // Notes owns these exact encrypted records outside the agent: namespace: the owner's under
    // the bare key, and each other person's under `<key>:user:<id>` (store-host main_notes.rs).
    let notes=sqlx::query("SELECT key,value FROM docs WHERE key IN ('main_chat','main_chat_pending','main_notes_emitted') OR key GLOB 'main_chat:user:*' OR key GLOB 'main_chat_pending:user:*' OR key GLOB 'main_notes_emitted:user:*'")
        .fetch_all(&mut *tx).await?;
    for row in &notes {
        let key: String = row.try_get("key")?;
        let Some(base) = notes_key_base(&key) else {
            bail!("Foreign or invalid agent Notes record");
        };
        let value = store.unseal(&row.try_get::<Vec<u8>, _>("value")?)?;
        let valid = match base {
            "main_notes_emitted" => value.as_u64().is_some(),
            "main_chat" => value.is_object() && value["agent_id"].as_str() == Some(id),
            "main_chat_pending" => {
                value.is_object() && value["state"]["agent_id"].as_str() == Some(id)
            }
            _ => false,
        };
        if !valid {
            bail!("Foreign or invalid agent Notes record");
        }
    }
    let agent_count: i64 = sqlx::query_scalar("SELECT count(*) FROM agents")
        .fetch_one(&mut *tx)
        .await?;
    let conn_count: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_connections")
        .fetch_one(&mut *tx)
        .await?;
    let prompt_count: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_prompts")
        .fetch_one(&mut *tx)
        .await?;
    let doc_count: i64 = sqlx::query_scalar("SELECT count(*) FROM docs")
        .fetch_one(&mut *tx)
        .await?;
    if agent_count != 1
        || conn_count != value.connections.len() as i64
        || prompt_count != value.prompts.len() as i64
        || doc_count != (value.docs.len() + legacy_audits.len() + notes.len()) as i64
    {
        bail!("Agent database contains foreign rows");
    }
    tx.commit().await?;
    Ok(())
}

/// The Notes record kind of `key`: one of the three bare keys, or one of them followed by
/// `:user:<id>` with a valid user id. None for anything else.
fn notes_key_base(key: &str) -> Option<&'static str> {
    ["main_chat", "main_chat_pending", "main_notes_emitted"]
        .into_iter()
        .find(|base| {
            key == *base
                || key
                    .strip_prefix(base)
                    .and_then(|rest| rest.strip_prefix(":user:"))
                    .is_some_and(access::valid_id)
        })
}

#[cfg(test)]
mod notes_key_tests {
    use super::notes_key_base;

    #[test]
    /// The owner's bare keys and another person's `:user:<id>` keys are Notes records; any
    /// other key, or a bad user id, is not.
    fn notes_keys_of_other_users_are_accepted() {
        assert_eq!(notes_key_base("main_chat"), Some("main_chat"));
        assert_eq!(notes_key_base("main_chat:user:alice"), Some("main_chat"));
        assert_eq!(
            notes_key_base("main_chat_pending:user:bob"),
            Some("main_chat_pending")
        );
        assert_eq!(
            notes_key_base("main_notes_emitted:user:carol"),
            Some("main_notes_emitted")
        );
        for foreign in [
            "main_chat:other",
            "main_chat:user:",
            "main_chat:user:a b",
            "main_chat:user:../x",
            "main_chatx",
            "secret",
        ] {
            assert_eq!(notes_key_base(foreign), None, "{foreign}");
        }
    }
}

/// The agents the app makes itself: never registered, removed or deleted through the agent routes.
fn built_in(id: &str) -> bool {
    webagent_agents::built_in::is(id)
}

/// File in an agent's folder that says its deletion has begun.
const DELETING: &str = ".deleting";

/// Record durably that the deletion of agent `id` has begun.
pub fn mark_deletion(root: &Path, id: &str) -> Result<()> {
    if built_in(id) || !access::valid_agent_id(id) {
        bail!("Invalid agent identity");
    }
    std::fs::File::create(root.join("agent_data").join(id).join(DELETING))?.sync_all()?;
    Ok(())
}
/// Whether [`mark_deletion`] was recorded for agent `id`.
pub fn deletion_marked(root: &Path, id: &str) -> bool {
    access::valid_agent_id(id) && root.join("agent_data").join(id).join(DELETING).is_file()
}
/// Remove an agent's folder, its mark last, so a cut-off removal is finished at a later start.
fn remove_marked_folder(folder: &Path) -> std::io::Result<()> {
    let entries = match std::fs::read_dir(folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_name() == DELETING {
            continue;
        }
        if entry.file_type()?.is_dir() {
            std::fs::remove_dir_all(entry.path())?;
        } else {
            std::fs::remove_file(entry.path())?;
        }
    }
    std::fs::remove_dir_all(folder)
}

/// Remove the folders of agents whose deletion was cut off after their registration went:
/// marked and no longer registered. Any other folder is left alone.
async fn finish_agent_deletions(app_pool: &SqlitePool, root: &Path) -> Result<()> {
    let Ok(entries) = std::fs::read_dir(root.join("agent_data")) else {
        return Ok(());
    };
    for folder in entries.flatten().map(|entry| entry.path()) {
        let Some(id) = folder.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if built_in(id) || !access::valid_agent_id(id) || !folder.join(DELETING).is_file() {
            continue;
        }
        let registered: Option<String> =
            sqlx::query_scalar("SELECT id FROM agent_directory WHERE id=?")
                .bind(id)
                .fetch_optional(app_pool)
                .await?;
        if registered.is_none() {
            // Best effort: a failure leaves the folder for the next start.
            let _ = remove_marked_folder(&folder);
        }
    }
    Ok(())
}

/// What [`AgentStorageStoreExt::recheck_stopped_agent`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recheck {
    /// The agent is not stopped (any more).
    Open,
    /// Still stopped, and why: never content of its database.
    Refused(String),
}

/// The full check of a stopped agent, on a view only the check holds.
/// Returns the accounts whose memberships it removed.
async fn check_stopped(store: &Store, view: &Store, id: &str, owner: &str) -> Result<Vec<String>> {
    let pool = &view.agent_pool;
    // Before and after the work the agent missed while it was stopped.
    validate_destination(view, pool, id, owner).await?;
    view.import_agent_memberships().await?;
    view.migrate_mode_names().await?;
    let removed = agent_stop::members_to_remove(&store.app_pool, id).await?;
    for user in &removed {
        view.access_repository()
            .remove_agent_membership(user, id)
            .await?;
    }
    validate_destination(view, pool, id, owner).await?;
    Ok(removed)
}

/// Why a check refused, in words that can be shown: this file's own refusals as they are, and
/// a fixed text for errors of the database, the disk or the records' decoding.
fn refusal(error: &anyhow::Error) -> String {
    let foreign = error.chain().any(|cause| {
        cause.is::<sqlx::Error>() || cause.is::<std::io::Error>() || cause.is::<serde_json::Error>()
    });
    if foreign {
        "The agent's database is missing or cannot be read".to_owned()
    } else {
        error.root_cause().to_string()
    }
}

/// One check at a time in this process: a second one waits and then finds the agent open.
static CHECKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Store methods of this file as a root-local extension trait (root split S1): the root's
/// `Store` can become a plain alias of the storage handle once no inherent impl remains.
#[allow(async_fn_in_trait)]
pub trait AgentStorageStoreExt {
    async fn migrate_agent_storage(&self, root: &Path) -> Result<()>;
    /// Run the full safety check on a stopped agent and let it return only when it passes.
    /// The one way a stop mark is removed; the caller must already have checked that an
    /// administrator asks.
    async fn recheck_stopped_agent(&self, id: &str) -> Result<Recheck>;
    async fn register_agent(&self, id: &str, owner: &str) -> Result<()>;
    /// Create the built-in Designer agent when it is absent; never changes one that exists.
    async fn ensure_designer_agent(&self) -> Result<()>;
    /// Make a build agent (`webagent_agents::build_agents`) when it is absent; one that is there stays as it is.
    async fn ensure_build_agent(
        &self,
        agent: &webagent_agents::build_agents::BuildAgent,
    ) -> Result<()>;
    async fn unregister_agent(&self, id: &str) -> Result<()>;
    /// Remove the files of an agent [`Self::unregister_agent`] took out of the directory.
    async fn remove_agent_files(&self, id: &str) -> Result<()>;
}
impl AgentStorageStoreExt for Store {
    async fn recheck_stopped_agent(&self, id: &str) -> Result<Recheck> {
        let _one = CHECKING.lock().await;
        let Some(stop) = self.agent_stop(id).await? else {
            return Ok(Recheck::Open);
        };
        let owner: String = sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
            .bind(id)
            .fetch_optional(&self.app_pool)
            .await?
            .ok_or_else(|| anyhow!("Agent not found"))?;
        let view = match self.stopped_agent_for_check(id).await {
            Ok(view) => Store(view),
            Err(error) => return Ok(Recheck::Refused(refusal(&error))),
        };
        let checked = async {
            let removed = check_stopped(self, &view, id, &owner).await?;
            // It may have been replaced by a copy with another name.
            keep_name(self, &view.agent_pool, id).await?;
            Ok::<_, anyhow::Error>(removed)
        }
        .await;
        view.agent_pool.close().await;
        let removed = match checked {
            Ok(removed) => removed,
            Err(error) => return Ok(Recheck::Refused(refusal(&error))),
        };
        if agent_stop::clear_after_check(&self.app_pool, &self.root, &stop, &removed).await? {
            Ok(Recheck::Open)
        } else {
            Ok(Recheck::Refused(
                "Stopped again during the check".to_owned(),
            ))
        }
    }

    async fn migrate_agent_storage(&self, root: &Path) -> Result<()> {
        finish_agent_deletions(&self.app_pool, root).await?;
        self.ensure_default_agent_directory().await?;
        let rows = sqlx::query("SELECT id FROM agents WHERE id<>'shared_default' ORDER BY id")
            .fetch_all(&self.agent_pool)
            .await?;
        let mut sources = Vec::new();
        for row in rows {
            let id: String = row.get("id");
            if !access::valid_agent_id(&id) {
                bail!("Invalid legacy agent identity");
            }
            sources.push(
                snapshot(&mut *self.agent_pool.acquire().await?, &id)
                    .await
                    .and_then(|found| found.ok_or_else(|| anyhow!("Legacy agent disappeared")))
                    .with_context(|| refused(&id))?,
            );
        }
        let digest = hex::encode(Sha256::digest(serde_json::to_vec(&sources)?));
        let marker = self.get(MARKER).await?;
        if let Some(marker) = &marker {
            if marker["version"] != 1 || marker["source_sha256"].as_str() != Some(digest.as_str()) {
                bail!("Agent migration marker or legacy source changed");
            }
            // The old rows stay as rollback material, also those of agents deleted since. Only a
            // recorded deletion counts: an agent missing for another reason still stops the start.
            let deleted: Vec<String> = sqlx::query_scalar(
                "SELECT agent_id FROM agent_deletions
                 WHERE agent_id NOT IN (SELECT id FROM agent_directory)",
            )
            .fetch_all(&self.app_pool)
            .await?;
            sources.retain(|source| !deleted.contains(&source.agent.id));
        }
        for source in &sources {
            let id = &source.agent.id;
            // A restart neither checks nor clears a stopped agent.
            if marker.is_some()
                && self
                    .agent_stop(id)
                    .await
                    .with_context(|| refused(id))?
                    .is_some()
            {
                continue;
            }
            async {
                let metadata: Value = self.unseal(&source.agent.metadata)?;
                let owner = metadata["owner_id"]
                    .as_str()
                    .ok_or_else(|| anyhow!("Legacy agent owner is missing"))?;
                if !access::valid_id(owner) {
                    bail!("Invalid legacy agent owner");
                }
                let pool = open_agent_pool(root, id).await?;
                let result = async {
                    if marker.is_none() {
                        copy_snapshot(&pool, source).await?;
                    }
                    if marker.is_some() {
                        let scoped = self.for_agent(id).await?;
                        validate_destination(&scoped, &pool, id, owner).await
                    } else {
                        validate_destination(self, &pool, id, owner).await
                    }
                }
                .await;
                pool.close().await;
                result?;
                let existing: Option<String> =
                    sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
                        .bind(id)
                        .fetch_optional(&self.app_pool)
                        .await?;
                if existing.as_deref().is_some_and(|current| current != owner) {
                    bail!("Agent directory conflicts with legacy owner");
                }
                sqlx::query("INSERT OR IGNORE INTO agent_directory(id,owner_id) VALUES(?,?)")
                    .bind(id)
                    .bind(owner)
                    .execute(&self.app_pool)
                    .await?;
                Ok::<(), anyhow::Error>(())
            }
            .await
            .with_context(|| refused(id))?;
        }
        let index_rows = sqlx::query("SELECT id FROM agent_directory ORDER BY id")
            .fetch_all(&self.app_pool)
            .await?;
        let expected = std::iter::once("shared_default".to_owned())
            .chain(sources.iter().map(|s| s.agent.id.clone()))
            .collect::<std::collections::BTreeSet<_>>();
        let actual = index_rows
            .into_iter()
            .map(|row| row.get::<String, _>("id"))
            .collect::<std::collections::BTreeSet<_>>();
        // New agents exist only in their own DB after migration and are not in
        // the legacy source. Their directory entries must remain intact.
        if !expected.is_subset(&actual) {
            bail!("Agent directory is incomplete");
        }
        for id in actual {
            if id == "shared_default" {
                // The search for an agent by name needs it. The next start writes a name that
                // could not be kept.
                let _ = keep_name(self, &self.agent_pool, &id).await;
                continue;
            }
            if self
                .agent_stop(&id)
                .await
                .with_context(|| refused(&id))?
                .is_some()
            {
                continue;
            }
            let owner: String =
                sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
                    .bind(&id)
                    .fetch_one(&self.app_pool)
                    .await
                    .with_context(|| refused(&id))?;
            let pool = open_agent_pool(root, &id)
                .await
                .with_context(|| refused(&id))?;
            let scoped = self.for_agent(&id).await.with_context(|| refused(&id))?;
            let result = async {
                validate_destination(&scoped, &pool, &id, &owner).await?;
                keep_name(self, &pool, &id).await
            }
            .await;
            pool.close().await;
            result.with_context(|| refused(&id))?;
        }
        if marker.is_none() {
            self.put(MARKER, &json!({"version":1,"source_sha256":digest}))
                .await?;
        }
        Ok(())
    }

    async fn ensure_designer_agent(&self) -> Result<()> {
        use webagent_agents::designer::{setup, AGENT, NAME};
        let about = "The Chat designer's helper: proposes look changes only.";
        ensure_built_in(self, AGENT, NAME, about, setup).await
    }

    async fn ensure_build_agent(
        &self,
        agent: &webagent_agents::build_agents::BuildAgent,
    ) -> Result<()> {
        let name = webagent_agents::built_in::fixed_name(agent.id)
            .ok_or_else(|| anyhow!("Not a build agent"))?;
        ensure_built_in(self, agent.id, name, agent.description, agent.setup).await?;
        keep_build_abilities_off(self, agent.id).await
    }

    async fn register_agent(&self, id: &str, owner: &str) -> Result<()> {
        if built_in(id) || !access::valid_agent_id(id) || !access::valid_id(owner) {
            bail!("Invalid agent registration");
        }
        register_checked_impl(self, id, owner).await
    }
    /// Drop the registration first so no late caller reopens and recreates the files.
    async fn unregister_agent(&self, id: &str) -> Result<()> {
        if built_in(id) || !access::valid_agent_id(id) {
            bail!("Invalid agent identity");
        }
        let mut tx = self.app_pool.begin().await?;
        let removed = sqlx::query("DELETE FROM agent_directory WHERE id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        // An agent whose row was lost before is not recorded as deleted.
        if removed == 1 {
            sqlx::query("INSERT OR IGNORE INTO agent_deletions(agent_id) VALUES(?)")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        // A stopped agent is kept for repair. Setting a mark writes first as well, so none can
        // appear between this look and the commit.
        let marked: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM agent_stops WHERE agent_id=?)")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        if marked || agent_stop::closed(&self.root, id) {
            return Err(agent_stop::Stopped.into());
        }
        sqlx::query("DELETE FROM agent_memberships WHERE agent_id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
    async fn remove_agent_files(&self, id: &str) -> Result<()> {
        if built_in(id) || !access::valid_agent_id(id) {
            bail!("Invalid agent identity");
        }
        if agent_stop::closed(&self.root, id) {
            return Err(agent_stop::Stopped.into());
        }
        let pool = self.agent_states.write().await.remove(id);
        if let Some(pool) = pool {
            // A handle still in use elsewhere must not stall the deletion; an open file
            // outlives its removed name.
            let _ = tokio::time::timeout(std::time::Duration::from_secs(5), pool.close()).await;
        }
        self.agent_keys
            .write()
            .map_err(|_| anyhow!("Agent key registry unavailable"))?
            .remove(id);
        Ok(remove_marked_folder(
            &self.root.join("agent_data").join(id),
        )?)
    }
}

/// Make the built-in agent `id` with `setup` when it is absent, owned by the platform owner (whoever
/// owns the default agent). One that is there keeps everything it has.
async fn ensure_built_in(
    store: &Store,
    id: &str,
    name: &str,
    description: &str,
    setup: fn(&str) -> Value,
) -> Result<()> {
    let present: Option<String> = sqlx::query_scalar("SELECT id FROM agent_directory WHERE id=?")
        .bind(id)
        .fetch_optional(&store.app_pool)
        .await?;
    let owner: String =
        sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id='shared_default'")
            .fetch_one(&store.app_pool)
            .await?;
    if present.is_some() {
        return owner_membership(store, id, &owner).await;
    }
    // The row and its whole setup are one insert; one that is there already (an earlier start
    // stopped before registering it, or another process won) is kept as it is.
    let pool = open_agent_pool(&store.root, id).await?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs() as i64;
    let inserted = sqlx::query("INSERT OR IGNORE INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at,avatar_color) VALUES(?,?,?,'openai_subscription','','active',?,1,?,?,?)")
        .bind(id)
        .bind(name)
        .bind(description)
        .bind(store.seal(&setup(&owner))?)
        .bind(now)
        .bind(now)
        .bind(webagent_agents::avatar::color_for(id))
        .execute(&pool)
        .await;
    pool.close().await;
    inserted?;
    register_checked_impl(store, id, &owner).await?;
    owner_membership(store, id, &owner).await
}

/// A build agent made before a manifest default (`default_policy`) loaded one of its switched-off
/// abilities would take that default on a level with no saved choice. Save `off` there for each
/// such ability; a choice already saved, also one an administrator made, is left as it is.
async fn keep_build_abilities_off(store: &Store, id: &str) -> Result<()> {
    use webagent_access::capabilities::Exposure;
    use webagent_access_host_storage::CapabilityStore as _;
    let off = webagent_agents::build_agents::abilities_off(id);
    let levels = store.capability_levels(id).await?;
    for level_id in levels.order.clone() {
        let levels = store.capability_levels(id).await?;
        let Some(mut level) = levels.levels.get(&level_id).cloned() else {
            continue;
        };
        let mut changed = false;
        for ability in &off {
            if !level.ability_exposure.contains_key(ability) {
                level
                    .ability_exposure
                    .insert(ability.clone(), Exposure::Off);
                changed = true;
            }
        }
        if changed {
            store
                .save_capability_level(id, level, levels.revision)
                .await?;
        }
    }
    Ok(())
}

/// A built-in agent's owner membership, made when missing (an earlier start may have stopped
/// before it). Another process that made it first is success, not a failure.
async fn owner_membership(store: &Store, agent: &str, owner: &str) -> Result<()> {
    use webagent_access_host_storage::AccessRepositoryStore as _;
    if store.agent_membership(owner, agent).await?.is_some() {
        return Ok(());
    }
    match store
        .set_agent_membership(owner, agent, access::Relationship::Owner, 0)
        .await
    {
        Ok(_) => Ok(()),
        Err(_) if store.agent_membership(owner, agent).await?.is_some() => Ok(()),
        Err(error) => Err(error),
    }
}

/// Register `id` for `owner` after checking its files; the checks of [`register_agent`] without the
/// built-in refusal, so the app can register its own agents.
async fn register_checked_impl(store: &Store, id: &str, owner: &str) -> Result<()> {
    let pool = open_agent_pool(&store.root, id).await?;
    let registered: Option<String> =
        sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
            .bind(id)
            .fetch_optional(&store.app_pool)
            .await?;
    if registered.as_deref().is_some_and(|value| value != owner) {
        bail!("Agent owner conflict");
    }
    let scoped = if registered.is_some() {
        Some(store.for_agent(id).await?)
    } else {
        None
    };
    let verified = async {
        validate_destination(scoped.as_ref().unwrap_or(store), &pool, id, owner).await?;
        let name = sqlx::query_scalar("SELECT name FROM agents WHERE id=?");
        Ok::<String, anyhow::Error>(name.bind(id).fetch_one(&pool).await?)
    }
    .await;
    pool.close().await;
    let name = verified?;
    // Only the app's own accounts own agents.
    if !store.accounts_repository().account_exists(owner).await? {
        bail!("Agent owner account not found");
    }
    let existing: Option<String> =
        sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
            .bind(id)
            .fetch_optional(&store.app_pool)
            .await?;
    if existing.as_deref().is_some_and(|current| current != owner) {
        bail!("Agent owner conflict");
    }
    sqlx::query("INSERT OR IGNORE INTO agent_directory(id,owner_id) VALUES(?,?)")
        .bind(id)
        .bind(owner)
        .execute(&store.app_pool)
        .await?;
    // The agent is registered; the next start writes a name that could not be kept.
    let _ = agent_start::remember_name(&store.app_pool, id, &name).await;
    // Without one now, it gets its short name when somebody first asks for it.
    let _ = agent_short_names::ensure(&store.app_pool, id, &name).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use webagent_store_host::session::MainNotesStoreExt;
    /// #599: a deletion cut off after the registration went is finished at the next start; a
    /// registered agent with a mark and an unmarked folder stay.
    #[tokio::test]
    async fn a_start_finishes_a_cut_off_agent_deletion() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let folder = |id: &str| dir.path().join("agent_data").join(id);
        for id in ["agent_cut", "agent_kept", "agent_unmarked"] {
            std::fs::create_dir_all(folder(id)).unwrap();
        }
        for id in ["agent_cut", "agent_kept"] {
            std::fs::write(folder(id).join(DELETING), b"").unwrap();
        }
        sqlx::query("INSERT INTO agent_directory(id,owner_id) VALUES('agent_kept','admin')")
            .execute(&store.app_pool)
            .await
            .unwrap();
        finish_agent_deletions(&store.app_pool, dir.path())
            .await
            .unwrap();
        assert!(!folder("agent_cut").exists());
        assert!(folder("agent_kept").exists());
        assert!(folder("agent_unmarked").exists());
    }
    /// #599: a connection of the agent still in use does not stall its deletion.
    #[tokio::test]
    async fn removing_files_does_not_wait_for_a_connection_in_use() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let pool = open_agent_pool(dir.path(), "agent_busy").await.unwrap();
        let _busy = pool.acquire().await.unwrap();
        store
            .agent_states
            .write()
            .await
            .insert("agent_busy".into(), pool.clone());
        tokio::time::timeout(
            std::time::Duration::from_secs(20),
            store.remove_agent_files("agent_busy"),
        )
        .await
        .expect("the deletion ends")
        .unwrap();
        assert!(!dir.path().join("agent_data/agent_busy").exists());
    }
    #[tokio::test]
    async fn split_preserves_source_and_reopens_with_matching_records() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let metadata = store
            .seal(&json!({"owner_id":"admin","ability_revision":0}))
            .unwrap();
        sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES('agent_1','Second','','openai_subscription','gpt-6-luna','active',?,1,1,1)")
            .bind(metadata).execute(&store.agent_pool).await.unwrap();
        let source = snapshot(&mut *store.agent_pool.acquire().await.unwrap(), "agent_1")
            .await
            .unwrap()
            .unwrap();
        store.migrate_agent_storage(dir.path()).await.unwrap();
        let destination = open_agent_pool(dir.path(), "agent_1").await.unwrap();
        let migrated = snapshot(&mut *destination.acquire().await.unwrap(), "agent_1")
            .await
            .unwrap()
            .unwrap();
        let color: String =
            sqlx::query_scalar("SELECT avatar_color FROM agents WHERE id='agent_1'")
                .fetch_one(&destination)
                .await
                .unwrap();
        assert!(
            color.starts_with('#') && color.len() == 7,
            "migrated agent keeps a stored avatar colour"
        );
        let scoped = store.for_agent("agent_1").await.unwrap();
        assert_eq!(
            scoped.unseal_agent(&migrated.agent.metadata).unwrap(),
            store.unseal(&source.agent.metadata).unwrap()
        );
        assert_eq!(migrated.agent.model, source.agent.model);
        assert_eq!(migrated.agent.revision, source.agent.revision);
        assert_eq!(migrated.connections, source.connections);
        assert_eq!(migrated.prompts, source.prompts);
        assert_eq!(
            snapshot(&mut *store.agent_pool.acquire().await.unwrap(), "agent_1")
                .await
                .unwrap()
                .unwrap(),
            source
        );
        sqlx::query("UPDATE agents SET model='gpt-6-sol',revision=revision+1 WHERE id='agent_1'")
            .execute(&destination)
            .await
            .unwrap();
        destination.close().await;
        store.migrate_agent_storage(dir.path()).await.unwrap();
        assert!(
            snapshot(&mut *store.agent_pool.acquire().await.unwrap(), "agent_1")
                .await
                .unwrap()
                .is_some()
        );
    }
    #[tokio::test]
    async fn agent_views_isolate_config_and_preserve_legacy_source() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        store
            .create_admin_account("root", "fixture-hash", "generation")
            .await
            .unwrap();
        let metadata = store
            .seal(&json!({"owner_id":"admin","ability_revision":0}))
            .unwrap();
        sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES('agent_4','Fourth','','openai_subscription','model-old','active',?,1,1,1)")
            .bind(metadata).execute(&store.agent_pool).await.unwrap();
        store.migrate_agent_storage(dir.path()).await.unwrap();
        let agent = store.for_agent("agent_4").await.unwrap();
        assert_eq!(agent.current_agent_id(), "agent_4");
        assert_eq!(agent.agent_model().await.unwrap()["model"], "model-old");
        assert!(store.agent_abilities_for("agent_4").await.is_err());
        agent
            .save_agent_model(&json!({"provider":"openai_subscription",
            "model":"model-new"}))
            .await
            .unwrap();
        assert_eq!(agent.agent_model().await.unwrap()["model"], "model-new");
        assert_ne!(store.agent_model().await.unwrap()["model"], "model-new");
        let source = snapshot(&mut *store.agent_pool.acquire().await.unwrap(), "agent_4")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(source.agent.model, "model-old");
        store.migrate_agent_storage(dir.path()).await.unwrap();
    }
    #[tokio::test]
    async fn audit_receipts_reopen_and_foreign_receipts_remain_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        store
            .create_admin_account("admin", "fixture-hash", "generation")
            .await
            .unwrap();
        let metadata = store
            .seal(&json!({"owner_id":"admin","ability_revision":0}))
            .unwrap();
        sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES('audit_agent','Audit','','openai_subscription','fixture','active',?,1,1,1)")
            .bind(metadata).execute(&store.agent_pool).await.unwrap();
        store.migrate_agent_storage(dir.path()).await.unwrap();
        let agent = store.for_agent("audit_agent").await.unwrap();
        let levels = store.capability_levels("audit_agent").await.unwrap();
        store
            .save_capability_level("audit_agent", levels.levels["member"].clone(), 0)
            .await
            .unwrap();
        let revision: i64 =
            sqlx::query_scalar("SELECT revision FROM agents WHERE id='audit_agent'")
                .fetch_one(&agent.agent_pool)
                .await
                .unwrap();
        store
            .set_agent_permissions("audit_agent", revision as u64, json!({}), json!({}))
            .await
            .unwrap();
        let mut visibility = agent.agent_abilities().await.unwrap();
        visibility["revision"] = json!(1);
        agent.save_agent_abilities(&visibility, 0).await.unwrap();
        // Compatibility preserves already-deployed unnamespaced encrypted receipts.
        for key in [
            "capability_audit:97",
            "ability_policy_audit:97",
            "ability_visibility_audit:97",
        ] {
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                .bind(key).bind(store.seal(&json!({"agent_id":"audit_agent","actor_id":"admin","level_id":"member","revision":97})).unwrap())
                .execute(&agent.agent_pool).await.unwrap();
        }
        store.migrate_agent_storage(dir.path()).await.unwrap();
        let reopened = Store::open(dir.path()).await.unwrap();
        reopened.migrate_agent_storage(dir.path()).await.unwrap();
        for (key, receipt) in [
            (
                "capability_audit:98",
                json!({"agent_id":"other_agent","actor_id":"admin","level_id":"member","revision":98}),
            ),
            (
                "ability_policy_audit:0",
                json!({"agent_id":"audit_agent","actor_id":"admin","revision":0}),
            ),
            (
                "ability_visibility_audit:98",
                json!({"agent_id":"audit_agent","actor_id":"admin","revision":99}),
            ),
            (
                "foreign:document",
                json!({"agent_id":"audit_agent","actor_id":"admin","revision":98}),
            ),
        ] {
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                .bind(key)
                .bind(store.seal(&receipt).unwrap())
                .execute(&agent.agent_pool)
                .await
                .unwrap();
            assert!(store.migrate_agent_storage(dir.path()).await.is_err());
            sqlx::query("DELETE FROM docs WHERE key=?")
                .bind(key)
                .execute(&agent.agent_pool)
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn notes_reopen_preserves_records_and_rejects_foreign_documents() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        store
            .create_admin_account("admin", "fixture-hash", "generation")
            .await
            .unwrap();
        let metadata = store
            .seal(&json!({"owner_id":"admin","ability_revision":0}))
            .unwrap();
        sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES('notes_agent','Notes','','openai_subscription','fixture','active',?,1,1,1)")
            .bind(metadata).execute(&store.agent_pool).await.unwrap();
        store.migrate_agent_storage(dir.path()).await.unwrap();
        let agent = store.for_agent("notes_agent").await.unwrap();
        agent
            .main_chat_change(0, "notes-startup", "fixture", vec![], |state| {
                state["notes_version"] = json!(1);
                Ok(Value::Null)
            })
            .await
            .unwrap();
        let mut state = webagent_chat::main_chat::empty();
        state["agent_id"] = json!("notes_agent");
        let pending = json!({"request":"pending-startup","state":state,"extra":[],"previous_session":null,"expected_session_revision":null});
        sqlx::query("INSERT INTO docs(key,value) VALUES('main_chat_pending',?)")
            .bind(agent.seal(&pending).unwrap())
            .execute(&agent.agent_pool)
            .await
            .unwrap();
        let before=sqlx::query("SELECT key,value FROM docs WHERE key IN ('main_chat','main_chat_pending','main_notes_emitted') ORDER BY key").fetch_all(&agent.agent_pool).await.unwrap()
            .into_iter().map(|r|(r.get::<String,_>("key"),r.get::<Vec<u8>,_>("value"))).collect::<Vec<_>>();
        let reopened = Store::open(dir.path()).await.unwrap();
        reopened.migrate_agent_storage(dir.path()).await.unwrap();
        let after=sqlx::query("SELECT key,value FROM docs WHERE key IN ('main_chat','main_chat_pending','main_notes_emitted') ORDER BY key").fetch_all(&agent.agent_pool).await.unwrap()
            .into_iter().map(|r|(r.get::<String,_>("key"),r.get::<Vec<u8>,_>("value"))).collect::<Vec<_>>();
        assert_eq!(before, after);
        for (key, value) in [
            ("main_chat", json!({"agent_id":"other_agent"})),
            (
                "main_chat_pending",
                json!({"state":{"agent_id":"other_agent"}}),
            ),
            ("main_notes_emitted", json!("invalid")),
            ("foreign_notes", json!({})),
        ] {
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
                .bind(key).bind(agent.seal(&value).unwrap()).execute(&agent.agent_pool).await.unwrap();
            assert!(store.migrate_agent_storage(dir.path()).await.is_err());
            sqlx::query("DELETE FROM docs WHERE key=?")
                .bind(key)
                .execute(&agent.agent_pool)
                .await
                .unwrap();
            if let Some((_, bytes)) = before.iter().find(|(k, _)| k == key) {
                sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                    .bind(key)
                    .bind(bytes)
                    .execute(&agent.agent_pool)
                    .await
                    .unwrap();
            }
        }
        store.migrate_agent_storage(dir.path()).await.unwrap();
        // #504: another person's Notes under `<key>:user:<id>` are accepted and counted; one for
        // another agent, with a bad user id or under any other key is still refused.
        let mut theirs = webagent_chat::main_chat::empty();
        theirs["agent_id"] = json!("notes_agent");
        let own_rows = [
            ("main_chat:user:member_b", theirs.clone()),
            (
                "main_chat_pending:user:member_b",
                json!({"request":"theirs","state":theirs.clone()}),
            ),
            ("main_notes_emitted:user:member_b", json!(3)),
        ];
        for (key, value) in &own_rows {
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                .bind(key)
                .bind(agent.seal(value).unwrap())
                .execute(&agent.agent_pool)
                .await
                .unwrap();
        }
        store.migrate_agent_storage(dir.path()).await.unwrap();
        for (key, value) in [
            ("main_chat:user:member_b", json!({"agent_id":"other_agent"})),
            ("main_chat:user:Bad Id", theirs.clone()),
            ("main_chat:other", theirs.clone()),
        ] {
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
                .bind(key).bind(agent.seal(&value).unwrap()).execute(&agent.agent_pool).await.unwrap();
            assert!(
                store.migrate_agent_storage(dir.path()).await.is_err(),
                "{key}"
            );
            sqlx::query("DELETE FROM docs WHERE key=?")
                .bind(key)
                .execute(&agent.agent_pool)
                .await
                .unwrap();
            if let Some((_, value)) = own_rows.iter().find(|(own, _)| *own == key) {
                sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                    .bind(key)
                    .bind(agent.seal(value).unwrap())
                    .execute(&agent.agent_pool)
                    .await
                    .unwrap();
            }
        }
        store.migrate_agent_storage(dir.path()).await.unwrap();
    }
    #[tokio::test]
    async fn reopen_rejects_malformed_destination_after_marker() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let metadata = store.seal(&json!({"owner_id":"admin"})).unwrap();
        sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES('agent_3','Third','','openai_subscription','gpt-6-luna','active',?,1,1,1)")
            .bind(metadata).execute(&store.agent_pool).await.unwrap();
        store.migrate_agent_storage(dir.path()).await.unwrap();
        let destination = open_agent_pool(dir.path(), "agent_3").await.unwrap();
        sqlx::query("UPDATE agents SET metadata=x'00' WHERE id='agent_3'")
            .execute(&destination)
            .await
            .unwrap();
        destination.close().await;
        // #519: the error names the agent and keeps the reason, but no name or content.
        let error = store.migrate_agent_storage(dir.path()).await.unwrap_err();
        assert_eq!(error.to_string(), "The start check refused agent agent_3");
        assert!(error.chain().count() > 1, "{error:#}");
        assert!(!format!("{error:?}").contains("Third"));
        // A real start opens every agent first and names it there too.
        let error = Store::open(dir.path()).await.err().unwrap();
        assert_eq!(
            error.to_string(),
            "Agent agent_3 could not be opened at start"
        );
    }
    /// The old row of an agent from before the split outlives its deletion.
    #[tokio::test]
    async fn a_deleted_agent_from_before_the_split_does_not_stop_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        for id in ["agent_5", "agent_6"] {
            let metadata = store.seal(&json!({"owner_id":"admin"})).unwrap();
            sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES(?,'Old','','openai_subscription','fixture','active',?,1,1,1)")
                .bind(id)
                .bind(metadata)
                .execute(&store.agent_pool)
                .await
                .unwrap();
        }
        store.migrate_agent_storage(dir.path()).await.unwrap();
        mark_deletion(dir.path(), "agent_5").unwrap();
        store.unregister_agent("agent_5").await.unwrap();
        store.remove_agent_files("agent_5").await.unwrap();
        store.migrate_agent_storage(dir.path()).await.unwrap();
        assert!(!dir.path().join("agent_data/agent_5").exists());
        store.for_agent("agent_6").await.unwrap();
        // A real start opens everything again.
        drop(Store::open(dir.path()).await.unwrap());
        // An agent that is gone without a recorded deletion is still refused, also when a
        // deletion is tried afterwards.
        sqlx::query("DELETE FROM agent_directory WHERE id='agent_6'")
            .execute(&store.app_pool)
            .await
            .unwrap();
        for _ in 0..2 {
            let error = store.migrate_agent_storage(dir.path()).await.unwrap_err();
            assert_eq!(error.to_string(), "The start check refused agent agent_6");
            store.unregister_agent("agent_6").await.unwrap();
        }
    }
    /// An agent that came back after its deletion and is lost then is not taken for deleted.
    #[tokio::test]
    async fn a_deleted_agent_that_came_back_and_is_lost_still_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let metadata = store.seal(&json!({"owner_id":"admin"})).unwrap();
        sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES('agent_7','Old','','openai_subscription','fixture','active',?,1,1,1)")
            .bind(metadata)
            .execute(&store.agent_pool)
            .await
            .unwrap();
        store.migrate_agent_storage(dir.path()).await.unwrap();
        store.unregister_agent("agent_7").await.unwrap();
        store.migrate_agent_storage(dir.path()).await.unwrap();
        for change in [
            "INSERT INTO agent_directory(id,owner_id) VALUES('agent_7','admin')",
            "DELETE FROM agent_directory WHERE id='agent_7'",
        ] {
            sqlx::query(change).execute(&store.app_pool).await.unwrap();
        }
        let error = store.migrate_agent_storage(dir.path()).await.unwrap_err();
        assert_eq!(error.to_string(), "The start check refused agent agent_7");
    }
    /// #519: an agent known only to the directory (made after the split) is named as well.
    #[tokio::test]
    async fn a_refused_agent_made_after_the_split_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        store.migrate_agent_storage(dir.path()).await.unwrap();
        let pool = open_agent_pool(dir.path(), "agent_new").await.unwrap();
        sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES('agent_new','New','','openai_subscription','gpt-6-luna','active',?,1,1,1)")
            .bind(store.seal(&json!({"owner_id":"admin"})).unwrap())
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO agent_directory(id,owner_id) VALUES('agent_new','admin')")
            .execute(&store.app_pool)
            .await
            .unwrap();
        store.migrate_agent_storage(dir.path()).await.unwrap();
        sqlx::query("INSERT INTO docs(key,value) VALUES('foreign:document',x'00')")
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
        let error = store.migrate_agent_storage(dir.path()).await.unwrap_err();
        assert_eq!(
            format!("{error:#}"),
            "The start check refused agent agent_new: Agent database contains foreign rows"
        );
    }
    #[tokio::test]
    async fn split_rejects_conflicting_destination_without_marker() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let metadata = store.seal(&json!({"owner_id":"admin"})).unwrap();
        sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES('agent_2','Source','','openai_subscription','gpt-6-luna','active',?,1,1,1)")
            .bind(&metadata).execute(&store.agent_pool).await.unwrap();
        let destination = open_agent_pool(dir.path(), "agent_2").await.unwrap();
        sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES('agent_2','Conflicting','','openai_subscription','gpt-6-luna','active',?,1,1,1)")
            .bind(metadata).execute(&destination).await.unwrap();
        destination.close().await;
        assert!(store.migrate_agent_storage(dir.path()).await.is_err());
        assert!(store.get(MARKER).await.unwrap().is_none());
        let retry = open_agent_pool(dir.path(), "agent_2").await.unwrap();
        sqlx::query("DELETE FROM agents WHERE id='agent_2'")
            .execute(&retry)
            .await
            .unwrap();
        retry.close().await;
        store.migrate_agent_storage(dir.path()).await.unwrap();
        assert!(store.get(MARKER).await.unwrap().is_some());
    }

    /// A store with agent `agent_stop_test`, made after the split and past the start check.
    async fn with_agent(root: &Path) -> Store {
        let store = Store::open(root).await.unwrap();
        store
            .create_admin_account("admin", "fixture-hash", "generation")
            .await
            .unwrap();
        store.migrate_agent_storage(root).await.unwrap();
        let pool = open_agent_pool(root, STOPPED).await.unwrap();
        sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES(?,'New','','openai_subscription','gpt-6-luna','active',?,1,1,1)")
            .bind(STOPPED)
            .bind(store.seal(&json!({"owner_id":"admin"})).unwrap())
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
        store.register_agent(STOPPED, "admin").await.unwrap();
        store
    }
    const STOPPED: &str = "agent_stop_test";
    fn stopped<T>(result: Result<T>) -> bool {
        result.is_err_and(|error| agent_stop::is_stopped(&error))
    }

    /// #519 step 2: every way to a stopped agent's database is refused, in this process and in
    /// another one that already had it open; a restart keeps the mark and starts.
    #[tokio::test]
    async fn a_stopped_agent_cannot_be_opened_anywhere_and_a_restart_keeps_it_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let store = with_agent(dir.path()).await;
        let other = Store::open(dir.path()).await.unwrap();
        let held = store.for_agent(STOPPED).await.unwrap();
        let elsewhere = other.for_agent(STOPPED).await.unwrap();
        for view in [&held, &elsewhere] {
            sqlx::query("SELECT 1")
                .execute(&view.agent_pool)
                .await
                .unwrap();
        }
        store.stop_agent(STOPPED, "fixture").await.unwrap();
        for handle in [&store, &held, &other, &elsewhere] {
            assert!(stopped(handle.for_agent(STOPPED).await));
        }
        assert!(stopped(open_agent_pool(dir.path(), STOPPED).await));
        assert!(stopped(store.register_agent(STOPPED, "admin").await));
        assert!(stopped(store.unregister_agent(STOPPED).await));
        let recorded: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_deletions")
            .fetch_one(&store.app_pool)
            .await
            .unwrap();
        assert_eq!(recorded, 0);
        assert!(stopped(store.remove_agent_files(STOPPED).await));
        assert!(store
            .open_agent_ids()
            .await
            .unwrap()
            .iter()
            .all(|id| id != STOPPED));
        for view in [&held, &elsewhere] {
            assert!(sqlx::query("SELECT 1")
                .execute(&view.agent_pool)
                .await
                .is_err());
        }
        assert!(store.for_agent("shared_default").await.is_ok());
        let restarted = Store::open(dir.path()).await.unwrap();
        restarted.migrate_agent_storage(dir.path()).await.unwrap();
        assert!(stopped(restarted.for_agent(STOPPED).await));
        assert_eq!(
            restarted.agent_stop(STOPPED).await.unwrap().unwrap().reason,
            "fixture"
        );
        // A mark that cannot be read refuses.
        sqlx::query("ALTER TABLE agent_stops RENAME TO gone")
            .execute(&store.app_pool)
            .await
            .unwrap();
        std::fs::remove_dir_all(dir.path().join("db/agent_stops")).unwrap();
        assert!(restarted.for_agent(STOPPED).await.is_err());
    }

    /// #519 step 2: only a passed full check lets the agent return, and a missing database is
    /// refused without being created.
    #[tokio::test]
    async fn only_a_passed_check_lets_a_stopped_agent_return() {
        let dir = tempfile::tempdir().unwrap();
        let store = with_agent(dir.path()).await;
        // Another process that has it open and looks at nothing until the agent is back.
        let idle = Store::open(dir.path()).await.unwrap();
        let idle_view = idle.for_agent(STOPPED).await.unwrap();
        let view = store.for_agent(STOPPED).await.unwrap();
        sqlx::query("INSERT INTO docs(key,value) VALUES('foreign:document',x'00')")
            .execute(&view.agent_pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO agent_memberships(user_id,agent_id,value) VALUES('guest_1',?,x'00')",
        )
        .bind(STOPPED)
        .execute(&view.agent_pool)
        .await
        .unwrap();
        store.stop_agent(STOPPED, "fixture").await.unwrap();
        store.remove_account_memberships("guest_1").await.unwrap();
        assert_eq!(
            store.recheck_stopped_agent(STOPPED).await.unwrap(),
            Recheck::Refused("Agent database contains foreign rows".into())
        );
        assert!(stopped(store.for_agent(STOPPED).await));
        let folder = dir.path().join("agent_data").join(STOPPED);
        let aside = dir.path().join("aside");
        std::fs::rename(&folder, &aside).unwrap();
        assert!(matches!(
            store.recheck_stopped_agent(STOPPED).await.unwrap(),
            Recheck::Refused(_)
        ));
        assert!(!folder.exists());
        std::fs::rename(&aside, &folder).unwrap();
        let repair = store.stopped_agent_for_check(STOPPED).await.unwrap();
        sqlx::query("DELETE FROM docs WHERE key='foreign:document'")
            .execute(&repair.agent_pool)
            .await
            .unwrap();
        repair.agent_pool.close().await;
        assert_eq!(
            store.recheck_stopped_agent(STOPPED).await.unwrap(),
            Recheck::Open
        );
        let view = store.for_agent(STOPPED).await.unwrap();
        let members: i64 =
            sqlx::query_scalar("SELECT count(*) FROM agent_memberships WHERE user_id='guest_1'")
                .fetch_one(&view.agent_pool)
                .await
                .unwrap();
        assert_eq!(members, 0, "the deleted account's membership went first");
        // The pool from before the stop stays shut; asking again gives that process a new one.
        assert!(sqlx::query("SELECT 1")
            .execute(&idle_view.agent_pool)
            .await
            .is_err());
        for handle in [&idle_view, &idle] {
            let again = handle.for_agent(STOPPED).await.unwrap();
            sqlx::query("SELECT 1")
                .execute(&again.agent_pool)
                .await
                .unwrap();
        }
    }
}
