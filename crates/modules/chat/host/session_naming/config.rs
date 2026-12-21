//! Mutable installation prompts; queued jobs retain a validated snapshot.
#[cfg(test)]
use crate::*;
#[cfg(test)]
pub(crate) use webagent_chat::naming::Config;
// Chat owns the live session-naming prompt files; the host supplies the defaults directory argument.
#[cfg(test)]
pub(crate) fn defaults() -> Result<Config> {
    Config::defaults_at(None, &crate::live_assets::fallback_directory())
}
#[cfg(test)]
pub(super) fn parse(value: &Value) -> Result<Config> {
    Config::parse_at(value, None, &crate::live_assets::fallback_directory())
}
// Loading for an installation root or a session is Chat's (`webagent_chat::naming`).
#[cfg(test)]
pub(crate) use webagent_chat::naming::load_config as load;
pub(crate) use webagent_chat::naming::session_config as for_session;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_files_load_and_invalid_settings_are_rejected() {
        let root = tempfile::tempdir().unwrap();
        // No saved copy: the state root never affects the live prompt files.
        assert_eq!(load(root.path()).unwrap(), defaults().unwrap());
        assert!(!defaults().unwrap().prompt.is_empty());
        for (key, value) in [
            ("prompt", json!("")),
            ("model_role", json!("voice")),
            ("attempts_per_job", json!(0)),
            ("retry_delay_ms", json!(-1)),
            ("request_timeout_seconds", json!(301)),
            ("recovery_retry_delay_seconds", json!(0)),
            ("max_job_attempts", json!(21)),
            ("typo", json!(1)),
        ] {
            let mut invalid = serde_json::to_value(defaults().unwrap()).unwrap();
            invalid[key] = value;
            assert!(parse(&invalid).is_err(), "{key}");
        }
        assert_eq!(parse(&json!("Prompt-only")).unwrap().prompt, "Prompt-only");
    }
}
