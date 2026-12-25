//! The app's Designer agent (`config/system/designer.json`, docs/designer-agent.md): the agent the Chat designer's
//! Ask tab talks to. Empty means none: the Ask tab is hidden and the designer routes answer as absent.
use anyhow::{ensure, Result};
use serde_json::Value;

/// The live setting file, relative to the code root.
pub const LIVE: &str = "config/system/designer.json";
const MAX_BYTES: u64 = 4 * 1024;

/// Paid pictures one member may ask the Designer for, as `(setting, when not set)`: per rolling 24 hours and
/// 7 days. 0 turns them off.
const PICTURE_LIMITS: [(&str, u32); 2] = [
    ("member_pictures_per_day", 3),
    ("member_pictures_per_week", 9),
];
const MAX_PICTURES: u64 = 1_000;

/// Reject anything but `{"agent_id": "<id>" | ""}` with the optional picture limits (plus `_instructions`).
pub fn validate(value: &Value) -> Result<()> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("Configuration must be an object"))?;
    ensure!(
        object.keys().all(|key| key == "_instructions"
            || key == "agent_id"
            || PICTURE_LIMITS.iter().any(|(name, _)| key == name)),
        "Unknown designer setting"
    );
    for (name, _) in PICTURE_LIMITS {
        ensure!(
            object
                .get(name)
                .is_none_or(|n| n.as_u64().is_some_and(|n| n <= MAX_PICTURES)),
            "{name} must be a whole number from 0 to {MAX_PICTURES}"
        );
    }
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

/// The setting file read live; an error when it is missing or not valid.
fn live() -> Result<Value> {
    crate::live::parsed(LIVE, MAX_BYTES, |bytes| {
        let value: Value = serde_json::from_slice(bytes)?;
        validate(&value)?;
        Ok(value)
    })
}

/// The assigned Designer agent read live, or `None` when unassigned or unreadable.
#[must_use]
pub fn assigned() -> Option<String> {
    let value = live().ok()?;
    let id = value["agent_id"].as_str().unwrap_or_default();
    (!id.is_empty()).then(|| id.to_owned())
}

/// Paid pictures one member may ask for per 24 hours and per 7 days, read live; never unlimited.
#[must_use]
pub fn member_pictures() -> [u32; 2] {
    picture_limits(&live().unwrap_or_default())
}

fn picture_limits(value: &Value) -> [u32; 2] {
    PICTURE_LIMITS.map(|(name, default)| {
        value[name]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(default)
    })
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
    fn picture_limits_default_to_three_and_nine_and_stay_bounded() {
        assert_eq!(picture_limits(&Value::Null), [3, 9]);
        let own =
            json!({"agent_id": "", "member_pictures_per_day": 0, "member_pictures_per_week": 20});
        validate(&own).unwrap();
        assert_eq!(picture_limits(&own), [0, 20]);
        for wrong in [json!(-1), json!(1001), json!("3"), json!(null), json!(1.5)] {
            assert!(
                validate(&json!({"agent_id": "", "member_pictures_per_day": wrong})).is_err(),
                "{wrong}"
            );
        }
    }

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
