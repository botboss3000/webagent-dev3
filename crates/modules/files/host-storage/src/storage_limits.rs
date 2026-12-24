//! Per-session storage use and the storage-full check on the storage handle.
use crate::attachments::AttachmentStoreExt;
use anyhow::Result;
use serde_json::json;
use sqlx::Row;
use std::collections::HashMap;
use webagent_storage_host::StorageStore;

/// Key of the `storage_state` record the limit service keeps (level reached, whether full).
pub const STATE_KEY: &str = "storage_state";
/// Key of the user's storage cleanup policy record.
pub const POLICY_KEY: &str = "storage_cleanup_policy";

/// Store methods of this file as a root-local extension trait (root split S1): the root's
/// `Store` can become a plain alias of the storage handle once no inherent impl remains.
#[allow(async_fn_in_trait)]
pub trait StorageLimitsStoreExt {
    async fn session_bytes(&self) -> Result<HashMap<String, u64>>;
    async fn history_bytes(&self) -> Result<HashMap<String, u64>>;
    async fn storage_breakdown(&self) -> Result<serde_json::Value>;
    async fn session_file_bytes(&self) -> Result<HashMap<String, (u64, u64)>>;
    async fn remove_session_files(&self, sid: &str) -> Result<(u64, u64)>;
    async fn storage_full(&self) -> Result<bool>;
}
impl StorageLimitsStoreExt for StorageStore {
    /// Bytes each session takes up: its history, messages and events as stored, its files,
    /// and its browser and Sandbox folders.
    async fn session_bytes(&self) -> Result<HashMap<String, u64>> {
        let mut sizes = self.history_bytes().await?;
        for record in self.list("attachment:").await? {
            if let Some(sid) = record["session_id"].as_str() {
                *sizes.entry(sid.to_owned()).or_default() += record["bytes"].as_u64().unwrap_or(0);
            }
        }
        for (sid, bytes) in self.folder_bytes().await? {
            *sizes.entry(sid).or_default() += bytes;
        }
        Ok(sizes)
    }

    /// Bytes of each session's history, messages and events as stored (payload lengths).
    async fn history_bytes(&self) -> Result<HashMap<String, u64>> {
        let mut sizes: HashMap<String, u64> = HashMap::new();
        for (table, column) in [
            ("interactions", "item"),
            ("chat", "content"),
            ("events", "payload"),
        ] {
            let rows = sqlx::query(&format!(
                "SELECT session_id AS sid,SUM(LENGTH({column})) AS bytes FROM {table} GROUP BY session_id"
            ))
            .fetch_all(&self.pool)
            .await?;
            for row in rows {
                let Some(sid) = row.get::<Option<String>, _>("sid") else {
                    continue;
                };
                *sizes.entry(sid).or_default() +=
                    row.get::<Option<i64>, _>("bytes").unwrap_or(0) as u64;
            }
        }
        Ok(sizes)
    }

    /// What fills this account's storage, in bytes: `history` (sessions' history, messages
    /// and events), `files` (attachments), `folders` (browser and Sandbox folders),
    /// `ui_elements` (saved UI elements), `guest_archives` (archived chats of the account's
    /// agents' guests, `docs/guest-accounts.md`) and `other`: the rest of the database's live pages
    /// (run records, Main Notes, settings, indexes and page overhead; row lengths are stored
    /// payload bytes, so page overhead lands here too). The parts add up to
    /// [`AttachmentStoreExt::storage_used`]'s sum of the same inputs.
    async fn storage_breakdown(&self) -> Result<serde_json::Value> {
        let inputs = self.storage_inputs().await?;
        let folders = Self::folder_bytes_of(inputs.ids)
            .await?
            .values()
            .fold(0u64, |total, bytes| total.saturating_add(*bytes));
        let ui_elements = {
            let (root, user) = (self.root.clone(), self.user_id.clone());
            tokio::task::spawn_blocking(move || {
                webagent_native_tools::sandbox::elements::user_bytes(&root, &user)
            })
            .await?
        };
        // Stored payloads never take more than the live pages; saturate for a write in between.
        let history = self
            .history_bytes()
            .await?
            .values()
            .fold(0u64, |total, bytes| total.saturating_add(*bytes))
            .min(inputs.database);
        Ok(json!({
            "history": history,
            "files": inputs.files,
            "folders": folders,
            "ui_elements": ui_elements,
            "guest_archives": inputs.guest_archives,
            "other": inputs.database - history,
        }))
    }

    /// Bytes and count of the files attached in session `sid`.
    async fn session_file_bytes(&self) -> Result<HashMap<String, (u64, u64)>> {
        let mut files: HashMap<String, (u64, u64)> = HashMap::new();
        for record in self.list("attachment:").await? {
            if let Some(sid) = record["session_id"].as_str() {
                let entry = files.entry(sid.to_owned()).or_default();
                entry.0 += 1;
                entry.1 += record["bytes"].as_u64().unwrap_or(0);
            }
        }
        Ok(files)
    }

    /// Delete the files attached in session `sid`, keeping the session and its messages
    /// (their files then show as removed). Returns the files and bytes removed.
    async fn remove_session_files(&self, sid: &str) -> Result<(u64, u64)> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows = sqlx::query("SELECT key,value FROM docs WHERE key GLOB 'attachment:*'")
            .fetch_all(&mut *tx)
            .await?;
        let mut removed = Vec::new();
        let mut bytes = 0u64;
        let mut by_agent: HashMap<String, u64> = HashMap::new();
        for row in rows {
            let key: String = row.get("key");
            let Ok(record) = self.unseal(&row.get::<Vec<u8>, _>("value")) else {
                continue;
            };
            if record["session_id"] != sid {
                continue;
            }
            let size = record["bytes"].as_u64().unwrap_or(0);
            bytes = bytes.saturating_add(size);
            if let Some(agent) = record["agent_id"].as_str() {
                *by_agent.entry(agent.to_owned()).or_default() += size;
            }
            sqlx::query("DELETE FROM docs WHERE key=?")
                .bind(&key)
                .execute(&mut *tx)
                .await?;
            removed.push(key);
        }
        if bytes > 0 {
            if let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>(
                "SELECT value FROM docs WHERE key='attachment_quota'",
            )
            .fetch_optional(&mut *tx)
            .await?
            {
                let mut quota = self.unseal(&raw)?;
                quota["bytes"] = json!(quota["bytes"].as_u64().unwrap_or(0).saturating_sub(bytes));
                self.write_document(&mut tx, webagent_files::QUOTA_KEY, &quota)
                    .await?;
                removed.push(webagent_files::QUOTA_KEY.into());
            }
            for (agent, size) in by_agent {
                let key = webagent_files::agent_quota_key(&agent);
                webagent_files::repository::subtract_quota(self, &mut tx, &key, size).await?;
                removed.push(key);
            }
        }
        tx.commit().await?;
        let count = removed
            .iter()
            .filter(|key| key.starts_with("attachment:"))
            .count() as u64;
        self.remove_blobs(
            removed
                .iter()
                .filter_map(|key| key.strip_prefix("attachment:")),
        );
        Ok((count, bytes))
    }

    /// Whether the limit service marked this account full. Read past the record cache: the
    /// loop asks while the API process writes it.
    async fn storage_full(&self) -> Result<bool> {
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(STATE_KEY)
            .fetch_optional(&self.pool)
            .await?;
        Ok(match raw {
            Some(raw) => self.unseal(&raw)?["full"] == true,
            None => false,
        })
    }
}
