//! The app's Designer (`config/system/designer.json`, docs/designer-agent.md): the built-in agent
//! [`AGENT`] the Chat designer's Ask tab talks to, switched on by `enabled`. Off means none: the Ask tab
//! is hidden and the designer routes answer as absent. `audience` says who may use it while on:
//! [`Audience::Administrators`] (the default, and the answer to anything missing or unknown) or
//! [`Audience::Everyone`].
use anyhow::{ensure, Result};
use serde_json::Value;

/// The built-in Designer agent's id: created at startup, never listed, opened or managed directly.
pub const AGENT: &str = "shared_designer";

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

/// Reject anything but `{"enabled": bool}` with the optional picture limits (plus `_instructions`).
/// The retired `agent_id` is accepted and ignored for one release, so an old file still reads.
pub fn validate(value: &Value) -> Result<()> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("Configuration must be an object"))?;
    ensure!(
        object.keys().all(|key| key == "_instructions"
            || key == "enabled"
            || key == "agent_id"
            || key == "audience"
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
    ensure!(
        object.get("enabled").is_none_or(Value::is_boolean),
        "enabled must be true or false"
    );
    ensure!(
        object
            .get("audience")
            .is_none_or(|a| matches!(a.as_str(), Some("administrators" | "everyone"))),
        "audience must be \"administrators\" or \"everyone\""
    );
    ensure!(
        object.get("agent_id").is_none_or(Value::is_string),
        "agent_id is retired; remove it"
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

std::thread_local! {
    /// A test's own switch for this thread ([`switched_for_test`]); never set by the app.
    static TEST_SWITCH: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// A test's own audience for this thread ([`audience_for_test`]); never set by the app.
    static TEST_AUDIENCE: std::cell::Cell<Option<Audience>> = const { std::cell::Cell::new(None) };
}

/// Who may use the Designer while it is on (`audience` in the setting file).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    /// Only administrator accounts (never guests, test accounts or test-persona sign-ins).
    Administrators,
    /// Every person who manages an agent, at the Designer's Member level.
    Everyone,
}

impl Audience {
    /// The audience a setting file gives: anything but `"everyone"` (missing, unknown) is
    /// administrators, never everyone.
    #[must_use]
    pub fn of(value: &Value) -> Self {
        if value["audience"] == "everyone" {
            Self::Everyone
        } else {
            Self::Administrators
        }
    }
}

/// For tests only: the audience as seen on this thread until the guard drops (see
/// [`switched_for_test`]).
#[doc(hidden)]
#[must_use]
pub fn audience_for_test(audience: Audience) -> impl Drop {
    struct Restore(Option<Audience>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_AUDIENCE.with(|cell| cell.set(self.0));
        }
    }
    Restore(TEST_AUDIENCE.with(|cell| cell.replace(Some(audience))))
}

/// Who may use the Designer, read live; administrators when the file is missing or unreadable.
#[must_use]
pub fn audience() -> Audience {
    if let Some(audience) = TEST_AUDIENCE.with(std::cell::Cell::get) {
        return audience;
    }
    live().map_or(Audience::Administrators, |value| Audience::of(&value))
}

/// For tests only: the switch as seen on this thread until the guard drops, so a test on a
/// current-thread runtime can turn the Designer on without the shared live file.
#[doc(hidden)]
#[must_use]
pub fn switched_for_test(enabled: bool) -> impl Drop {
    struct Restore(Option<bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_SWITCH.with(|cell| cell.set(self.0));
        }
    }
    Restore(TEST_SWITCH.with(|cell| cell.replace(Some(enabled))))
}

/// The Designer agent when the Designer is switched on, read live; `None` when off or unreadable.
#[must_use]
pub fn assigned() -> Option<String> {
    if let Some(enabled) = TEST_SWITCH.with(std::cell::Cell::get) {
        return enabled.then(|| AGENT.to_owned());
    }
    let value = live().ok()?;
    (value["enabled"] == true).then(|| AGENT.to_owned())
}

/// Whether the Designer is switched on now, read live.
#[must_use]
pub fn enabled() -> bool {
    assigned().is_some()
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
    fn accepts_the_switch_and_an_old_agent_id_and_nothing_else() {
        validate(&json!({})).unwrap();
        validate(&json!({"enabled": false})).unwrap();
        validate(&json!({"_instructions": "x", "enabled": true})).unwrap();
        // An old file still reads; its agent id is ignored.
        validate(&json!({"agent_id": "agent-1a2b"})).unwrap();
        validate(&json!({"agent_id": ""})).unwrap();
        assert!(validate(&json!({"enabled": "yes"})).is_err());
        assert!(validate(&json!({"agent_id": null})).is_err());
        assert!(validate(&json!({"enabled": true, "model": "x"})).is_err());
        assert!(validate(&json!([])).is_err());
    }

    #[test]
    fn audience_is_administrators_unless_it_says_everyone() {
        validate(&json!({"audience": "administrators"})).unwrap();
        validate(&json!({"audience": "everyone"})).unwrap();
        for wrong in [json!("members"), json!(""), json!(null), json!(true)] {
            assert!(validate(&json!({"audience": wrong})).is_err(), "{wrong}");
        }
        assert_eq!(Audience::of(&Value::Null), Audience::Administrators);
        assert_eq!(Audience::of(&json!({})), Audience::Administrators);
        assert_eq!(
            Audience::of(&json!({"audience": "members"})),
            Audience::Administrators
        );
        assert_eq!(
            Audience::of(&json!({"audience": "administrators"})),
            Audience::Administrators
        );
        assert_eq!(
            Audience::of(&json!({"audience": "everyone"})),
            Audience::Everyone
        );
    }
}
