//! Retire provider reasoning after its source prefix has been compacted.
//! The compaction transaction publishes a hash-only job; this worker removes
//! private copies in one later user-store transaction without blocking model calls.
use crate::StorageStore;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::HashMap;
use webagent_storage::recovery::recovery_item_digest;

pub fn hashes(source: &[Value]) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for item in source {
        if webagent_context_contracts::context_compaction::has_reasoning(item) {
            found.push(recovery_item_digest(item)?);
        }
    }
    let mut hashes = found;
    hashes.sort();
    Ok(hashes)
}

fn redacted(item: &Value) -> Value {
    webagent_context_contracts::context_compaction::without_reasoning(item)
        .unwrap_or_else(|| json!({"type":"reasoning_redacted"}))
}

fn reduction(before: &Value, after: &Value) -> Result<u64> {
    Ok(serde_json::to_vec(before)?
        .len()
        .saturating_sub(serde_json::to_vec(after)?.len()) as u64)
}

impl StorageStore {
    /// Aggregate only content-free counters for authenticated diagnostics.
    pub async fn reasoning_cleanup_total(&self, sid: &str) -> Result<u64> {
        let rows = sqlx::query(
            "SELECT payload FROM events WHERE session_id=? AND kind='reasoning_cleanup_completed'",
        )
        .bind(sid)
        .fetch_all(&self.pool)
        .await?;
        let mut total = 0u64;
        for row in rows {
            let payload = self.unseal(&row.get::<Vec<u8>, _>("payload"))?;
            let bytes = payload["logical_bytes_removed"]
                .as_u64()
                .ok_or_else(|| anyhow!("Invalid reasoning cleanup metric"))?;
            total = total
                .checked_add(bytes)
                .ok_or_else(|| anyhow!("Reasoning cleanup metric overflow"))?;
        }
        Ok(total)
    }

    /// Process one durable job. A failure rolls back all edits and leaves the
    /// marker for restart recovery; no model-visible checkpoint is touched.
    pub async fn cleanup_one_reasoning(&self) -> Result<bool> {
        let Some(row) = sqlx::query(
            "SELECT segment_id,session_id,payload FROM reasoning_cleanup ORDER BY rowid LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?
        else {
            return Ok(false);
        };
        let segment_id: String = row.get("segment_id");
        let sid: String = row.get("session_id");
        let job = self.unseal(&row.get::<Vec<u8>, _>("payload"))?;
        if job["segment_id"] != segment_id || job["session_id"] != sid {
            return Err(anyhow!("Reasoning cleanup identity conflict"));
        }
        let listed = job["hashes"]
            .as_array()
            .ok_or_else(|| anyhow!("Invalid reasoning cleanup hashes"))?;
        if listed.len() > 4096 {
            return Err(anyhow!("Reasoning cleanup hash limit exceeded"));
        }
        let mut hashes = HashMap::<String, usize>::new();
        for value in listed {
            let hash = value
                .as_str()
                .ok_or_else(|| anyhow!("Invalid reasoning cleanup hash"))?;
            if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(anyhow!("Invalid reasoning cleanup hash"));
            }
            *hashes.entry(hash.to_owned()).or_default() += 1;
        }
        // Read-then-write: take the write lock first, so a concurrent writer makes this wait
        // (busy_timeout) instead of failing with 'database is locked'.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let segment_raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(format!("compaction_segment:{sid}:{segment_id}"))
            .fetch_one(&mut *tx)
            .await?;
        let segment = self.unseal(&segment_raw)?;
        if segment["schema_version"] != 2
            || segment["session_id"] != sid
            || segment["segment_id"] != segment_id
            || segment["original_source_digest"] != job["source_digest"]
            || segment["source_digest"] != webagent_configuration::digest(&segment["source"])
        {
            return Err(anyhow!("Reasoning cleanup segment provenance conflict"));
        }
        // A single loop worker owns jobs. Recheck the marker under the write
        // transaction so a stale worker cannot retire another job's content.
        let current: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT payload FROM reasoning_cleanup WHERE segment_id=? AND session_id=?",
        )
        .bind(&segment_id)
        .bind(&sid)
        .fetch_optional(&mut *tx)
        .await?;
        if current.as_deref() != Some(row.get::<Vec<u8>, _>("payload").as_slice()) {
            return Err(anyhow!("Reasoning cleanup job changed"));
        }
        let mut interaction_items = 0u64;
        let mut interaction_bytes = 0u64;
        let mut cursor = 0i64;
        loop {
            let interactions=sqlx::query("SELECT seq,item FROM interactions WHERE session_id=? AND seq>? ORDER BY seq LIMIT 128")
                .bind(&sid).bind(cursor).fetch_all(&mut *tx).await?;
            if interactions.is_empty() {
                break;
            }
            for row in interactions {
                cursor = row.get::<i64, _>("seq");
                let old = self.unseal(&row.get::<Vec<u8>, _>("item"))?;
                if !webagent_context_contracts::context_compaction::has_reasoning(&old) {
                    continue;
                }
                let digest = recovery_item_digest(&old)?;
                let Some(remaining) = hashes.get_mut(&digest) else {
                    continue;
                };
                if *remaining == 0 {
                    continue;
                }
                let clean = redacted(&old);
                interaction_bytes += reduction(&old, &clean)?;
                sqlx::query("UPDATE interactions SET item=? WHERE seq=? AND session_id=?")
                    .bind(self.encode_user_record(&clean)?)
                    .bind(cursor)
                    .bind(&sid)
                    .execute(&mut *tx)
                    .await?;
                *remaining -= 1;
                interaction_items += 1;
            }
        }
        // Finished runs keep no input copy, so the history rows are the only copies left.
        let segment_saved = job["segment_bytes_avoided"].as_u64().unwrap_or(0);
        let event_saved = job["event_bytes_avoided"].as_u64().unwrap_or(0);
        let report = json!({"segment_id":segment_id,"interaction_items":interaction_items,
            "interaction_bytes_removed":interaction_bytes,"segment_bytes_avoided":segment_saved,
            "event_bytes_avoided":event_saved,
            "logical_bytes_removed":interaction_bytes+segment_saved+event_saved});
        sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES(?,?,?)")
            .bind(&sid)
            .bind("reasoning_cleanup_completed")
            .bind(self.encode_user_record(&report)?)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM reasoning_cleanup WHERE segment_id=? AND session_id=?")
            .bind(&segment_id)
            .bind(&sid)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }
}
