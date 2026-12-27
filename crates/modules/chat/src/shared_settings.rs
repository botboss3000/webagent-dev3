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
            (r#"{"schema_version":2}"#, "schema_version"),
            (r#"{"other":1}"#, "other"),
            ("1", "Invalid"),
        ] {
            let error = Settings::parse(text.as_bytes()).unwrap_err().to_string();
            assert!(error.contains(named), "{text}: {error}");
        }
    }
}
