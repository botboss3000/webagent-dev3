//! Chat publication helpers on the storage handle: private interactions with their activity
//! anchors, public chat rows, working and live bubbles. Each runs inside the caller's
//! transaction; the Engine's chat-effects port on the root `Store` calls them.
use crate::StorageStore;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};

/// True when two chat texts share at least `threshold` of their distinct words (Jaccard), so a
/// final reply that lightly rewords or extends a kept closing message counts as a repeat. A
/// threshold of 0 or less turns the check off. Mirrors `nearDuplicate` in web/chat/transcript/live-slot.js.
pub fn near_duplicate(kept: &Value, reply: &Value, threshold: f64) -> bool {
    let words = |text: &Value| -> std::collections::HashSet<String> {
        text.as_str()
            .unwrap_or_default()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let (kept, reply) = (words(kept), words(reply));
    let union = kept.union(&reply).count();
    threshold > 0.0
        && union > 0
        && kept.intersection(&reply).count() as f64 >= threshold * union as f64
}

impl StorageStore {
    /// Insert a private context item once and bind its public activity anchor in the caller transaction.
    pub async fn insert_interaction(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        run_id: &str,
        step: &str,
        item: &Value,
    ) -> Result<()> {
        let inserted = sqlx::query("INSERT OR IGNORE INTO interactions(session_id,run_id,step,item,created_at) VALUES(?,?,?,?,strftime('%s','now'))")
            .bind(sid).bind(run_id).bind(step).bind(self.encode_user_record(item)?)
            .execute(&mut **tx).await?.rows_affected();
        if inserted == 0 {
            return Ok(());
        }
        // ACTIVITY-BOUNDARY: immutable public anchor, atomic with the private item.
        // Never infer same-second promotion ordering from timestamps.
        sqlx::query("INSERT OR IGNORE INTO activity_boundaries(interaction_seq,boundary_item_id) SELECT i.seq,c.id FROM interactions i JOIN chat c ON c.seq=(SELECT MAX(seq) FROM chat WHERE session_id=?) WHERE i.run_id=? AND i.step=?")
            .bind(sid).bind(run_id).bind(step).execute(&mut **tx).await?;
        Ok(())
    }
    /// Publish one user/final assistant bubble and its context boundary, activity and notification atomically.
    pub fn insert_chat<'a, 'tx>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'tx, sqlx::Sqlite>,
        sid: &'a str,
        run_id: &'a str,
        role: &'a str,
        content: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a + use<'a, 'tx> {
        webagent_boundary::future(self.insert_chat_body(tx, sid, run_id, role, content))
    }
    pub async fn insert_chat_body(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        run_id: &str,
        role: &str,
        content: &Value,
    ) -> Result<()> {
        let id = format!("{role}:{run_id}");
        if role == "assistant" {
            // A kept closing message the final reply repeats (nearly) word for word shows once.
            let newest = sqlx::query_as::<_, (String, Vec<u8>)>(
                "SELECT id,content FROM chat WHERE session_id=? AND role!='notice' ORDER BY seq DESC LIMIT 1",
            )
            .bind(sid)
            .fetch_optional(&mut **tx)
            .await?;
            if let Some((kept, raw)) = newest {
                if kept.starts_with(&format!("working:{run_id}:"))
                    && kept.contains(":kept:")
                    && near_duplicate(
                        &self.unseal(&raw)?,
                        content,
                        webagent_engine::gates::repeat_similarity(),
                    )
                {
                    self.remove_chat_row(tx, sid, &kept).await?;
                }
            }
        }
        let terminal = if role == "assistant" {
            Some(run_id)
        } else {
            None
        };
        let inserted = sqlx::query("INSERT OR IGNORE INTO chat(id,session_id,run_id,role,content,created_at,terminal_run_id) VALUES(?,?,?,?,?,strftime('%s','now'),?)")
            .bind(&id).bind(sid).bind(run_id).bind(role)
            .bind(self.encode_user_record(content)?).bind(terminal).execute(&mut **tx).await?;
        if inserted.rows_affected() > 0 {
            sqlx::query("INSERT INTO chat_context_boundaries(message_id,through_seq) SELECT ?,COALESCE(MAX(seq),0) FROM interactions WHERE session_id=?")
                .bind(&id).bind(sid).execute(&mut **tx).await?;
            webagent_chat::session::touch_session_activity(self, tx, sid).await?;
            if role == "user" {
                self.stage_notification(
                    tx,
                    &format!("message:{run_id}"),
                    "message.received",
                    sid,
                    Some(run_id),
                    None,
                )
                .await?;
            }
        }
        Ok(())
    }
    /// Publish a bounded nonterminal bubble once; reject reuse of its stable ID with different text.
    pub async fn insert_working_message(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        rid: &str,
        message_id: &str,
        text: &str,
    ) -> Result<()> {
        // Working rows have no terminal_run_id. Their stable IDs make a
        // recovered model response or private control safe to replay.
        if !message_id.starts_with(&format!("working:{rid}:"))
            || message_id.len() > 256
            || text.trim().is_empty()
            || text.len() > 16384
        {
            return Err(anyhow!("Invalid working message"));
        }
        let existing = sqlx::query_scalar::<_, Vec<u8>>("SELECT content FROM chat WHERE id=?")
            .bind(message_id)
            .fetch_optional(&mut **tx)
            .await?;
        if let Some(raw) = existing {
            if self.unseal(&raw)? != json!(text) {
                return Err(anyhow!("Working message ID conflicts with existing text"));
            }
        } else {
            sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at,terminal_run_id) VALUES(?,?,?,?,?,strftime('%s','now'),NULL)")
                .bind(message_id).bind(sid).bind(rid).bind("assistant")
                .bind(self.encode_user_record(&json!(text))?).execute(&mut **tx).await?;
            sqlx::query("INSERT INTO chat_context_boundaries(message_id,through_seq) SELECT ?,COALESCE(MAX(seq),0) FROM interactions WHERE session_id=?")
                .bind(message_id).bind(sid).execute(&mut **tx).await?;
            webagent_chat::session::touch_session_activity(self, tx, sid).await?;
        }
        Ok(())
    }
    /// Delete a run's open live message: its `live:<run>:` row while it is still the newest
    /// non-notice chat row. A later user or published message closes the slot, so the row
    /// it froze stays in the transcript.
    pub async fn drop_live_message(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        rid: &str,
    ) -> Result<()> {
        let newest = sqlx::query_scalar::<_, String>(
            "SELECT id FROM chat WHERE session_id=? AND role!='notice' ORDER BY seq DESC LIMIT 1",
        )
        .bind(sid)
        .fetch_optional(&mut **tx)
        .await?;
        if let Some(id) = newest.filter(|id| id.starts_with(&format!("live:{rid}:"))) {
            self.remove_chat_row(tx, sid, &id).await?;
        }
        Ok(())
    }
    /// Delete a public row; activity anchored to it moves to the row before it, so its group
    /// still shows above whatever follows. With no earlier row it falls back to the run.
    pub async fn remove_chat_row(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        id: &str,
    ) -> Result<()> {
        let previous = sqlx::query_scalar::<_, String>(
            "SELECT id FROM chat WHERE session_id=? AND seq<(SELECT seq FROM chat WHERE id=?) ORDER BY seq DESC LIMIT 1",
        )
        .bind(sid)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;
        match previous {
            Some(previous) => {
                sqlx::query(
                    "UPDATE activity_boundaries SET boundary_item_id=? WHERE boundary_item_id=?",
                )
                .bind(previous)
                .bind(id)
                .execute(&mut **tx)
                .await?;
            }
            None => {
                sqlx::query("DELETE FROM activity_boundaries WHERE boundary_item_id=?")
                    .bind(id)
                    .execute(&mut **tx)
                    .await?;
            }
        }
        // Moved anchors and shown messages change group counts: stored summaries rebuild lazily.
        for table in ["activity_summaries", "activity_summary_marks"] {
            sqlx::query(&format!("DELETE FROM {table} WHERE session_id=?"))
                .bind(sid)
                .execute(&mut **tx)
                .await?;
        }
        sqlx::query("DELETE FROM chat_context_boundaries WHERE message_id=?")
            .bind(id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("DELETE FROM chat WHERE id=?")
            .bind(id)
            .execute(&mut **tx)
            .await?;

        Ok(())
    }
    /// Publish the run's open live message: it becomes a working row that later messages,
    /// the terminal reply included, appear below instead of replacing. The new row id
    /// `working:<run>:<turn>:kept:echo:<ordinal>` still names its model step.
    pub async fn keep_live_message(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        rid: &str,
    ) -> Result<()> {
        let newest = sqlx::query_as::<_, (String, Vec<u8>)>(
            "SELECT id,content FROM chat WHERE session_id=? AND role!='notice' ORDER BY seq DESC LIMIT 1",
        )
        .bind(sid)
        .fetch_optional(&mut **tx)
        .await?;
        let Some((id, raw)) = newest else {
            return Ok(());
        };
        let Some(step) = id.strip_prefix(&format!("live:{rid}:")) else {
            return Ok(());
        };
        let Some((turn, ordinal)) = step.split_once(':') else {
            return Err(anyhow!("Invalid live message"));
        };
        let text = self.unseal(&raw)?;
        let text = text
            .as_str()
            .ok_or_else(|| anyhow!("Live message has no text"))?;
        self.drop_live_message(tx, sid, rid).await?;
        self.insert_working_message(
            tx,
            sid,
            rid,
            &format!("working:{rid}:{turn}:kept:echo:{ordinal}"),
            text,
        )
        .await
    }
    /// Show a run's latest unpublished message as a new row that replaces its open live
    /// message. A new sequence number lets streaming clients see the replacement.
    pub async fn replace_live_message(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        rid: &str,
        message_id: &str,
        text: &str,
    ) -> Result<()> {
        if !message_id.starts_with(&format!("live:{rid}:"))
            || message_id.len() > 256
            || text.trim().is_empty()
            || text.len() > 16384
        {
            return Err(anyhow!("Invalid live message"));
        }
        // A replayed model step finds its row already present (or already replaced).
        let seen = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM chat WHERE id=?")
            .bind(message_id)
            .fetch_one(&mut **tx)
            .await?;
        if seen > 0 {
            return Ok(());
        }
        self.drop_live_message(tx, sid, rid).await?;
        sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at,terminal_run_id) VALUES(?,?,?,'assistant',?,strftime('%s','now'),NULL)")
            .bind(message_id).bind(sid).bind(rid)
            .bind(self.encode_user_record(&json!(text))?).execute(&mut **tx).await?;
        sqlx::query("INSERT INTO chat_context_boundaries(message_id,through_seq) SELECT ?,COALESCE(MAX(seq),0) FROM interactions WHERE session_id=?")
            .bind(message_id).bind(sid).execute(&mut **tx).await?;
        webagent_chat::session::touch_session_activity(self, tx, sid).await?;
        Ok(())
    }
}
