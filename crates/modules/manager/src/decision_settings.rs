//! `config/chat/message-review.json`: the limits of message review an agent starts with, the most
//! its owner may choose, and the time of the decision model.
use crate::limits::Limits;
use serde::Deserialize;

/// The live settings file (app layer).
pub const FILE: &str = "config/chat/message-review.json";
const FILE_LIMIT: u64 = 16 * 1024;
const SCHEMA_VERSION: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub schema_version: u32,
    /// Seconds for the decision model and its backups together; without an answer in time the
    /// text model decides.
    pub seconds: u64,
    /// Reviews of all agents running at the same time in one process.
    pub app_at_once: u32,
    /// The limits of an agent whose owner chose none.
    pub limits: Limits,
    /// The most an owner may choose.
    pub most: Limits,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            seconds: 5,
            app_at_once: 200,
            limits: Limits::default(),
            most: Limits::CEILING,
        }
    }
}

impl Settings {
    pub fn parse(bytes: &[u8]) -> anyhow::Result<Self> {
        let settings: Self = serde_json::from_slice(bytes)?;
        if settings.schema_version != SCHEMA_VERSION
            || !(1..=15).contains(&settings.seconds)
            || !(1..=1_000).contains(&settings.app_at_once)
        {
            anyhow::bail!(
                "Invalid {FILE}: schema_version {SCHEMA_VERSION}, seconds 1 to 15, app_at_once 1 to 1000"
            );
        }
        settings
            .most
            .check(&Limits::CEILING)
            .and_then(|()| settings.limits.check(&settings.most))
            .map_err(|error| anyhow::anyhow!("Invalid {FILE}: {error}"))?;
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
    fn only_limits_the_app_can_hold_are_taken() {
        let parse = |text: &str| Settings::parse(text.as_bytes());
        assert_eq!(
            parse(r#"{"schema_version":2}"#).unwrap(),
            Settings::default()
        );
        assert!(parse(r#"{"limits":{"accept_percent":95,"refuse_percent":95}}"#).is_ok());
        for bad in [
            r#"{"limits":{"accept_percent":95}}"#,
            r#"{"limits":{"accept_percent":40}}"#,
            r#"{"limits":{"refuse_percent":110}}"#,
            r#"{"limits":{"at_once":0}}"#,
            r#"{"limits":{"at_once":30},"most":{"at_once":20}}"#,
            r#"{"most":{"message_chars":70000}}"#,
            r#"{"most":{"seconds":39}}"#,
            r#"{"app_at_once":0}"#,
            r#"{"seconds":0}"#,
            r#"{"seconds":16}"#,
            r#"{"schema_version":1}"#,
            r#"{"other":1}"#,
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
