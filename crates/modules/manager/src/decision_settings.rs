//! `config/chat/message-review.json`: when the review's decision model decides by itself, and how
//! long the owner's list of reviewed messages goes back.
use serde::Deserialize;

/// The live settings file (app layer).
pub const FILE: &str = "config/chat/message-review.json";
const FILE_LIMIT: u64 = 16 * 1024;
const SCHEMA_VERSION: u32 = 1;

/// A less sure answer, or none in time, leaves the message to the text model.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub schema_version: u32,
    /// How sure the model must be to accept a message.
    pub accept_confidence: f64,
    /// How sure it must be to refuse one; never less than to accept.
    pub refuse_confidence: f64,
    /// Seconds for the decision model and its backups together.
    pub seconds: u64,
    /// Days the owner's list of reviewed messages goes back; older entries are deleted.
    pub keep_days: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            accept_confidence: 0.8,
            refuse_confidence: 0.9,
            seconds: 5,
            keep_days: 30,
        }
    }
}

impl Settings {
    pub fn parse(bytes: &[u8]) -> anyhow::Result<Self> {
        let settings: Self = serde_json::from_slice(bytes)?;
        let bar = 0.5..=1.0;
        if settings.schema_version != SCHEMA_VERSION
            || !bar.contains(&settings.accept_confidence)
            || !bar.contains(&settings.refuse_confidence)
            || settings.refuse_confidence < settings.accept_confidence
            || !(1..=15).contains(&settings.seconds)
            || !(1..=365).contains(&settings.keep_days)
        {
            anyhow::bail!(
                "Invalid {FILE}: schema_version {SCHEMA_VERSION}, confidences 0.5 to 1 with \
                 refuse_confidence at least accept_confidence, seconds 1 to 15, keep_days 1 to 365"
            );
        }
        Ok(settings)
    }
    /// The file's values, or the defaults when it cannot be read (logged once per process; a
    /// release with an invalid file is refused by `--validate-assets`).
    pub fn live() -> Self {
        static WARNED: std::sync::Once = std::sync::Once::new();
        webagent_configuration::live::parsed(FILE, FILE_LIMIT, Self::parse).unwrap_or_else(
            |error| {
                WARNED.call_once(|| {
                    tracing::warn!(%error, "Message review settings unreadable; using the defaults");
                });
                Self::default()
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refusing_never_needs_less_certainty_than_accepting() {
        let parse = |text: &str| Settings::parse(text.as_bytes());
        assert_eq!(parse("{}").unwrap(), Settings::default());
        assert!(parse(r#"{"accept_confidence":0.95,"refuse_confidence":0.95}"#).is_ok());
        for bad in [
            r#"{"accept_confidence":0.95}"#,
            r#"{"accept_confidence":0.4}"#,
            r#"{"refuse_confidence":1.1}"#,
            r#"{"seconds":0}"#,
            r#"{"seconds":16}"#,
            r#"{"keep_days":0}"#,
            r#"{"keep_days":366}"#,
            r#"{"schema_version":2}"#,
            r#"{"other":1}"#,
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
