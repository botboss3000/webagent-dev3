//! Log levels from the live file `config/system/logging.json`, read once at process start
//! (docs/logging.md). `RUST_LOG`, when set, is applied after the file and wins.
use anyhow::{bail, Result};
use std::collections::BTreeMap;
use tracing_subscriber::EnvFilter;

const SETTINGS: &str = "config/system/logging.json";
const SETTINGS_LIMIT: u64 = 16 * 1024;
const SHIPPED: &[u8] = include_bytes!("../config/system/logging.json");
const LEVELS: [&str; 6] = ["off", "error", "warn", "info", "debug", "trace"];

/// The `target=level` directives of a logging file, validated.
fn directives(bytes: &[u8]) -> Result<Vec<String>> {
    #[derive(serde::Deserialize)]
    struct File {
        schema_version: u32,
        levels: BTreeMap<String, String>,
    }
    let file: File = serde_json::from_slice(bytes)?;
    if file.schema_version != 1 || file.levels.len() > 256 {
        bail!("Unsupported logging file");
    }
    file.levels
        .into_iter()
        .map(|(target, level)| {
            let target_ok = !target.is_empty()
                && target.len() <= 128
                && target
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == ':');
            if !target_ok || !LEVELS.contains(&level.as_str()) {
                bail!("Invalid logging level entry");
            }
            Ok(format!("{target}={level}"))
        })
        .collect()
}

/// The process's log filter and, when the live file was not usable, why.
pub fn filter() -> Result<(EnvFilter, Option<String>)> {
    let (lines, problem) =
        match webagent_configuration::live::read(SETTINGS, SETTINGS_LIMIT, |bytes| {
            directives(bytes).map(drop)
        }) {
            Ok(bytes) => (directives(&bytes)?, None),
            Err(error) => (
                directives(SHIPPED)?,
                Some(format!(
                    "{SETTINGS} unusable ({error}); using the shipped levels"
                )),
            ),
        };
    let mut filter = EnvFilter::new("error");
    for line in lines {
        filter = filter.add_directive(line.parse()?);
    }
    if let Ok(env) = std::env::var("RUST_LOG") {
        for line in env.split(',').filter(|line| !line.trim().is_empty()) {
            filter = filter.add_directive(line.trim().parse()?);
        }
    }
    Ok((filter, problem))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shipped file is valid. Its levels are live and may be changed on the server.
    #[test]
    fn shipped_levels_parse() {
        directives(SHIPPED).unwrap();
        let fixed = br#"{"schema_version":1,"levels":{"webagent_engine":"warn"}}"#;
        assert_eq!(directives(fixed).unwrap(), ["webagent_engine=warn"]);
    }

    /// Unknown levels and odd targets are refused.
    #[test]
    fn invalid_entries_refused() {
        let bad = br#"{"schema_version":1,"levels":{"webagent_v3":"loud"}}"#;
        assert!(directives(bad).is_err());
        let bad = br#"{"schema_version":1,"levels":{"a=b":"info"}}"#;
        assert!(directives(bad).is_err());
    }
}
