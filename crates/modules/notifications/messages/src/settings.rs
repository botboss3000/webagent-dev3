//! The live settings (`config/notifications/app-messages.json`). An edit that does not validate is
//! refused and the last good version stays in use.
use anyhow::{ensure, Result};
use serde::Deserialize;

const MAX_BYTES: u64 = 16 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Messages one user may write in 24 hours.
    pub user_messages_per_day: u32,
    /// Conversations one user may start in 24 hours; 0: users only answer.
    pub user_conversations_per_day: u32,
    /// Days a closed conversation is kept after its last change.
    pub keep_closed_days: u32,
    #[serde(default, rename = "_instructions")]
    pub(crate) _instructions: serde::de::IgnoredAny,
}

impl Default for Settings {
    /// As shipped, for when no version of the file was ever readable.
    fn default() -> Self {
        Self {
            user_messages_per_day: 20,
            user_conversations_per_day: 3,
            keep_closed_days: 365,
            _instructions: serde::de::IgnoredAny,
        }
    }
}

impl Settings {
    pub const LIVE: &str = "config/notifications/app-messages.json";

    /// Reads the file's content.
    ///
    /// # Errors
    /// When a key is unknown or a value is outside its range.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let settings: Self = serde_json::from_slice(bytes)?;
        ensure!(
            (1..=500).contains(&settings.user_messages_per_day),
            "user_messages_per_day must be from 1 to 500"
        );
        ensure!(
            settings.user_conversations_per_day <= 50,
            "user_conversations_per_day must be from 0 to 50"
        );
        ensure!(
            (7..=3650).contains(&settings.keep_closed_days),
            "keep_closed_days must be from 7 to 3650"
        );
        Ok(settings)
    }

    #[must_use]
    pub fn live() -> Self {
        webagent_configuration::live::parsed(Self::LIVE, MAX_BYTES, Self::parse).unwrap_or_default()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn values_out_of_range_and_unknown_keys_are_refused() {
        let file = |messages: u32, started: u32, days: u32, more: &str| {
            Settings::parse(
                format!(
                    r#"{{"user_messages_per_day":{messages},"user_conversations_per_day":{started},"keep_closed_days":{days}{more}}}"#
                )
                .as_bytes(),
            )
        };
        assert_eq!(file(20, 3, 365, "").unwrap(), Settings::default());
        assert!(file(1, 0, 7, r#","_instructions":"x""#).is_ok());
        for bad in [
            file(0, 3, 365, ""),
            file(501, 3, 365, ""),
            file(20, 51, 365, ""),
            file(20, 3, 6, ""),
            file(20, 3, 3651, ""),
            file(20, 3, 365, r#","other":1"#),
        ] {
            assert!(bad.is_err());
        }
        // The shipped file is live and edited in place, so only that it parses is checked here.
        let shipped = include_bytes!("../../../../../config/notifications/app-messages.json");
        assert!(Settings::parse(shipped).is_ok());
    }
}
