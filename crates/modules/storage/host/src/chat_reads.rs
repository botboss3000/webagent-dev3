//! Read paths over a conversation: model context, chat snapshots and pages, run summaries, events and issues.
use crate::StorageStore;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::Row;
use webagent_storage::docs;

impl StorageStore {
    /// Reconstruct canonical checkpoint plus eligible interactions under the context invalidation gate.
    pub async fn context(&self, sid: &str) -> Result<Vec<Value>> {
        // Checkpoint writers hold the exclusive side of this gate through commit
        // and cache invalidation, so a reader never combines two checkpoints.
        let _guard = self.context_gate.read().await;
        let session = self
            .get(&format!("session:{sid}"))
            .await?
            .ok_or_else(|| anyhow!("Session not found"))?;
        let through = session["checkpoint_through"].as_i64().unwrap_or(0);
        // A rewind may retain the same compaction cursor. Each process must reject its previous history cache.
        let history_revision = session["history_revision"].as_u64().unwrap_or(0);
        let cached = self.context_cache.lock().unwrap().get(
            &self.context_cache_key(sid),
            through,
            history_revision,
        );
        let (mut input, mut cursor) = match cached {
            Some(cached) => cached,
            None => {
                let record = self.get(&webagent_storage::checkpoint::key(sid)).await?;
                (
                    webagent_storage::checkpoint::input(&session, record.as_ref()),
                    through,
                )
            }
        };
        let rows = sqlx::query(
            // Compaction call/result rows are activity only, never model context.
            "SELECT seq,run_id,step,item FROM interactions WHERE session_id=? AND seq>? AND step NOT LIKE 'compaction:%' AND step NOT LIKE 'retry:%' AND step NOT LIKE 'preload:%' AND step NOT LIKE 'closing:%' AND step NOT LIKE 'usage:%' AND step NOT LIKE 'approval:%' ORDER BY seq",
        )
        .bind(sid)
        .bind(cursor)
        .fetch_all(&self.pool)
        .await?;
        for row in rows {
            cursor = row.get::<i64, _>("seq");
            if row.get::<String, _>("step") == "user" {
                let rid: String = row.get("run_id");
                if self
                    .get(&format!("message_meta:{rid}"))
                    .await?
                    .is_some_and(|meta| meta["context_eligible"] == false || meta["queued"] == true)
                {
                    continue;
                }
            }
            input.push(self.unseal(&row.get::<Vec<u8>, _>("item"))?);
        }
        self.context_cache.lock().unwrap().insert(
            self.context_cache_key(sid),
            through,
            history_revision,
            cursor,
            input.clone(),
        );
        Ok(input)
    }

    /// Read public messages and their maximum sequence from one consistent user transaction.
    pub async fn chat_snapshot(&self, sid: &str) -> Result<(Vec<Value>, i64)> {
        let mut tx = self.pool.begin().await?;
        let cursor = sqlx::query_scalar::<_, i64>(
            "SELECT COALESCE(MAX(seq),0) FROM chat WHERE session_id=?",
        )
        .bind(sid)
        .fetch_one(&mut *tx)
        .await?;
        let rows = sqlx::query("SELECT seq,id,run_id,role,content,created_at FROM chat WHERE session_id=? AND seq<=? ORDER BY seq")
            .bind(sid).bind(cursor).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        Ok((self.chat_rows(&rows)?, cursor))
    }

    /// Messages after `since`, plus the newest `recent` whatever their sequence, for a client
    /// that already holds the rest; only those rows are decrypted.
    pub async fn chat_snapshot_since(
        &self,
        sid: &str,
        since: i64,
        recent: i64,
    ) -> Result<(Vec<Value>, i64)> {
        let mut tx = self.pool.begin().await?;
        let cursor = sqlx::query_scalar::<_, i64>(
            "SELECT COALESCE(MAX(seq),0) FROM chat WHERE session_id=?",
        )
        .bind(sid)
        .fetch_one(&mut *tx)
        .await?;
        let rows = sqlx::query(
            "SELECT seq,id,run_id,role,content,created_at FROM chat WHERE session_id=? AND seq<=? \
             AND (seq>? OR seq>=COALESCE((SELECT seq FROM chat WHERE session_id=? ORDER BY seq DESC \
             LIMIT 1 OFFSET ?),0)) ORDER BY seq",
        )
        .bind(sid)
        .bind(cursor)
        .bind(since)
        .bind(sid)
        .bind(recent.max(1) - 1)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok((self.chat_rows(&rows)?, cursor))
    }

    /// The newest `limit` public messages below `before`, oldest first, and the chat's lowest
    /// sequence (0 when it has none), from one consistent transaction: an older page for a
    /// reader that holds the newer part. Only those rows are decrypted.
    pub async fn chat_snapshot_before(
        &self,
        sid: &str,
        before: i64,
        limit: i64,
    ) -> Result<(Vec<Value>, i64)> {
        let mut tx = self.pool.begin().await?;
        let first = sqlx::query_scalar::<_, i64>(
            "SELECT COALESCE(MIN(seq),0) FROM chat WHERE session_id=?",
        )
        .bind(sid)
        .fetch_one(&mut *tx)
        .await?;
        let mut rows = sqlx::query(
            "SELECT seq,id,run_id,role,content,created_at FROM chat WHERE session_id=? AND seq<? \
             ORDER BY seq DESC LIMIT ?",
        )
        .bind(sid)
        .bind(before)
        .bind(limit.max(1))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        rows.reverse();
        Ok((self.chat_rows(&rows)?, first))
    }

    /// The chat's lowest public message sequence from `earliest` on, 0 when it has none there.
    pub async fn chat_first_seq(&self, sid: &str, earliest: i64) -> Result<i64> {
        Ok(sqlx::query_scalar::<_, i64>(
            "SELECT COALESCE(MIN(seq),0) FROM chat WHERE session_id=? AND seq>=?",
        )
        .bind(sid)
        .bind(earliest)
        .fetch_one(&self.pool)
        .await?)
    }

    /// The first user message each of `runs` has in the chat; a run without one is left out.
    pub async fn first_message_seqs(
        &self,
        sid: &str,
        runs: &[&str],
    ) -> Result<std::collections::HashMap<String, i64>> {
        Ok(sqlx::query_as::<_, (String, i64)>(
            "SELECT run_id,MIN(seq) FROM chat WHERE session_id=? AND role='user' \
             AND run_id IN (SELECT value FROM json_each(?)) GROUP BY run_id",
        )
        .bind(sid)
        .bind(json!(runs).to_string())
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .collect())
    }

    /// Whether the chat has the message `id` at `earliest` or later.
    pub async fn chat_has_message_from(&self, sid: &str, id: &str, earliest: i64) -> Result<bool> {
        Ok(sqlx::query_scalar::<_, i64>(
            "SELECT 1 FROM chat WHERE id=? AND session_id=? AND seq>=?",
        )
        .bind(id)
        .bind(sid)
        .bind(earliest)
        .fetch_optional(&self.pool)
        .await?
        .is_some())
    }

    pub fn chat_rows(&self, rows: &[sqlx::sqlite::SqliteRow]) -> Result<Vec<Value>> {
        rows.iter()
            .map(|row| {
                Ok(json!({
                    "seq":row.get::<i64,_>("seq"),"id":row.get::<String,_>("id"),
                    "run_id":row.get::<String,_>("run_id"),"role":row.get::<String,_>("role"),
                    "content":self.unseal(&row.get::<Vec<u8>,_>("content"))?,
                    "created_at":row.get::<i64,_>("created_at")
                }))
            })
            .collect()
    }

    /// Read bounded identity and public-chat counts without exposing private recovery input.
    pub async fn session_summary(&self, sid: &str) -> Result<Value> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query("SELECT value FROM docs WHERE key=?")
            .bind(format!("session:{sid}"))
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| anyhow!("Session not found"))?;
        let counts = sqlx::query(
            "SELECT COUNT(*) AS total, COALESCE(MAX(seq),0) AS cursor FROM chat WHERE session_id=?",
        )
        .bind(sid)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        let session = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        Ok(json!({
            "id": sid,
            "title": session["title"],
            "created_at": session["created_at"],
            "chat_count": counts.get::<i64, _>("total"),
            "chat_cursor": counts.get::<i64, _>("cursor"),
        }))
    }

    /// Page a known session public messages with validated bounds and a stable sequence cursor.
    pub async fn chat_page(&self, sid: &str, after_seq: i64, limit: i64) -> Result<Value> {
        if after_seq < 0 || !(1..=50).contains(&limit) {
            return Err(anyhow!("Invalid chat page bounds"));
        }
        if self.get(&format!("session:{sid}")).await?.is_none() {
            return Err(anyhow!("Session not found"));
        }
        let rows = sqlx::query(
            "SELECT seq,id,run_id,role,content,created_at FROM chat WHERE session_id=? AND seq>? ORDER BY seq LIMIT ?",
        )
        .bind(sid).bind(after_seq).bind(limit + 1)
        .fetch_all(&self.pool).await?;
        let has_more = rows.len() > limit as usize;
        let mut messages = Vec::with_capacity(rows.len().min(limit as usize));
        let mut next_seq = after_seq;
        for row in rows.into_iter().take(limit as usize) {
            next_seq = row.get::<i64, _>("seq");
            messages.push(json!({
                "seq": next_seq,
                "id": row.get::<String, _>("id"),
                "run_id": row.get::<String, _>("run_id"),
                "role": row.get::<String, _>("role"),
                "content": self.unseal(&row.get::<Vec<u8>, _>("content"))?,
                "created_at": row.get::<i64, _>("created_at"),
            }));
        }
        Ok(json!({"messages": messages, "next_seq": next_seq, "has_more": has_more}))
    }

    /// Project bounded recent run status for one session without pending arguments or provider state.
    pub async fn run_summaries(&self, sid: &str, limit: i64) -> Result<Vec<Value>> {
        if !(1..=50).contains(&limit) {
            return Err(anyhow!("Invalid run summary limit"));
        }
        if self.get(&format!("session:{sid}")).await?.is_none() {
            return Err(anyhow!("Session not found"));
        }
        let rows = sqlx::query(
            "SELECT r.id,r.status,r.updated_at,d.value FROM run_index r JOIN docs d ON d.key='run_view:'||r.id WHERE r.session_id=? ORDER BY r.updated_at DESC,r.id DESC LIMIT ?",
        )
        .bind(sid).bind(limit).fetch_all(&self.pool).await?;
        rows.iter()
            .map(|row| {
                let view = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
                Ok(json!({
                    "id": row.get::<String, _>("id"),
                    // A parked run's index status hides its real one from busy checks.
                    "status": if row.get::<String, _>("status") == "parked" { view["status"].clone() } else { json!(row.get::<String, _>("status")) },
                    "error": view["error"],
                    "uncertain": view["uncertain"],
                    "turns": view["turns"],
                    "updated_at": row.get::<i64, _>("updated_at"),
                }))
            })
            .collect()
    }

    /// Read the next bounded public-chat delta after a caller sequence cursor.
    pub async fn chat_events(&self, sid: &str, after: i64) -> Result<Vec<Value>> {
        let rows = sqlx::query("SELECT seq,id,run_id,role,content,created_at FROM chat WHERE session_id=? AND seq>? ORDER BY seq LIMIT 200")
            .bind(sid).bind(after).fetch_all(&self.pool).await?;
        rows.iter()
            .map(|row| {
                Ok(json!({
                    "seq":row.get::<i64,_>("seq"),"id":row.get::<String,_>("id"),
                    "run_id":row.get::<String,_>("run_id"),"role":row.get::<String,_>("role"),
                    "content":self.unseal(&row.get::<Vec<u8>,_>("content"))?,
                    "created_at":row.get::<i64,_>("created_at")
                }))
            })
            .collect()
    }

    /// The whole shared review log, or one account's part of it: what an administrator
    /// reviews. Same shape as a session's issues view, so a caller needs one reader.
    pub async fn issues_all(
        &self,
        user: Option<&str>,
        since: i64,
        include_resolved: bool,
    ) -> Result<Value> {
        let views = self.review_issue_views(None, user, since, 2000).await?;
        let mut view = webagent_engine::runtime::health::aggregate(&views);
        view["notes"] = json!(self.review_notes(None, user).await.unwrap_or_default());
        view["agent_issues"] = json!(self.agent_issues(None, user).await.unwrap_or_default());
        self.annotate_resolutions(&mut view, None, user, include_resolved)
            .await?;
        Ok(view)
    }

    /// Append an encoded event to the application or user plane selected by session identity.
    pub async fn event(&self, sid: &str, kind: &str, payload: &Value) -> Result<()> {
        let destination = if sid.is_empty() {
            &self.app_pool
        } else {
            &self.pool
        };
        docs::append_event(
            destination,
            sid,
            kind,
            &self.encode_for_pool(destination, payload)?,
        )
        .await
    }

    #[cfg(any(test, feature = "test-support"))]
    /// Read a bounded authenticated session-event delta after a sequence cursor.
    pub async fn events(&self, sid: &str, after: i64) -> Result<Vec<Value>> {
        docs::session_events(&self.pool, sid, after)
            .await?
            .into_iter()
            .map(|(seq, kind, payload)| {
                Ok(json!({"seq":seq,"kind":kind,"payload":self.unseal(&payload)?}))
            })
            .collect()
    }
}

impl StorageStore {
    /// One decoded document read inside a transaction, or `None`.
    pub async fn history_doc(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        key: &str,
    ) -> Result<Option<Value>> {
        sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(key)
            .fetch_optional(&mut **tx)
            .await?
            .map(|raw| self.unseal(&raw))
            .transpose()
    }
}
