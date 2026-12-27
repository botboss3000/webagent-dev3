//! Per-agent prompt slots: bounds, row decoding and reads (receipted writes stay with the root).
use crate::StorageStore;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row};

pub const PROMPT_SLOT_NAME_MAX: usize = 128;
pub const PROMPT_SLOT_CONTENT_MAX: usize = 16 * 1024;
pub const PROMPT_SLOT_COUNT_MAX: usize = 32;
pub const PROMPT_SLOT_TOTAL_MAX: usize = 64 * 1024;

impl StorageStore {
    /// Reject ambiguous, reserved or oversized prompt-slot identities before agent-table access.
    pub fn validate_prompt_slot_name(name: &str) -> Result<()> {
        if name.is_empty()
            || name.len() > PROMPT_SLOT_NAME_MAX
            || name.trim() != name
            || name.chars().any(char::is_control)
            || name == "__skills__"
            || name == crate::agent_profile::PROFILE_SLOT
        {
            return Err(anyhow!("Invalid prompt slot name"));
        }
        Ok(())
    }

    /// Decrypt one agent prompt row into the public slot shape, rejecting nontext content.
    pub fn prompt_slot_from_row(&self, row: &SqliteRow) -> Result<Value> {
        let content = self.unseal(&row.get::<Vec<u8>, _>("content"))?;
        let content = content
            .as_str()
            .ok_or_else(|| anyhow!("Invalid encrypted prompt slot content"))?;
        Ok(json!({
            "slot_name": row.get::<String, _>("slot_name"),
            "order_index": row.get::<i64, _>("order_index"),
            "lock": row.get::<i64, _>("locked") != 0,
            "merge_mode": row.get::<String, _>("merge_mode"),
            "content": content,
            "revision": row.get::<i64, _>("revision"),
            "updated_at": row.get::<i64, _>("updated_at")
        }))
    }

    /// Read ordered prompt slots for the bound agent using the canonical agent-table path.
    pub async fn list_prompt_slots(&self) -> Result<Vec<Value>> {
        self.list_agent_prompt_slots(&self.agent_id).await
    }

    /// Read one bound agent ordered prompt snapshot and enforce count and total-content limits.
    pub async fn list_agent_prompt_slots(&self, agent_id: &str) -> Result<Vec<Value>> {
        if agent_id != self.agent_id {
            return Err(anyhow!("Agent view mismatch"));
        }
        let rows = sqlx::query(
            "SELECT slot_name,order_index,lock AS locked,merge_mode,content,revision,updated_at
             FROM agent_prompts WHERE agent_id=? ORDER BY order_index,slot_name",
        )
        .bind(agent_id)
        .fetch_all(&self.agent_pool)
        .await?;
        if rows.len() > PROMPT_SLOT_COUNT_MAX {
            return Err(anyhow!("Prompt slot count exceeds limit"));
        }
        let mut total = 0usize;
        let mut slots = Vec::with_capacity(rows.len());
        for row in &rows {
            let slot = self.prompt_slot_from_row(row)?;
            let length = slot["content"].as_str().unwrap().len();
            if length > PROMPT_SLOT_CONTENT_MAX {
                return Err(anyhow!("Prompt slot content exceeds limit"));
            }
            total = total
                .checked_add(length)
                .ok_or_else(|| anyhow!("Prompt slot content total exceeds limit"))?;
            if total > PROMPT_SLOT_TOTAL_MAX {
                return Err(anyhow!("Prompt slot content total exceeds limit"));
            }
            slots.push(slot);
        }
        Ok(slots)
    }

    /// Cheap aggregate over the same prompt rows the composition reads, without
    /// decrypting or sizing any content. It is the prompt-slot part of the
    /// composition revision stamp polled by the abilities overview.
    pub async fn prompt_slot_stamp(&self) -> Result<(i64, i64, i64)> {
        let row = sqlx::query(
            "SELECT COUNT(*) AS slots, COALESCE(MAX(updated_at),0) AS updated,
                    COALESCE(SUM(revision),0) AS revisions
             FROM agent_prompts WHERE agent_id=?",
        )
        .bind(&self.agent_id)
        .fetch_one(&self.agent_pool)
        .await?;
        Ok((row.get("slots"), row.get("updated"), row.get("revisions")))
    }

    /// Read an optional named prompt slot only inside the bound agent authority.
    pub async fn get_prompt_slot(&self, name: &str) -> Result<Option<Value>> {
        Self::validate_prompt_slot_name(name)?;
        let row = sqlx::query(
            "SELECT slot_name,order_index,lock AS locked,merge_mode,content,revision,updated_at
             FROM agent_prompts WHERE agent_id=? AND slot_name=?",
        )
        .bind(&self.agent_id)
        .bind(name)
        .fetch_optional(&self.agent_pool)
        .await?;
        row.as_ref()
            .map(|row| self.prompt_slot_from_row(row))
            .transpose()
    }
}
