//! Outside-agent access: the switches of one capability level and the app-wide settings
//! (docs/outside-agents.md). Everything is off until someone switches it on, and a section that
//! cannot be read counts as off. Nothing reads these yet; the later releases of that plan do.
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The ways in that one capability level has open for an outside agent. Every level has its own
/// choice: neither the level above it nor the ladder order changes it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OutsideAccess {
    /// A2A: the outside agent asks this agent.
    pub a2a: bool,
    /// MCP: the outside agent asks this agent.
    pub mcp_agent: bool,
    /// MCP: the outside agent uses this agent's tools itself.
    pub mcp_tools: bool,
}

impl OutsideAccess {
    /// No way in. Such a level is saved without the field, as before it existed.
    #[must_use]
    pub fn is_off(&self) -> bool {
        *self == Self::default()
    }
}

/// The access policy's `outside_agents` section. `Default` holds the starting numbers, off.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// The app-wide switch; a level's switches count only while it is on.
    pub enabled: bool,
    /// Open connections one person may have.
    pub connections_per_person: u32,
    /// Messages and direct tool calls per connection.
    pub calls_per_minute: u32,
    /// Requests of any kind per connection.
    pub requests_per_minute: u32,
    /// Client registrations and client document fetches, all callers together.
    pub setups_per_minute: u32,
    /// New outside visitors per agent; the owner's plan and the agent's own cap still apply.
    pub visitors_per_agent_per_day: u32,
    /// Unfinished direct tool calls per connection.
    pub max_open_calls: u32,
    /// How long a call waits for its result before it answers "still working".
    pub answer_wait_seconds: u32,
    /// How long a repeated writing call gets the stored result instead of a second run.
    pub resend_seconds: u32,
    /// Direct calls no further apart than this count as one message...
    pub burst_gap_minutes: u32,
    /// ...for at most this long...
    pub burst_max_minutes: u32,
    /// ...and at most this many calls where neither the level nor the plan limits steps.
    pub burst_max_calls: u32,
    /// Longest result handed over at once, in characters; a longer one comes in parts.
    pub result_max_chars: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            connections_per_person: 20,
            calls_per_minute: 60,
            requests_per_minute: 120,
            setups_per_minute: 60,
            visitors_per_agent_per_day: 50,
            max_open_calls: 10,
            answer_wait_seconds: 45,
            resend_seconds: 60,
            burst_gap_minutes: 10,
            burst_max_minutes: 60,
            burst_max_calls: 100,
            result_max_chars: 45_000,
        }
    }
}

impl Settings {
    /// The section as checked before the policy is saved; a missing one is off.
    pub fn from_policy(policy: &Value) -> Result<Self> {
        let Some(section) = policy.get("outside_agents") else {
            return Ok(Self::default());
        };
        if !section.is_object() {
            bail!("Invalid outside_agents policy: expected an object");
        }
        let settings: Self = serde_json::from_value(section.clone())
            .map_err(|error| anyhow!("Invalid outside_agents policy: {error}"))?;
        for (name, value, max) in [
            (
                "connections_per_person",
                settings.connections_per_person,
                1000,
            ),
            ("calls_per_minute", settings.calls_per_minute, 10_000),
            ("requests_per_minute", settings.requests_per_minute, 10_000),
            ("setups_per_minute", settings.setups_per_minute, 10_000),
            (
                "visitors_per_agent_per_day",
                settings.visitors_per_agent_per_day,
                100_000,
            ),
            ("max_open_calls", settings.max_open_calls, 100),
            // Clients give up on a request after 60 seconds.
            ("answer_wait_seconds", settings.answer_wait_seconds, 55),
            ("resend_seconds", settings.resend_seconds, 3600),
            ("burst_gap_minutes", settings.burst_gap_minutes, 60),
            ("burst_max_minutes", settings.burst_max_minutes, 1440),
            ("burst_max_calls", settings.burst_max_calls, 1000),
            ("result_max_chars", settings.result_max_chars, 1_000_000),
        ] {
            if value == 0 || value > max {
                bail!("Invalid outside_agents policy: {name} must be 1 to {max}");
            }
        }
        Ok(settings)
    }

    /// The section for a request: one that cannot be read is off, never a guess.
    #[must_use]
    pub fn live(policy: &Value) -> Self {
        Self::from_policy(policy).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_missing_or_broken_section_is_off() {
        assert!(!Settings::default().enabled);
        assert_eq!(
            Settings::from_policy(&json!({})).unwrap(),
            Settings::default()
        );
        for section in [
            json!(null),
            json!(true),
            json!({"enabled":"yes"}),
            json!({"enabled":true,"unknown":1}),
            json!({"enabled":true,"calls_per_minute":0}),
            json!({"enabled":true,"answer_wait_seconds":56}),
            json!({"enabled":true,"max_open_calls":-1}),
        ] {
            let policy = json!({"registration":"open","outside_agents":section});
            assert!(Settings::from_policy(&policy).is_err(), "{section}");
            assert!(!Settings::live(&policy).enabled, "{section}");
            // Such a policy is refused when it is saved.
            assert!(
                crate::configuration::validate_configuration(&policy).is_err(),
                "{section}"
            );
        }
    }

    #[test]
    fn a_saved_section_keeps_the_starting_numbers_it_does_not_name() {
        let policy = json!({"registration":"open",
            "outside_agents":{"enabled":true,"calls_per_minute":5}});
        crate::configuration::validate_configuration(&policy).unwrap();
        let settings = Settings::live(&policy);
        assert!(settings.enabled);
        assert_eq!(settings.calls_per_minute, 5);
        assert_eq!(settings.requests_per_minute, 120);
    }
}
