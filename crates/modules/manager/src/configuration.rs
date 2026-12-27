//! Agent-owned incoming-message settings; filesystem and storage remain in the host.
use crate::limits::Chosen;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
/// What happens to attachments the reviewer cannot read as text in full: pictures and long files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentRule {
    /// A review model that sees images judges the pictures; the agent reads only the reviewed
    /// start of a long file.
    #[default]
    Review,
    /// A message with one is not taken.
    Refuse,
    /// They reach the agent whole; only the words are reviewed.
    Allow,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IncomingMessage {
    pub enabled: bool,
    #[serde(default)]
    pub criteria: String,
    /// Also review messages from the agent's owner and members; otherwise only visitors are reviewed.
    #[serde(default)]
    pub review_staff: bool,
    /// What a visitor reads when a message is refused; empty shows the app's own words.
    #[serde(default)]
    pub rejection: String,
    /// When no review model answers (an outage, a limit, a time-out), pass the message on marked
    /// as not reviewed instead of holding it back.
    #[serde(default)]
    pub allow_unreviewed: bool,
    #[serde(default)]
    pub attachments: AttachmentRule,
    /// The owner's own limits; what is empty follows the app's defaults.
    #[serde(default)]
    pub limits: Chosen,
}
/// Longest refusal text, in characters.
const REJECTION_CHARS: usize = 500;
impl IncomingMessage {
    /// Reads settings from a stored record, leaving out keys this version does not know: a later
    /// version may have saved them before the app went back to this one. New input stays strict.
    pub fn stored(value: &serde_json::Value) -> Result<Self> {
        let mut known = value.clone();
        if let Some(fields) = known.as_object_mut() {
            fields.retain(|key, _| {
                [
                    "enabled",
                    "criteria",
                    "review_staff",
                    "rejection",
                    "allow_unreviewed",
                    "attachments",
                    "limits",
                ]
                .contains(&key.as_str())
            });
            if let Some(limits) = fields.get_mut("limits").and_then(|v| v.as_object_mut()) {
                limits.retain(|key, _| Chosen::KEYS.contains(&key.as_str()));
            }
        }
        Ok(serde_json::from_value(known)?)
    }
    pub fn validate(&self) -> Result<()> {
        if self.criteria.len() > 8192 || (self.enabled && self.criteria.trim().is_empty()) {
            bail!("Acceptance criteria are required when enabled and must be at most 8192 bytes");
        }
        if self.rejection.chars().count() > REJECTION_CHARS {
            bail!("The reply to refused messages must be at most {REJECTION_CHARS} characters");
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn criteria_bounds_and_enabled_state_are_preserved() {
        IncomingMessage::default().validate().unwrap();
        for criteria in ["".to_owned(), "  ".to_owned(), "x".repeat(8193)] {
            assert!(IncomingMessage {
                enabled: true,
                criteria,
                ..Default::default()
            }
            .validate()
            .is_err());
        }
        IncomingMessage {
            enabled: true,
            criteria: "x".repeat(8192),
            ..Default::default()
        }
        .validate()
        .unwrap();
        assert!(IncomingMessage {
            enabled: false,
            criteria: "x".repeat(8193),
            ..Default::default()
        }
        .validate()
        .is_err());
        for (length, valid) in [(500, true), (501, false)] {
            let settings = IncomingMessage {
                rejection: "é".repeat(length),
                ..Default::default()
            };
            assert_eq!(settings.validate().is_ok(), valid);
        }
        // Saved before these choices existed: the app's words, and nothing passes unreviewed.
        let older = serde_json::json!({"enabled":true,"criteria":"allowed"});
        let older = IncomingMessage::stored(&older).unwrap();
        assert!(older.rejection.is_empty() && !older.allow_unreviewed);
        assert_eq!(older.attachments, AttachmentRule::Review);
        let refusing =
            serde_json::json!({"enabled":true,"criteria":"allowed","attachments":"refuse"});
        let refusing = IncomingMessage::stored(&refusing).unwrap();
        assert_eq!(refusing.attachments, AttachmentRule::Refuse);
        let later = serde_json::json!({"enabled":true,"criteria":"allowed","review_staff":true,"other":true});
        let stored = IncomingMessage::stored(&later).unwrap();
        assert!(stored.enabled && stored.review_staff);
        assert!(IncomingMessage::stored(&serde_json::json!({"enabled":"yes"})).is_err());
        assert!(serde_json::from_str::<IncomingMessage>(
            r#"{"enabled":true,"criteria":"allowed","other":true}"#
        )
        .is_err());
    }
}
