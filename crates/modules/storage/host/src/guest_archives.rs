//! The files and rows of an owner's guest archive (`docs/guest-accounts.md`, "Guest archive"):
//! `user_data/<owner>/guest-archives/<id>.bin`, the archive's JSON compressed and sealed with the
//! installation key, bound to the owner and the id; one `guest_archives` row each. What an archive
//! keeps is decided by `webagent_accounts::guest_archive`.
use crate::StorageStore;
use anyhow::{anyhow, Result};
use serde_json::Value;
use std::path::PathBuf;

const FOLDER: &str = "guest-archives";

/// An archive id is the 64 hex characters of `webagent_accounts::guest_archive::archive_id`.
#[must_use]
pub fn valid_archive_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

impl StorageStore {
    fn guest_archive_dir(&self) -> PathBuf {
        self.root.join("user_data").join(&self.user_id).join(FOLDER)
    }
    fn guest_archive_aad(&self, id: &str) -> Vec<u8> {
        format!("guest-archive:v1:{}:{id}", self.user_id).into_bytes()
    }
    /// Compress and seal an archive document, then write it durably: a temporary name,
    /// fsync, rename, fsync of the folder. A retry of the same id overwrites its own file.
    /// Returns the file's size.
    pub async fn write_guest_archive(&self, id: &str, document: &Value) -> Result<u64> {
        if !valid_archive_id(id) {
            return Err(anyhow!("Invalid archive id"));
        }
        let packed = webagent_storage::compression::Compression::current()
            .pack(serde_json::to_vec(document)?)?;
        let sealed = self
            .codec
            .seal_bytes(&self.guest_archive_aad(id), &packed)?;
        let dir = self.guest_archive_dir();
        tokio::fs::create_dir_all(&dir).await?;
        let temporary = dir.join(format!("{id}.tmp"));
        tokio::fs::write(&temporary, &sealed).await?;
        tokio::fs::File::open(&temporary).await?.sync_all().await?;
        tokio::fs::rename(&temporary, dir.join(format!("{id}.bin"))).await?;
        tokio::fs::File::open(&dir).await?.sync_all().await?;
        Ok(u64::try_from(sealed.len()).unwrap_or(u64::MAX))
    }
    /// Open one archive of this account; `None` when it has no row or no file.
    pub async fn read_guest_archive(&self, id: &str) -> Result<Option<Value>> {
        if !valid_archive_id(id) || !self.has_guest_archive(id).await? {
            return Ok(None);
        }
        let sealed = match tokio::fs::read(self.guest_archive_dir().join(format!("{id}.bin"))).await
        {
            Ok(sealed) => sealed,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let packed = self
            .codec
            .unseal_bytes(&self.guest_archive_aad(id), &sealed)?;
        Ok(Some(serde_json::from_slice(
            &webagent_storage::compression::unpack(packed)?,
        )?))
    }
    /// Whether this account has the archive's row.
    pub async fn has_guest_archive(&self, id: &str) -> Result<bool> {
        Ok(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM guest_archives WHERE id=?")
                .bind(id)
                .fetch_one(&self.pool)
                .await?
                > 0,
        )
    }
    /// Delete one archive: its file, then its row. Returns whether it existed.
    pub async fn remove_guest_archive(&self, id: &str) -> Result<bool> {
        if !valid_archive_id(id) {
            return Ok(false);
        }
        match tokio::fs::remove_file(self.guest_archive_dir().join(format!("{id}.bin"))).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        Ok(sqlx::query("DELETE FROM guest_archives WHERE id=?")
            .bind(id)
            .execute(&self.pool)
            .await?
            .rows_affected()
            > 0)
    }
    /// Delete every archive of one agent's guests (the agent is deleted). Returns how many went.
    pub async fn remove_agent_guest_archives(&self, agent: &str) -> Result<u64> {
        let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM guest_archives WHERE agent_id=?")
            .bind(agent)
            .fetch_all(&self.pool)
            .await?;
        let mut removed = 0;
        for id in &ids {
            removed += u64::from(self.remove_guest_archive(id).await?);
        }
        Ok(removed)
    }
    /// Remove archive files with no row that are older than `older_than` seconds: a crash
    /// between a file and its row, whose chat a later retry no longer archived. Returns how many.
    pub async fn sweep_guest_archive_files(&self, older_than: u64) -> Result<u64> {
        let dir = self.guest_archive_dir();
        let mut entries = match tokio::fs::read_dir(&dir).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error.into()),
        };
        let cutoff = std::time::SystemTime::now()
            .checked_sub(std::time::Duration::from_secs(older_than))
            .unwrap_or(std::time::UNIX_EPOCH);
        let mut removed = 0;
        while let Some(entry) = entries.next_entry().await? {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some((id, extension)) = name.split_once('.') else {
                continue;
            };
            if !valid_archive_id(id) || !matches!(extension, "bin" | "tmp") {
                continue;
            }
            let old = entry.metadata().await?.modified()? < cutoff;
            if old && (extension == "tmp" || !self.has_guest_archive(id).await?) {
                tokio::fs::remove_file(entry.path()).await?;
                removed += 1;
            }
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::valid_archive_id;

    #[test]
    fn only_64_lowercase_hex_characters_name_an_archive() {
        let good = "0123456789abcdef".repeat(4);
        assert!(valid_archive_id(&good));
        for bad in [
            String::new(),
            good[..12].to_owned(),
            format!("{good}0"),
            good.to_uppercase(),
            format!("../{}", &good[3..]),
            format!("{}/x", &good[2..]),
            format!("{}..", &good[2..]),
            format!("{}\u{e9}", &good[2..]),
        ] {
            assert!(!valid_archive_id(&bad), "{bad}");
        }
    }
}
