//! One-time session migrations each account plane runs when it is first opened (metadata
//! version, archived status), and an agent's shared-chat policy. They need only the storage codec,
//! so `StorageStore::for_user` runs them.
use crate::StorageStore;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::Row;
use webagent_chat::session::{with_session_metadata, MIGRATION_KEY};
use webagent_chat::shared::SharedChatPolicy;

/// An agent's shared-chat policy from its own record (default when unset).
pub async fn shared_chat_policy(store: &StorageStore, agent: &str) -> Result<SharedChatPolicy> {
    let scoped = store.for_agent(agent).await?;
    let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
        .bind(agent)
        .fetch_one(&scoped.agent_pool)
        .await?;
    let value = scoped.unseal(&raw)?;
    if value["shared_chat"].is_null() {
        Ok(SharedChatPolicy::default())
    } else {
        Ok(serde_json::from_value(value["shared_chat"].clone())?)
    }
}

impl StorageStore {
    /// Transactional, retry-safe backfill on first use of each user database.
    /// The SQLite write reservation precedes all reads, fencing other processes.
    /// A failure rolls back documents and marker together. No chat/event rows,
    /// agent binding, run state, or checkpoint sequences are modified.
    pub async fn migrate_session_metadata(&self) -> Result<()> {
        if let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(MIGRATION_KEY)
            .fetch_optional(&self.pool)
            .await?
        {
            if self.unseal(&raw)?["version"] != 1 {
                return Err(anyhow!("Unsupported session metadata migration"));
            }
            return Ok(());
        }
        let _guard = self.context_gate.write().await;
        let mut tx = self.pool.begin().await?;
        // Even when no marker exists this statement reserves the SQLite writer.
        sqlx::query("UPDATE docs SET key=key WHERE key=?")
            .bind(MIGRATION_KEY)
            .execute(&mut *tx)
            .await?;
        if let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(MIGRATION_KEY)
            .fetch_optional(&mut *tx)
            .await?
        {
            if self.unseal(&raw)?["version"] != 1 {
                return Err(anyhow!("Unsupported session metadata migration"));
            }
            tx.commit().await?;
            return Ok(());
        }
        let mut after = String::new();
        loop {
            let rows = sqlx::query("SELECT key,value FROM docs WHERE key>? AND key>='session:' AND key<'session;' ORDER BY key LIMIT 128")
                .bind(&after).fetch_all(&mut *tx).await?;
            if rows.is_empty() {
                break;
            }
            for row in rows {
                let key: String = row.get("key");
                let session = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
                let activity = sqlx::query_scalar::<_, Option<i64>>(
                    "SELECT MAX(created_at) FROM chat WHERE session_id=?",
                )
                .bind(key.strip_prefix("session:").unwrap())
                .fetch_one(&mut *tx)
                .await?;
                let upgraded = with_session_metadata(&session, activity)?;
                if upgraded != session {
                    sqlx::query("UPDATE docs SET value=? WHERE key=?")
                        .bind(self.encode_user_record(&upgraded)?)
                        .bind(&key)
                        .execute(&mut *tx)
                        .await?;
                }
                after = key;
            }
        }
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(MIGRATION_KEY)
            .bind(self.encode_user_record(&json!({"version":1}))?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// One-time rename of the former recycling-bin status, its timestamp and lifecycle events.
    pub async fn migrate_archived_status(&self) -> Result<()> {
        const KEY: &str = "migration:session_archived_status";
        let marker = "SELECT 1 FROM docs WHERE key=?";
        if sqlx::query(marker)
            .bind(KEY)
            .fetch_optional(&self.pool)
            .await?
            .is_some()
        {
            return Ok(());
        }
        let _guard = self.context_gate.write().await;
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE docs SET key=key WHERE key=?")
            .bind(KEY)
            .execute(&mut *tx)
            .await?;
        if sqlx::query(marker)
            .bind(KEY)
            .fetch_optional(&mut *tx)
            .await?
            .is_some()
        {
            return Ok(());
        }
        let rows =
            sqlx::query("SELECT key,value FROM docs WHERE key>='session:' AND key<'session;'")
                .fetch_all(&mut *tx)
                .await?;
        for row in rows {
            let mut session = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
            let Some(map) = session.as_object_mut() else {
                continue;
            };
            let legacy = map.get("status").is_some_and(|status| status == "recycled");
            let at = map.remove("recycled_at");
            if !legacy && at.is_none() {
                continue;
            }
            map.insert("archived_at".into(), at.unwrap_or(Value::Null));
            if legacy {
                map.insert("status".into(), json!("archived"));
            }
            sqlx::query("UPDATE docs SET value=? WHERE key=?")
                .bind(self.encode_user_record(&session)?)
                .bind(row.get::<String, _>("key"))
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("UPDATE events SET kind=CASE kind WHEN 'session_recycled' THEN 'session_archived' ELSE 'session_unarchived' END WHERE kind IN ('session_recycled','session_restored')")
            .execute(&mut *tx).await?;
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(KEY)
            .bind(self.encode_user_record(&json!({"version":1}))?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
}
