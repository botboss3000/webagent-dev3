//! The switch file `config/channels/channels.json`, read live. A missing or unreadable file, or
//! one with a value out of bounds, means off: nothing is received or sent.
use anyhow::{bail, Result};
use serde::Deserialize;

pub const SETTINGS_PATH: &str = "config/channels/channels.json";

/// Which messaging apps are offered.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Providers {
    pub telegram: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    #[serde(rename = "_instructions", default)]
    pub instructions: String,
    pub schema_version: u32,
    pub enabled: bool,
    pub providers: Providers,
    pub connections_per_agent: u32,
    pub per_sender_per_minute: u32,
    pub send_attempts: u32,
    pub join_ms: u64,
    pub max_parts: u32,
    pub oldest_message_hours: u64,
    pub finished_days: u64,
    pub visitor_days: u64,
}

impl Default for Settings {
    /// Off, with the shipped numbers.
    fn default() -> Self {
        Self {
            instructions: String::new(),
            schema_version: 1,
            enabled: false,
            providers: Providers { telegram: false },
            connections_per_agent: 3,
            per_sender_per_minute: 10,
            send_attempts: 5,
            join_ms: 2_000,
            max_parts: 5,
            oldest_message_hours: 24,
            finished_days: 7,
            visitor_days: 90,
        }
    }
}

fn within(name: &str, value: u64, low: u64, high: u64) -> Result<()> {
    if value < low || value > high {
        bail!("{name} must be between {low} and {high}");
    }
    Ok(())
}

impl Settings {
    /// The file's contents, checked.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let settings: Self = serde_json::from_slice(bytes)?;
        if settings.schema_version != 1 {
            bail!("unknown schema_version");
        }
        within(
            "connections_per_agent",
            settings.connections_per_agent.into(),
            1,
            20,
        )?;
        within(
            "per_sender_per_minute",
            settings.per_sender_per_minute.into(),
            1,
            120,
        )?;
        within("send_attempts", settings.send_attempts.into(), 1, 10)?;
        within("join_ms", settings.join_ms, 0, 10_000)?;
        within("max_parts", settings.max_parts.into(), 1, 20)?;
        within("oldest_message_hours", settings.oldest_message_hours, 1, 24)?;
        within("finished_days", settings.finished_days, 1, 30)?;
        within("visitor_days", settings.visitor_days, 1, 365)?;
        Ok(settings)
    }

    /// The settings in `bytes`, or off when they cannot be read.
    #[must_use]
    pub fn or_off(bytes: Option<&[u8]>) -> Self {
        bytes
            .and_then(|bytes| Self::parse(bytes).ok())
            .unwrap_or_default()
    }

    /// Whether `app` may be used now.
    #[must_use]
    pub fn offers(&self, app: crate::App) -> bool {
        self.enabled
            && match app {
                crate::App::Telegram => self.providers.telegram,
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_file_is_off_and_valid() {
        let shipped = include_bytes!("../../../../config/channels/channels.json");
        let settings = Settings::parse(shipped).unwrap();
        assert!(!settings.enabled);
        assert!(!settings.offers(crate::App::Telegram));
        assert_eq!(settings.visitor_days, 90);
    }

    #[test]
    fn a_broken_file_or_a_number_out_of_bounds_means_off() {
        assert_eq!(Settings::or_off(None), Settings::default());
        assert!(!Settings::or_off(Some(b"{")).enabled);
        let on =
            String::from_utf8(include_bytes!("../../../../config/channels/channels.json").to_vec())
                .unwrap()
                .replace("\"enabled\": false", "\"enabled\": true");
        assert!(Settings::or_off(Some(on.as_bytes())).offers(crate::App::Telegram));
        let wide = on.replace("\"max_parts\": 5", "\"max_parts\": 99");
        assert!(!Settings::or_off(Some(wide.as_bytes())).enabled);
        let unknown = on.replace("\"max_parts\": 5", "\"max_parts\": 5, \"extra\": 1");
        assert!(!Settings::or_off(Some(unknown.as_bytes())).enabled);
    }
}
