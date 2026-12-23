//! Saved versions of an agent's instruction texts (prompt slots), for compare and restore on the
//! Instructions page (docs/agent-instructions.md). Every writer of `agent_prompts` calls [`record`]
//! in its own transaction, so page, `edit_agent_prompt` and `edit_own_prompt` edits are all kept.
//! Contents stay sealed exactly as in `agent_prompts`; versions never enter a model call and no
//! agent tool can read, restore or delete them (HTTP routes for managers only).
use crate::StorageStore;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::{Row, SqliteConnection};

/// Versions kept per slot; older ones are removed in the writing transaction. Worst case per
/// agent: this times `PROMPT_SLOT_TOTAL_MAX` (64 KiB), about 3.2 MB, counted in its storage.
pub const VERSIONS_PER_SLOT: i64 = 50;

/// The table, created with the other agent-plane tables. `content` is NULL only for the marker
/// row a history deletion leaves (`note` says who removed how many).
pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS agent_prompt_versions(
    seq INTEGER PRIMARY KEY AUTOINCREMENT, agent_id TEXT NOT NULL, slot_name TEXT NOT NULL,
    revision INTEGER NOT NULL, content BLOB, author TEXT NOT NULL, via TEXT NOT NULL,
    saved_at INTEGER NOT NULL, note TEXT);
    CREATE INDEX IF NOT EXISTS agent_prompt_versions_slot ON agent_prompt_versions(agent_id,slot_name,seq);";

/// Keep `sealed` (the slot text at `revision`) as a version when no version holds it yet: text
/// saved before history existed, replaced or deleted, stays restorable.
pub async fn keep(
    tx: &mut SqliteConnection,
    agent_id: &str,
    slot: &str,
    revision: i64,
    sealed: &[u8],
    now: i64,
) -> Result<()> {
    let kept: Option<i64> = sqlx::query_scalar(
        "SELECT seq FROM agent_prompt_versions WHERE agent_id=? AND slot_name=? AND revision=? AND content IS NOT NULL",
    )
    .bind(agent_id)
    .bind(slot)
    .bind(revision)
    .fetch_optional(&mut *tx)
    .await?;
    if kept.is_none() {
        insert(
            tx,
            agent_id,
            slot,
            revision,
            Some(sealed),
            "",
            "earlier",
            now,
        )
        .await?;
    }
    Ok(())
}

/// Keeps the slot's new state as a version. `previous` is the row being replaced (revision and
/// sealed content): kept first when no version holds it yet, so text saved before history
/// existed can still be restored. `via` is `page` or `agent_tool`.
#[allow(clippy::too_many_arguments)]
pub async fn record(
    tx: &mut SqliteConnection,
    agent_id: &str,
    slot: &str,
    previous: Option<(i64, Vec<u8>)>,
    revision: i64,
    sealed: &[u8],
    author: &str,
    via: &str,
    now: i64,
) -> Result<()> {
    if let Some((old_revision, old_content)) = previous {
        keep(tx, agent_id, slot, old_revision, &old_content, now).await?;
    }
    insert(tx, agent_id, slot, revision, Some(sealed), author, via, now).await?;
    sqlx::query(
        "DELETE FROM agent_prompt_versions WHERE agent_id=? AND slot_name=? AND content IS NOT NULL
         AND seq NOT IN (SELECT seq FROM agent_prompt_versions WHERE agent_id=? AND slot_name=?
         AND content IS NOT NULL ORDER BY seq DESC LIMIT ?)",
    )
    .bind(agent_id)
    .bind(slot)
    .bind(agent_id)
    .bind(slot)
    .bind(VERSIONS_PER_SLOT)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn insert(
    tx: &mut SqliteConnection,
    agent_id: &str,
    slot: &str,
    revision: i64,
    content: Option<&[u8]>,
    author: &str,
    via: &str,
    now: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO agent_prompt_versions(agent_id,slot_name,revision,content,author,via,saved_at)
         VALUES(?,?,?,?,?,?,?)",
    )
    .bind(agent_id)
    .bind(slot)
    .bind(revision)
    .bind(content)
    .bind(author)
    .bind(via)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// The first line of `text`, at most 120 characters.
fn preview(text: &str) -> String {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim()
        .chars()
        .take(120)
        .collect()
}

impl StorageStore {
    /// Newest first: `{seq, revision, author, via, saved_at, preview}`, and deletion markers
    /// `{seq, deleted: true, author, saved_at, note}`.
    pub async fn prompt_versions(&self, slot: &str) -> Result<Vec<Value>> {
        Self::validate_prompt_slot_name(slot)?;
        let rows = sqlx::query(
            "SELECT seq,revision,content,author,via,saved_at,note FROM agent_prompt_versions
             WHERE agent_id=? AND slot_name=? ORDER BY seq DESC",
        )
        .bind(&self.agent_id)
        .bind(slot)
        .fetch_all(&self.agent_pool)
        .await?;
        rows.iter()
            .map(|row| {
                let common = json!({"seq": row.get::<i64, _>("seq"),
                    "author": row.get::<String, _>("author"), "saved_at": row.get::<i64, _>("saved_at")});
                let Some(sealed) = row.get::<Option<Vec<u8>>, _>("content") else {
                    let mut marker = common;
                    marker["deleted"] = json!(true);
                    marker["note"] = json!(row.get::<Option<String>, _>("note"));
                    return Ok(marker);
                };
                let text = self.unseal(&sealed)?;
                let mut entry = common;
                entry["revision"] = json!(row.get::<i64, _>("revision"));
                entry["via"] = json!(row.get::<String, _>("via"));
                entry["preview"] = json!(preview(text.as_str().unwrap_or("")));
                Ok(entry)
            })
            .collect()
    }

    /// The full text of version `seq` of `slot`, if kept.
    pub async fn prompt_version_text(&self, slot: &str, seq: i64) -> Result<Option<String>> {
        Self::validate_prompt_slot_name(slot)?;
        let sealed: Option<Option<Vec<u8>>> = sqlx::query_scalar(
            "SELECT content FROM agent_prompt_versions WHERE agent_id=? AND slot_name=? AND seq=?",
        )
        .bind(&self.agent_id)
        .bind(slot)
        .bind(seq)
        .fetch_optional(&self.agent_pool)
        .await?;
        let Some(Some(sealed)) = sealed else {
            return Ok(None);
        };
        let text = self.unseal(&sealed)?;
        Ok(Some(
            text.as_str()
                .ok_or_else(|| anyhow!("Invalid encrypted prompt version"))?
                .to_owned(),
        ))
    }

    /// Removes every kept text of `slot` and leaves one marker saying who removed how many.
    /// Refused for a locked slot. The current text is untouched.
    pub async fn delete_prompt_versions(&self, slot: &str, author: &str, now: i64) -> Result<u64> {
        Self::validate_prompt_slot_name(slot)?;
        let mut tx = self.agent_pool.begin().await?;
        sqlx::query("UPDATE agent_prompts SET revision=revision WHERE 0")
            .execute(&mut *tx)
            .await?;
        let locked: Option<i64> =
            sqlx::query_scalar("SELECT lock FROM agent_prompts WHERE agent_id=? AND slot_name=?")
                .bind(&self.agent_id)
                .bind(slot)
                .fetch_optional(&mut *tx)
                .await?;
        if locked.is_some_and(|lock| lock != 0) {
            return Err(anyhow!("Prompt slot is locked"));
        }
        let removed = sqlx::query(
            "DELETE FROM agent_prompt_versions WHERE agent_id=? AND slot_name=? AND content IS NOT NULL",
        )
        .bind(&self.agent_id)
        .bind(slot)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        sqlx::query(
            "INSERT INTO agent_prompt_versions(agent_id,slot_name,revision,content,author,via,saved_at,note)
             VALUES(?,?,0,NULL,?,'page',?,?)",
        )
        .bind(&self.agent_id)
        .bind(slot)
        .bind(author)
        .bind(now)
        .bind(format!("History deleted: {removed} versions"))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn preview_is_the_first_non_empty_line_cut_to_120() {
        assert_eq!(super::preview("\n\n  Be kind.\nSecond"), "Be kind.");
        assert_eq!(super::preview(&"x".repeat(200)).len(), 120);
    }
}
