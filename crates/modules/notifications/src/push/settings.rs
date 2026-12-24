//! The live push settings (`config/notifications/push.json`): who may turn notifications on
//! and receive them. Like every live file, an edit that does not validate is refused and the
//! last good version stays in use (after a restart, the copy shipped with the release); `off`
//! is used only when no version was ever readable.
use anyhow::{bail, Result};
use serde_json::Value;

/// Live push settings, relative to the checkout.
pub const LIVE: &str = "config/notifications/push.json";
const MAX_BYTES: u64 = 16 * 1024;

/// Who may turn notifications on and receive them. Guests never may.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    /// Nobody: nothing is sent and the Manage account section is hidden; devices are kept.
    Off,
    /// Administrators only (while the feature is tried out).
    Administrators,
    /// Every signed-in member.
    Everyone,
}

impl Audience {
    /// Whether a member (never a guest) with or without administrator power is included.
    #[must_use]
    pub fn admits(self, administrator: bool) -> bool {
        match self {
            Self::Off => false,
            Self::Administrators => administrator,
            Self::Everyone => true,
        }
    }
}

/// Shortest and longest run, in seconds, that a `finished` notification may wait for.
const FINISHED_AFTER: std::ops::RangeInclusive<u64> = 10..=3600;
/// The run length after which `finished` is sent when the file does not say.
const FINISHED_AFTER_DEFAULT: u64 = 60;

/// The parsed live settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub audience: Audience,
    /// Runs longer than this many seconds send `finished` (used from release 3).
    pub finished_after_seconds: u64,
}

impl Default for Settings {
    /// Nobody, as when no version of the file was ever readable.
    fn default() -> Self {
        Self {
            audience: Audience::Off,
            finished_after_seconds: FINISHED_AFTER_DEFAULT,
        }
    }
}

impl Settings {
    /// Parse and check a settings file; unknown keys and values are refused.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let value: Value = serde_json::from_slice(bytes)?;
        let Some(map) = value.as_object() else {
            bail!("Push settings must be an object");
        };
        if let Some(unknown) = map.keys().find(|key| {
            !matches!(
                key.as_str(),
                "audience" | "finished_after_seconds" | "_instructions"
            )
        }) {
            bail!("Unknown push setting {unknown}");
        }
        let audience = match map.get("audience").and_then(Value::as_str) {
            Some("off") => Audience::Off,
            Some("administrators") => Audience::Administrators,
            Some("everyone") => Audience::Everyone,
            _ => bail!("audience must be off, administrators or everyone"),
        };
        let finished_after_seconds = match map.get("finished_after_seconds") {
            None => FINISHED_AFTER_DEFAULT,
            Some(value) => value
                .as_u64()
                .filter(|seconds| FINISHED_AFTER.contains(seconds))
                .ok_or_else(|| {
                    anyhow::anyhow!("finished_after_seconds must be a whole number from 10 to 3600")
                })?,
        };
        Ok(Self {
            audience,
            finished_after_seconds,
        })
    }

    /// The live settings (the last good version when the file stops validating); `off` when
    /// they were never readable.
    #[must_use]
    pub fn live() -> Self {
        webagent_configuration::live::parsed(LIVE, MAX_BYTES, Self::parse).unwrap_or_default()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn audience_parses_and_refuses_anything_else() {
        let parse = |text: &str| Settings::parse(text.as_bytes());
        assert_eq!(
            parse(r#"{"audience":"off"}"#).unwrap().audience,
            Audience::Off
        );
        assert_eq!(
            parse(r#"{"_instructions":"x","audience":"administrators"}"#)
                .unwrap()
                .audience,
            Audience::Administrators
        );
        assert_eq!(
            parse(r#"{"audience":"everyone"}"#).unwrap().audience,
            Audience::Everyone
        );
        for bad in [
            r#"{"audience":"guests"}"#,
            r#"{"audience":true}"#,
            r#"{}"#,
            r#"{"audience":"off","extra":1}"#,
            "[]",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_finished_length_has_a_default_and_bounds() {
        let parse = |text: &str| Settings::parse(text.as_bytes());
        assert_eq!(
            parse(r#"{"audience":"off"}"#)
                .unwrap()
                .finished_after_seconds,
            60
        );
        for (seconds, expected) in [(10, true), (3600, true), (9, false), (3601, false)] {
            let text = format!(r#"{{"audience":"off","finished_after_seconds":{seconds}}}"#);
            assert_eq!(parse(&text).is_ok(), expected, "{seconds}");
        }
        assert!(parse(r#"{"audience":"off","finished_after_seconds":"60"}"#).is_err());
        assert_eq!(Settings::default().audience, Audience::Off);
    }

    #[test]
    fn audience_admits_administrators_or_everyone_only_when_on() {
        assert!(!Audience::Off.admits(true));
        assert!(Audience::Administrators.admits(true));
        assert!(!Audience::Administrators.admits(false));
        assert!(Audience::Everyone.admits(false));
    }

    /// Only that it parses: the file is live and edited in place, so its value is checked
    /// where it is set, never by a test that every later release would run. The file is compiled
    /// into this test, so a build whose source lacks `config/notifications/push.json` fails here.
    #[test]
    fn the_shipped_file_parses() {
        let shipped = include_bytes!("../../../../../config/notifications/push.json");
        assert!(Settings::parse(shipped).is_ok());
    }
}
