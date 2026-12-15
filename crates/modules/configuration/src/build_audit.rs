//! Auditor assignments for the build audit pipeline (`config/system/build-audit.json`).
use anyhow::{bail, ensure, Result};
use serde_json::Value;

/// The auditor roles; each holds an agent id or an empty string when unassigned.
pub const ROLES: [&str; 3] = ["prebuild", "postbuild", "second"];

/// Reject unknown keys, non-string roles and ids that cannot name an agent.
pub fn validate(value: &Value) -> Result<()> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("Configuration must be an object"))?;
    for key in object.keys() {
        if key != "_instructions" && !ROLES.contains(&key.as_str()) {
            bail!("Unknown build-audit setting {key}");
        }
    }
    for role in ROLES {
        let id = object
            .get(role)
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("{role} must be an agent id string"))?;
        ensure!(
            id.is_empty() || valid_agent_id(id),
            "{role} is not a valid agent id"
        );
    }
    Ok(())
}

/// Whether a non-empty string is an agent id: lowercase ASCII letters, digits, `_` and `-`, at most 64 bytes.
fn valid_agent_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_unassigned_roles_and_real_agent_ids() {
        validate(&json!({"prebuild": "", "postbuild": "", "second": ""})).unwrap();
        validate(&json!({
            "_instructions": "note",
            "prebuild": "reviewer",
            "postbuild": "a-1_b",
            "second": ""
        }))
        .unwrap();
    }

    #[test]
    fn rejects_unknown_roles_missing_roles_and_bad_ids() {
        assert!(validate(&json!({"prebuild": "", "postbuild": ""})).is_err());
        assert!(
            validate(&json!({"prebuild": "", "postbuild": "", "second": "", "third": ""})).is_err()
        );
        assert!(validate(&json!({"prebuild": 7, "postbuild": "", "second": ""})).is_err());
        assert!(
            validate(&json!({"prebuild": "Reviewer One", "postbuild": "", "second": ""})).is_err()
        );
        assert!(validate(&json!({"prebuild": "", "postbuild": "", "second": "../etc"})).is_err());
        assert!(validate(&json!([])).is_err());
    }
}
