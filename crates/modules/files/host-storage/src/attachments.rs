//! Files attachment repository on the user-plane pool, cache and storage codec.
//! Attachment bytes live as encrypted files in `user_data/<user>/blobs/<attachment id>`;
//! records hold metadata only. Write the file before committing its record and remove it
//! after the record is gone, so a crash can leave only an unreferenced file.
use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use webagent_storage_host::StorageStore;

/// C7: what [`AttachmentStoreExt::storage_used`] reads from the account database.
#[derive(Clone, Debug)]
pub struct StorageInputs {
    /// Attachment quota bytes.
    pub files: u64,
    /// Bytes of the database's live pages (see `database_live_bytes`).
    pub database: u64,
    /// Session keys whose folders count.
    pub ids: Vec<String>,
    /// Bytes of the account's guest archive files (the `guest_archives` rows' sum).
    pub guest_archives: u64,
}

/// Bytes of a database's live pages: `(page_count - freelist_count) * page_size`. The three
/// reads run outside a transaction, so a write landing between them can make the result
/// differ by a few pages; fine for a usage meter.
async fn live_page_bytes(connection: &mut sqlx::SqliteConnection) -> Result<u64> {
    let page_size: i64 = sqlx::query_scalar("PRAGMA page_size")
        .fetch_one(&mut *connection)
        .await?;
    let pages: i64 = sqlx::query_scalar("PRAGMA page_count")
        .fetch_one(&mut *connection)
        .await?;
    let free: i64 = sqlx::query_scalar("PRAGMA freelist_count")
        .fetch_one(&mut *connection)
        .await?;
    Ok(u64::try_from(pages.saturating_sub(free))
        .unwrap_or(0)
        .saturating_mul(u64::try_from(page_size).unwrap_or(0)))
}

/// Attachment blob storage on the storage handle. Callers use the concrete `StorageStore`, so
/// the futures' `Send` is known at each call site.
#[allow(async_fn_in_trait)]
pub trait AttachmentStoreExt {
    fn blob_dir(&self) -> std::path::PathBuf;
    fn blob_aad(&self) -> Vec<u8>;
    async fn write_blob(&self, aid: &str, media: &str, bytes: &[u8]) -> Result<()>;
    async fn attachment_bytes(&self, record: &Value) -> Result<Vec<u8>>;
    fn link_blob(&self, from: &str, to: &str) -> Result<()>;
    fn remove_blobs<'a>(&self, ids: impl IntoIterator<Item = &'a str>);
    async fn folder_bytes(&self) -> Result<std::collections::HashMap<String, u64>>;
    async fn session_keys(&self) -> Result<Vec<String>>;
    async fn folder_bytes_of(ids: Vec<String>) -> Result<std::collections::HashMap<String, u64>>;
    async fn storage_used(&self) -> Result<u64>;
    async fn database_live_bytes(&self) -> Result<u64>;
    async fn storage_inputs(&self) -> Result<StorageInputs>;
    async fn storage_used_from(
        root: &std::path::Path,
        user: &str,
        inputs: StorageInputs,
    ) -> Result<u64>;
    async fn delete_pending_upload(&self, sid: &str, aid: &str) -> Result<()>;
    /// The record with its bytes in `data` (memory only). Schema 1 and 2 records already carry them.
    async fn attachment_with_data(&self, record: Value) -> Result<Value>;
}
impl AttachmentStoreExt for StorageStore {
    fn blob_dir(&self) -> std::path::PathBuf {
        self.root
            .join("user_data")
            .join(&self.user_id)
            .join("blobs")
    }
    fn blob_aad(&self) -> Vec<u8> {
        format!("v3-attachment-file-v1:{}", self.user_id).into_bytes()
    }
    /// Encrypt and durably write one attachment file (temporary name, fsync, rename).
    /// Compression and encryption of a large upload run on the blocking pool with the file
    /// write, so they do not hold up the async workers.
    async fn write_blob(&self, aid: &str, media: &str, bytes: &[u8]) -> Result<()> {
        // Read here, not in the closure: tests fix the settings for their own thread.
        let compression = webagent_storage::compression::Compression::current();
        let compress = compression.applies_to_media(media);
        let codec = self.codec.clone();
        let aad = self.blob_aad();
        let bytes = bytes.to_vec();
        let dir = self.blob_dir();
        let aid = aid.to_owned();
        tokio::task::spawn_blocking(move || -> Result<()> {
            use std::io::Write;
            let plain = if compress {
                compression.pack(bytes)?
            } else {
                bytes
            };
            let sealed = codec.seal_bytes(&aad, &plain)?;
            drop(plain);
            std::fs::create_dir_all(&dir)?;
            let temporary = dir.join(format!(".{aid}.tmp"));
            // Owner-only: other local accounts never need these files.
            let mut file = {
                use webagent_platform::fs::OpenOptionsExt;
                std::fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .mode(0o600)
                    .open(&temporary)?
            };
            file.write_all(&sealed)?;
            file.sync_all()?;
            std::fs::rename(&temporary, dir.join(&aid))?;
            Ok(())
        })
        .await?
    }

    /// Decoded bytes of any attachment schema.
    async fn attachment_bytes(&self, record: &Value) -> Result<Vec<u8>> {
        webagent_files::uploads::content_bytes(&self.attachment_with_data(record.clone()).await?)
    }
    /// Give a copied record its own file name; a missing source (legacy record) is skipped.
    fn link_blob(&self, from: &str, to: &str) -> Result<()> {
        let dir = self.blob_dir();
        match webagent_platform::link_or_copy(&dir.join(from), &dir.join(to)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => Ok(result?),
        }
    }
    /// Remove files whose records were deleted; missing files are already gone.
    fn remove_blobs<'a>(&self, ids: impl IntoIterator<Item = &'a str>) {
        let dir = self.blob_dir();
        for aid in ids {
            if webagent_files::uploads::upload_id_ok(aid) {
                let _ = std::fs::remove_file(dir.join(aid));
            }
        }
    }
    /// Bytes of each of this user's sessions' browser and Sandbox folders, as the worker
    /// publishes them. The rest of `/workspaces` is not counted: only administrator
    /// app-development tools write there, and that work is not the user's own storage.
    async fn folder_bytes(&self) -> Result<std::collections::HashMap<String, u64>> {
        Self::folder_bytes_of(self.session_keys().await?).await
    }
    async fn session_keys(&self) -> Result<Vec<String>> {
        Ok(
            // A primary-key range (';' follows ':'), not LIKE, which ignores case and
            // so cannot use the key index: every upload would scan the whole table.
            sqlx::query_scalar("SELECT key FROM docs WHERE key>='session:' AND key<'session;'")
                .fetch_all(&self.pool)
                .await?,
        )
    }
    /// Bytes of the given sessions' (`session:<id>` keys) folders, from the worker's files.
    async fn folder_bytes_of(ids: Vec<String>) -> Result<std::collections::HashMap<String, u64>> {
        // The worker writes these beside its socket: `runtime/worker` for a worker inside the API
        // container, the worker container's folder (`V3_TOOL_SOCKET`, stream D4) otherwise.
        let worker_folder = std::env::var_os("V3_TOOL_SOCKET")
            .map(std::path::PathBuf::from)
            .and_then(|socket| socket.parent().map(std::path::Path::to_path_buf))
            .unwrap_or_else(|| webagent_configuration::paths::runtime().join("worker"));
        let published = |variable: &str, file: &str| {
            std::env::var_os(variable)
                .map_or_else(|| worker_folder.join(file), std::path::PathBuf::from)
        };
        let files = [
            published("V3_BROWSER_USAGE", "browser-usage.json"),
            published("V3_SANDBOX_USAGE", "sandbox-usage.json"),
        ];
        Ok(tokio::task::spawn_blocking(move || {
            let mut sessions = std::collections::HashMap::new();
            for usage in &files {
                // Small (one number per session folder); missing until the worker first writes it.
                let folders: std::collections::HashMap<String, u64> = std::fs::read(usage)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .unwrap_or_default();
                for sid in ids.iter().filter_map(|key| key.strip_prefix("session:")) {
                    if let Some(bytes) = folders.get(sid).filter(|bytes| **bytes > 0) {
                        let total: &mut u64 = sessions.entry(sid.to_owned()).or_default();
                        *total = total.saturating_add(*bytes);
                    }
                }
            }
            sessions
        })
        .await?)
    }
    /// Bytes this user stores: the database's live pages, attachment files, browser
    /// folders, Sandbox folders and saved UI elements.
    async fn storage_used(&self) -> Result<u64> {
        let inputs = self.storage_inputs().await?;
        Self::storage_used_from(&self.root, &self.user_id, inputs).await
    }
    /// Bytes of the live pages in this user's database: what its records take, without the
    /// pages deletes freed (SQLite keeps those in the file and reuses them for new writes).
    /// Includes committed pages still in the write-ahead log. No table scan.
    async fn database_live_bytes(&self) -> Result<u64> {
        let mut connection = self.pool.acquire().await?;
        live_page_bytes(&mut connection).await
    }
    /// C7: what [`Self::storage_used`] reads from the account database: the attachment
    /// quota's bytes, the live database bytes and the session keys whose folders count.
    async fn storage_inputs(&self) -> Result<StorageInputs> {
        let files = self
            .get(webagent_files::QUOTA_KEY)
            .await?
            .and_then(|quota| quota["bytes"].as_u64())
            .unwrap_or(0);
        Ok(StorageInputs {
            files,
            database: self.database_live_bytes().await?,
            ids: self.session_keys().await?,
            guest_archives: sqlx::query_scalar::<_, i64>(
                "SELECT COALESCE(SUM(bytes),0) FROM guest_archives",
            )
            .fetch_one(&self.pool)
            .await
            .map_or(0, |bytes| u64::try_from(bytes).unwrap_or(0)),
        })
    }
    /// [`Self::storage_used`] from inputs read earlier and the files on disk; reads no
    /// database, so the storage-limit pass can check an unchanged account without opening it.
    async fn storage_used_from(
        root: &std::path::Path,
        user: &str,
        inputs: StorageInputs,
    ) -> Result<u64> {
        // The database counts by its live pages (read with the inputs), not its file sizes:
        // freed pages stay in the file, and the write-ahead log repeats committed pages.
        let folders = Self::folder_bytes_of(inputs.ids)
            .await?
            .values()
            .fold(0u64, |total, bytes| total.saturating_add(*bytes));
        Ok(inputs
            .files
            .saturating_add(inputs.database)
            .saturating_add(inputs.guest_archives)
            .saturating_add(folders)
            .saturating_add({
                let (root, user) = (root.to_path_buf(), user.to_owned());
                tokio::task::spawn_blocking(move || {
                    webagent_native_tools::sandbox::elements::user_bytes(&root, &user)
                })
                .await?
            }))
    }
    /// Remove only an unclaimed upload owned by this session and decrement its quota atomically.
    async fn delete_pending_upload(&self, sid: &str, aid: &str) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let Some(record) =
            webagent_files::repository::delete_pending_upload(self, &mut tx, sid, aid).await?
        else {
            return Ok(());
        };
        tx.commit().await?;
        let mut keys = vec![
            webagent_files::attachment_key(aid),
            webagent_files::QUOTA_KEY.into(),
        ];
        if let Some(agent) = record["agent_id"].as_str() {
            keys.push(webagent_files::agent_quota_key(agent));
        }
        self.remove_blobs([aid]);
        Ok(())
    }
    /// The record with its bytes in `data` (memory only). Schema 1 and 2 records already carry them.
    async fn attachment_with_data(&self, mut record: Value) -> Result<Value> {
        if record["schema_version"] == 3 {
            let aid = record["id"]
                .as_str()
                .ok_or_else(|| anyhow!("Invalid attachment"))?;
            webagent_files::uploads::upload_id_ok(aid)
                .then_some(())
                .ok_or_else(|| anyhow!("Invalid attachment"))?;
            let sealed = tokio::fs::read(self.blob_dir().join(aid))
                .await
                .map_err(|_| anyhow!("Attachment bytes unavailable"))?;
            // Decrypt, decompress and encode on the blocking pool, off the async workers.
            let codec = self.codec.clone();
            let aad = self.blob_aad();
            let data = tokio::task::spawn_blocking(move || -> Result<String> {
                let bytes =
                    webagent_storage::compression::unpack(codec.unseal_bytes(&aad, &sealed)?)?;
                Ok(STANDARD.encode(bytes))
            })
            .await??;
            record["data"] = json!(data);
        }
        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::live_page_bytes;
    use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode};
    use sqlx::{ConnectOptions, Connection};

    #[test]
    fn live_page_bytes_fall_after_deletes_while_the_file_keeps_its_size() {
        let dir = std::env::temp_dir().join(format!(
            "live-pages-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("t.db");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut connection = SqliteConnectOptions::new()
                .filename(&file)
                .create_if_missing(true)
                .journal_mode(SqliteJournalMode::Delete)
                .connect()
                .await
                .unwrap();
            sqlx::query("CREATE TABLE docs(key TEXT PRIMARY KEY, value BLOB)")
                .execute(&mut connection)
                .await
                .unwrap();
            for n in 0..40 {
                sqlx::query("INSERT INTO docs VALUES(?, zeroblob(65536))")
                    .bind(format!("row{n}"))
                    .execute(&mut connection)
                    .await
                    .unwrap();
            }
            let (counted_before, file_before) = (
                live_page_bytes(&mut connection).await.unwrap(),
                std::fs::metadata(&file).unwrap().len(),
            );
            sqlx::query("DELETE FROM docs")
                .execute(&mut connection)
                .await
                .unwrap();
            let (counted_after, file_after) = (
                live_page_bytes(&mut connection).await.unwrap(),
                std::fs::metadata(&file).unwrap().len(),
            );
            connection.close().await.unwrap();
            assert!(
                counted_after + 2 * 1024 * 1024 < counted_before,
                "{counted_before} -> {counted_after}"
            );
            assert_eq!(file_after, file_before);
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
