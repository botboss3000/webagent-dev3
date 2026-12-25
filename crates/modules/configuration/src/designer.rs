//! The app's Designer agent (`config/system/designer.json`, docs/designer-agent.md): the agent the Chat designer's
//! Ask tab talks to. Empty means none: the Ask tab is hidden and the designer routes answer as absent.
use anyhow::{ensure, Result};
use serde_json::Value;

/// The live setting file, relative to the code root.
pub const LIVE: &str = "config/system/designer.json";
const MAX_BYTES: u64 = 4 * 1024;

/// Reject anything but `{"agent_id": "<id>" | ""}` (plus `_instructions`).
pub fn validate(value: &Value) -> Result<()> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("Configuration must be an object"))?;
    ensure!(
        object
            .keys()
            .all(|key| key == "_instructions" || key == "agent_id"),
        "Unknown designer setting"
    );
    let id = object
        .get("agent_id")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("agent_id must be an agent id string"))?;
    ensure!(
        id.is_empty() || crate::build_audit::valid_agent_id(id),
        "agent_id is not a valid agent id"
    );
    Ok(())
}

/// The assigned Designer agent read live, or `None` when unassigned or unreadable.
#[must_use]
pub fn assigned() -> Option<String> {
    crate::live::parsed(LIVE, MAX_BYTES, |bytes| {
        let value: Value = serde_json::from_slice(bytes)?;
        validate(&value)?;
        Ok(value["agent_id"].as_str().unwrap_or_default().to_owned())
    })
    .ok()
    .filter(|id| !id.is_empty())
}

/// Whether `agent` is the assigned Designer agent (an unassigned setting matches nothing).
#[must_use]
pub fn is_designer(agent: &str) -> bool {
    assigned().is_some_and(|id| id == agent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_an_agent_id_or_empty_and_nothing_else() {
        validate(&json!({"agent_id": ""})).unwrap();
        validate(&json!({"_instructions": "x", "agent_id": "agent-1a2b"})).unwrap();
        assert!(validate(&json!({"agent_id": "Designer"})).is_err());
        assert!(validate(&json!({"agent_id": null})).is_err());
        assert!(validate(&json!({})).is_err());
        assert!(validate(&json!({"agent_id": "", "model": "x"})).is_err());
        assert!(validate(&json!([])).is_err());
    }
}
