//! Auditor assignments for the build audit pipeline (`config/system/build-audit.json`).
use anyhow::{bail, ensure, Result};
use serde_json::Value;

/// The auditor roles; each holds an agent id or an empty string when unassigned.
pub const ROLES: [&str; 4] = ["prebuild", "postbuild", "second", "docs"];

/// The model a newly created docs auditor agent starts on, and its reasoning effort.
pub const DOCS_AUDITOR_MODEL: (&str, &str) = ("Haiku 5.5", "low");

/// Reject unknown keys, non-string roles, ids that cannot name an agent, and an `enabled`
/// object that lacks a boolean on/off switch for each audit stage.
pub fn validate(value: &Value) -> Result<()> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("Configuration must be an object"))?;
    for key in object.keys() {
        if key != "_instructions" && key != "enabled" && !ROLES.contains(&key.as_str()) {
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
    let enabled = object
        .get("enabled")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow::anyhow!("enabled must be an object of stage switches"))?;
    for key in enabled.keys() {
        ensure!(ROLES.contains(&key.as_str()), "Unknown audit stage {key}");
    }
    for role in ROLES {
        ensure!(
            enabled.get(role).is_some_and(Value::is_boolean),
            "enabled.{role} must be true or false"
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

    fn on() -> Value {
        json!({"prebuild": true, "postbuild": true, "second": true, "docs": true})
    }

    #[test]
    fn accepts_unassigned_roles_and_real_agent_ids() {
        validate(&json!({"prebuild": "", "postbuild": "", "second": "", "docs": "", "enabled": on()})).unwrap();
        validate(&json!({
            "_instructions": "note",
            "prebuild": "reviewer",
            "postbuild": "a-1_b",
            "second": "",
            "docs": "docs-auditor",
            "enabled": {"prebuild": false, "postbuild": true, "second": false, "docs": true}
        }))
        .unwrap();
    }

    #[test]
    fn requires_one_boolean_switch_per_stage() {
        let base = |enabled: Value| json!({"prebuild": "", "postbuild": "", "second": "", "docs": "", "enabled": enabled});
        assert!(validate(&json!({"prebuild": "", "postbuild": "", "second": "", "docs": ""})).is_err());
        assert!(validate(&base(json!({"prebuild": true, "postbuild": true, "second": true}))).is_err());
        assert!(validate(&base(json!({"prebuild": "no", "postbuild": true, "second": true, "docs": true}))).is_err());
        assert!(validate(&base(json!({"prebuild": true, "postbuild": true, "second": true, "docs": true, "lint": true}))).is_err());
    }

    #[test]
    fn docs_auditor_defaults_to_haiku_at_low_effort() {
        assert_eq!(DOCS_AUDITOR_MODEL, ("Haiku 5.5", "low"));
        assert!(ROLES.contains(&"docs"));
    }

    #[test]
    fn rejects_unknown_roles_missing_roles_and_bad_ids() {
        assert!(validate(&json!({"prebuild": "", "postbuild": "", "second": ""})).is_err());
        assert!(validate(
            &json!({"prebuild": "", "postbuild": "", "second": "", "docs": "", "third": ""})
        )
        .is_err());
        assert!(validate(
            &json!({"prebuild": 7, "postbuild": "", "second": "", "docs": ""})
        )
        .is_err());
        assert!(validate(
            &json!({"prebuild": "Reviewer One", "postbuild": "", "second": "", "docs": ""})
        )
        .is_err());
        assert!(validate(
            &json!({"prebuild": "", "postbuild": "", "second": "", "docs": "../etc"})
        )
        .is_err());
        assert!(validate(&json!([])).is_err());
    }
}
