//! The agents the app makes itself. They stay: none can be archived, deleted or registered again.

/// The agent that judges releases (docs/build-audit.md).
pub const BUILD_AUDITOR: &str = "build_auditor";
/// The agent that clears what the build broker could not (docs/broker-steward.md).
pub const BROKER_STEWARD: &str = "broker_steward";

/// Whether `agent` is one the app makes itself.
#[must_use]
pub fn is(agent: &str) -> bool {
    agent == "shared_default" || agent == crate::designer::AGENT || fixed_name(agent).is_some()
}

/// The name of a build agent, which nobody can change: sessions, chats and pages call it by that name.
#[must_use]
pub fn fixed_name(agent: &str) -> Option<&'static str> {
    match agent {
        BUILD_AUDITOR => Some("Build Auditor"),
        BROKER_STEWARD => Some("Broker Steward"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_apps_own_agents_are_known_and_only_the_build_agents_keep_their_name() {
        for agent in [
            "shared_default",
            crate::designer::AGENT,
            BUILD_AUDITOR,
            BROKER_STEWARD,
        ] {
            assert!(is(agent), "{agent}");
            assert!(crate::build_audit::valid_agent_id(agent), "{agent}");
        }
        assert!(!is("agent-0123456789abcdef0123456789abcdef"));
        assert_eq!(fixed_name(BUILD_AUDITOR), Some("Build Auditor"));
        assert_eq!(fixed_name("shared_default"), None);
        assert_eq!(fixed_name(crate::designer::AGENT), None);
    }
}
