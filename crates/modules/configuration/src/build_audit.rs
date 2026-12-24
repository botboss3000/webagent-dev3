//! Auditor assignments for the build audit pipeline (`config/system/build-audit.json`).
use anyhow::{bail, ensure, Result};
use serde_json::Value;

/// The auditor roles; each holds an agent id or an empty string when unassigned.
pub const ROLES: [&str; 4] = ["prebuild", "postbuild", "second", "docs"];

/// The agent the app starts for Broker Steward runs; optional, and empty or absent starts none.
pub const STEWARD_ROLE: &str = "steward";

/// The model a newly created docs auditor agent starts on, and its reasoning effort.
pub const DOCS_AUDITOR_MODEL: (&str, &str) = ("Haiku 5.5", "low");

/// Reject unknown keys, non-string roles and ids that cannot name an agent.
pub fn validate(value: &Value) -> Result<()> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("Configuration must be an object"))?;
    for key in object.keys() {
        if key != "_instructions" && key != STEWARD_ROLE && !ROLES.contains(&key.as_str()) {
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
    if let Some(steward) = object.get(STEWARD_ROLE) {
        ensure!(
            steward
                .as_str()
                .is_some_and(|id| id.is_empty() || valid_agent_id(id)),
            "{STEWARD_ROLE} is not a valid agent id"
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
        validate(&json!({"prebuild": "", "postbuild": "", "second": "", "docs": ""})).unwrap();
        validate(&json!({
            "_instructions": "note",
            "prebuild": "reviewer",
            "postbuild": "a-1_b",
            "second": "",
            "docs": "docs-auditor"
        }))
        .unwrap();
    }

    #[test]
    fn the_steward_role_is_optional_and_must_name_an_agent() {
        let with = |steward: Value| {
            validate(
                &json!({"prebuild": "", "postbuild": "", "second": "", "docs": "", "steward": steward}),
            )
        };
        with(json!("")).unwrap();
        with(json!("agent-5641eb")).unwrap();
        assert!(with(json!("Broker Steward")).is_err());
        assert!(with(json!(null)).is_err());
    }

    #[test]
    fn rejects_the_removed_stage_switches() {
        let on = json!({"prebuild": true, "postbuild": true, "second": true, "docs": true});
        assert!(validate(
            &json!({"prebuild": "", "postbuild": "", "second": "", "docs": "", "enabled": on})
        )
        .is_err());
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
        assert!(
            validate(&json!({"prebuild": 7, "postbuild": "", "second": "", "docs": ""})).is_err()
        );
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
