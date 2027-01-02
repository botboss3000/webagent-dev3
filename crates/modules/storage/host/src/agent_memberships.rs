//! Bounded one-way copy: agent membership authority lives with agent configuration.
use crate::StorageStore;
use anyhow::{anyhow, Result};
use serde_json::json;
use sqlx::Row;
impl StorageStore {
    pub async fn import_agent_memberships(&self) -> Result<()> {
        sqlx::query("CREATE TABLE IF NOT EXISTS agent_memberships(user_id TEXT NOT NULL,agent_id TEXT NOT NULL,value BLOB NOT NULL,PRIMARY KEY(user_id,agent_id))")
            .execute(&self.agent_pool).await?;
        let marker = format!("agent:{}:membership_storage_v1", self.agent_id);
        let done: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(&marker)
            .fetch_optional(&self.agent_pool)
            .await?;
        if done.is_some() {
            return Ok(());
        }
        let mut tx = self.agent_pool.begin().await?;
        sqlx::query("UPDATE agents SET revision=revision WHERE id=?")
            .bind(&self.agent_id)
            .execute(&mut *tx)
            .await?;
        let migrated: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(&marker)
            .fetch_optional(&mut *tx)
            .await?;
        if migrated.is_some() {
            tx.commit().await?;
            return Ok(());
        }
        let exists: Option<String> =
            sqlx::query_scalar("SELECT id FROM agent_directory WHERE id=?")
                .bind(&self.agent_id)
                .fetch_optional(&self.app_pool)
                .await?;
        if exists.is_none() {
            tx.commit().await?;
            return Ok(());
        }
        let rows = sqlx::query(
            "SELECT user_id,value FROM agent_memberships WHERE agent_id=? ORDER BY user_id",
        )
        .bind(&self.agent_id)
        .fetch_all(&self.app_pool)
        .await?;
        for row in rows {
            let user: String = row.get("user_id");
            let value = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
            if value["user_id"] != user || value["agent_id"] != self.agent_id {
                return Err(anyhow!("Invalid legacy membership identity"));
            }
            sqlx::query("INSERT INTO agent_memberships(user_id,agent_id,value) VALUES(?,?,?)")
                .bind(user)
                .bind(&self.agent_id)
                .bind(self.seal_agent(&value)?)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(marker)
            .bind(self.seal_agent(&json!({"version":1}))?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
}

impl StorageStore {
    /// See `forget_guest_entry` of the access repository.
    pub async fn forget_guest_entry(&self, user: &str, agent: &str) -> Result<bool> {
        let scoped = self.for_agent(agent).await?;
        scoped
            .access_repository()
            .forget_guest_entry(user, agent)
            .await
    }
    pub async fn record_agent_visit(&self, user: &str, agent: &str) -> Result<()> {
        let scoped = self.for_agent(agent).await?;
        let Some(value) = scoped
            .access_repository()
            .resolved_membership(user, agent)
            .await?
        else {
            return Ok(());
        };
        if value["origin"] != "app_login" && value["origin"] != "visitor" {
            return Ok(());
        }
        sqlx::query(
            "INSERT OR IGNORE INTO agent_memberships(user_id,agent_id,value) VALUES(?,?,?)",
        )
        .bind(user)
        .bind(agent)
        .bind(scoped.seal_agent(&value)?)
        .execute(&scoped.agent_pool)
        .await?;
        Ok(())
    }
}
