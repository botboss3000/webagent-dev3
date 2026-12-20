//! One-time rename of saved exposure modes: visible → loaded, discoverable → on_request.
//! Rewriting only old values makes it idempotent; parsers read only the new names.
use crate::StorageStore;
use anyhow::Result;
use serde_json::{json, Value};

/// Rename one saved mode value; true when it changed.
fn rename(value: &mut Value) -> bool {
    let new = match value.as_str() {
        Some("visible") => "loaded",
        Some("discoverable") => "on_request",
        _ => return false,
    };
    *value = json!(new);
    true
}

fn rename_map(map: &mut Value) -> bool {
    let mut changed = false;
    for value in map.as_object_mut().into_iter().flat_map(|m| m.values_mut()) {
        changed |= rename(value);
    }
    changed
}

/// Rename the mode maps and capability-level exposures held in agent metadata.
pub fn rename_agent_modes(metadata: &mut Value) -> bool {
    let mut changed = false;
    for key in ["ability_modes", "skill_modes", "tool_modes"] {
        changed |= rename_map(&mut metadata[key]);
    }
    if let Some(levels) = metadata
        .get_mut("capability_levels")
        .and_then(|levels| levels.get_mut("levels"))
        .and_then(Value::as_object_mut)
    {
        for level in levels.values_mut() {
            for key in ["ability_exposure", "tool_exposure", "skill_exposure"] {
                if let Some(map) = level.get_mut(key) {
                    changed |= rename_map(map);
                }
            }
        }
    }
    changed
}

impl StorageStore {
    /// Rewrite this agent's saved modes to the current names in place.
    pub async fn migrate_mode_names(&self) -> Result<()> {
        use webagent_access::storage::RecordCodec;
        let mut tx = self.agent_pool.begin().await?;
        let blob: Option<Vec<u8>> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
            .bind(&self.agent_id)
            .fetch_optional(&mut *tx)
            .await?;
        let Some(blob) = blob else {
            return Ok(());
        };
        let mut metadata = RecordCodec::unseal_agent_for(&self.core, &self.agent_id, &blob)?;
        if rename_agent_modes(&mut metadata) {
            sqlx::query("UPDATE agents SET metadata=? WHERE id=?")
                .bind(RecordCodec::seal_agent_for(
                    &self.core,
                    &self.agent_id,
                    &metadata,
                )?)
                .bind(&self.agent_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}
