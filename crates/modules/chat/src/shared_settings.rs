//! `config/chat/shared-chats.json`: the numbers of shared chats (docs/shared-conversations.md).
use serde::{Deserialize, Serialize};

/// The live settings file (app layer).
pub const FILE: &str = "config/chat/shared-chats.json";

/// The schema version this release reads.
pub const SCHEMA_VERSION: u32 = 1;

/// Shared-chat numbers. The defaults are the constants below, never a copy of the file, so an edit
/// to the file ships without a build.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub schema_version: u32,
    /// People a new group link lets in when nobody chose a number.
    pub group_link_default: u32,
    /// The most people one link may let in.
    pub group_link_max: u32,
    /// Links of one chat that work at the same time.
    pub open_links_per_chat: u32,
    /// People in one chat at the same time, its owner not counted.
    pub people_per_chat: u32,
    /// Longest People message, in characters.
    pub people_message_characters: u32,
    /// Newest People messages of a chat that are kept.
    pub people_messages_kept: u32,
    /// Days a request for help stays open, and a taken one after the last message.
    pub help_open_days: u32,
    /// Hours after which staff are reminded once of a request nobody took; 0: never.
    pub help_reminder_hours: u32,
    /// Requests for help of one chat in one day (UTC), people's and the agent's together.
    pub help_requests_per_chat_per_day: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            group_link_default: 10,
            group_link_max: 50,
            open_links_per_chat: 20,
            people_per_chat: 200,
            people_message_characters: 4000,
            people_messages_kept: 2000,
            help_open_days: 7,
            help_reminder_hours: 24,
            help_requests_per_chat_per_day: 5,
        }
    }
}

impl Settings {
    /// Parse the file strictly: an unknown setting, another schema version or a value out of
    /// range is refused, naming the setting.
    pub fn parse(bytes: &[u8]) -> anyhow::Result<Self> {
        let settings: Self = serde_json::from_slice(bytes)
            .map_err(|error| anyhow::anyhow!("Invalid {FILE}: {error}"))?;
        anyhow::ensure!(
            settings.schema_version == SCHEMA_VERSION,
            "Invalid {FILE}: schema_version must be {SCHEMA_VERSION}"
        );
        let ranges = [
            (
                "group_link_default",
                settings.group_link_default,
                1,
                settings.group_link_max,
            ),
            ("group_link_max", settings.group_link_max, 1, 1000),
            ("open_links_per_chat", settings.open_links_per_chat, 1, 200),
            ("people_per_chat", settings.people_per_chat, 1, 1000),
            (
                "people_message_characters",
                settings.people_message_characters,
                100,
                20_000,
            ),
            (
                "people_messages_kept",
                settings.people_messages_kept,
                100,
                20_000,
            ),
            ("help_open_days", settings.help_open_days, 1, 30),
            (
                "help_requests_per_chat_per_day",
                settings.help_requests_per_chat_per_day,
                1,
                50,
            ),
            // Before the request ends; checked after `help_open_days`, which bounds it.
            (
                "help_reminder_hours",
                settings.help_reminder_hours,
                0,
                (settings.help_open_days.min(30) * 24).saturating_sub(1),
            ),
        ];
        for (name, value, low, high) in ranges {
            anyhow::ensure!(
                (low..=high).contains(&value),
                "Invalid {FILE}: {name} must be {low} to {high}"
            );
        }
        Ok(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::Settings;

    #[test]
    fn missing_values_take_the_defaults_and_bad_ones_are_refused_by_name() {
        assert_eq!(Settings::parse(b"{}").unwrap(), Settings::default());
        let set = Settings::parse(br#"{"group_link_max":100,"group_link_default":60}"#).unwrap();
        assert_eq!((set.group_link_max, set.group_link_default), (100, 60));
        let set = Settings::parse(br#"{"help_open_days":1,"help_reminder_hours":23}"#).unwrap();
        assert_eq!((set.help_open_days, set.help_reminder_hours), (1, 23));
        assert!(Settings::parse(br#"{"help_reminder_hours":0}"#).is_ok());
        for (text, named) in [
            (r#"{"group_link_default":51}"#, "group_link_default"),
            (r#"{"group_link_max":0}"#, "group_link"),
            (r#"{"open_links_per_chat":201}"#, "open_links_per_chat"),
            (r#"{"people_per_chat":0}"#, "people_per_chat"),
            (
                r#"{"people_message_characters":99}"#,
                "people_message_characters",
            ),
            (r#"{"people_messages_kept":99}"#, "people_messages_kept"),
            (r#"{"help_open_days":0}"#, "help_open_days"),
            (r#"{"help_open_days":31}"#, "help_open_days"),
            (r#"{"help_reminder_hours":168}"#, "help_reminder_hours"),
            (
                r#"{"help_requests_per_chat_per_day":51}"#,
                "help_requests_per_chat_per_day",
            ),
            (r#"{"schema_version":2}"#, "schema_version"),
            (r#"{"other":1}"#, "other"),
            ("1", "Invalid"),
        ] {
            let error = Settings::parse(text.as_bytes()).unwrap_err().to_string();
            assert!(error.contains(named), "{text}: {error}");
        }
    }
}
