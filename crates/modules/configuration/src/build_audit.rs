//! Auditor assignments for the build audit pipeline (`config/system/build-audit.json`).
use anyhow::{bail, ensure, Result};
use serde_json::Value;

/// The auditor roles; each holds an agent id or an empty string when unassigned.
pub const ROLES: [&str; 2] = ["prebuild", "docs"];

/// Roles that hold no release, each optional; empty or absent starts none: the agent the app starts for Broker Steward
/// runs, the report-only auditor, whose verdicts are recorded and never acted on, and `auditor`, the agent the Builds
/// page remembers for the Build Auditor. Nothing runs from `auditor`. `postbuild` and `second` are retired
/// stages: ignored, not refused, because a Builds page that is still open keeps saving them as "".
pub const OPTIONAL_ROLES: [&str; 5] = ["steward", "report", "auditor", "postbuild", "second"];

/// The model a newly created docs auditor agent starts on, and its reasoning effort.
pub const DOCS_AUDITOR_MODEL: (&str, &str) = ("Haiku 5.5", "low");

/// Reject unknown keys, non-string roles and ids that cannot name an agent.
pub fn validate(value: &Value) -> Result<()> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("Configuration must be an object"))?;
    for key in object.keys() {
        let role = key.as_str();
        if role != "_instructions" && !ROLES.contains(&role) && !OPTIONAL_ROLES.contains(&role) {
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
    for role in OPTIONAL_ROLES {
        ensure!(
            object.get(role).is_none_or(|id| id
                .as_str()
                .is_some_and(|id| id.is_empty() || valid_agent_id(id))),
            "{role} is not a valid agent id"
        );
    }
    Ok(())
}

/// Whether a non-empty string is an agent id: lowercase ASCII letters, digits, `_` and `-`, at most 64 bytes.
pub(crate) fn valid_agent_id(value: &str) -> bool {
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
    fn the_optional_roles_must_name_an_agent_when_present() {
        for role in OPTIONAL_ROLES {
            let with = |agent: Value| {
                let mut value = json!({"prebuild": "", "postbuild": "", "second": "", "docs": ""});
                value[role] = agent;
                validate(&value)
            };
            with(json!("")).unwrap();
            with(json!("agent-5641eb")).unwrap();
            assert!(with(json!("Broker Steward")).is_err());
            assert!(with(json!(null)).is_err());
        }
    }

    #[test]
    fn accepts_the_choices_of_the_builds_page() {
        let agent = "agent-5641eb";
        for (prebuild, report, auditor) in [
            ("", "", agent),
            ("", agent, agent),
            (agent, "", agent),
            ("", "", ""),
        ] {
            validate(&json!({
                "_instructions": "note", "prebuild": prebuild, "postbuild": "", "second": "",
                "docs": "", "steward": "", "report": report, "auditor": auditor
            }))
            .unwrap();
        }
    }

    #[test]
    fn the_retired_post_build_roles_are_accepted_missing_empty_or_filled() {
        validate(&json!({"prebuild": "", "docs": ""})).unwrap();
        validate(&json!({"prebuild": "", "docs": "", "postbuild": "", "second": ""})).unwrap();
        validate(&json!({"prebuild": "", "docs": "", "postbuild": "a-1", "second": "b-2"}))
            .unwrap();
        assert!(validate(&json!({"prebuild": "", "docs": "", "second": "../etc"})).is_err());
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
