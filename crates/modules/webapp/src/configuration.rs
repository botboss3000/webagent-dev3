//! Existing presentation JSON is read on demand; shared-file siblings remain untouched.
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub fn pull_refresh_start_zone(settings: &Value) -> Result<f64> {
    let mut section = settings;
    for key in ["ui", "pull_to_refresh"] {
        let Some(value) = section.get(key) else {
            return Ok(50.0);
        };
        if !value.is_object() {
            return Err(anyhow!("Invalid pull-to-refresh settings"));
        }
        section = value;
    }
    match section.get("start_zone_px") {
        None => Ok(50.0),
        Some(value) => value
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 0.0)
            .ok_or_else(|| anyhow!("Pull-to-refresh start_zone_px must be a nonnegative number")),
    }
}

/// Public pages with a search description in `search.<page>.description`.
pub const SEARCH_PAGES: [&str; 2] = ["landing", "app"];

/// The text search engines and link previews show for `page` (`search.<page>.description`).
/// Missing means none; when present it must be text of 1 to 300 characters.
pub fn search_description(settings: &Value, page: &str) -> Result<Option<String>> {
    let Some(search) = settings.get("search") else {
        return Ok(None);
    };
    if !search.is_object() {
        return Err(anyhow!("Invalid search settings"));
    }
    let Some(entry) = search.get(page) else {
        return Ok(None);
    };
    if !entry.is_object() {
        return Err(anyhow!("Invalid search settings for {page}"));
    }
    match entry.get("description") {
        None => Ok(None),
        Some(value) => value
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty() && text.chars().count() <= 300)
            .map(|text| Some(text.to_owned()))
            .ok_or_else(|| {
                anyhow!("search.{page}.description must be text of 1 to 300 characters")
            }),
    }
}

pub fn validate_app_settings(settings: &Value) -> Result<()> {
    pull_refresh_start_zone(settings)?;
    crate::feedback::settings(settings)?;
    crate::preview_address::address(settings)?;
    for page in SEARCH_PAGES {
        search_description(settings, page)?;
    }
    if let Some(dev) = settings.get("development") {
        if !dev.is_object() || dev.get("live_ui_editing").is_some_and(|v| !v.is_boolean()) {
            return Err(anyhow!("Invalid development settings"));
        }
    }
    Ok(())
}
/// The live UI settings file (`live-files.json`), relative to the checkout. Database
/// encryption and trusted proxies belong to the Storage and Accounts live files.
pub const LIVE_SETTINGS: &str = "config/webapp/app-settings.json";

/// UI settings from `settings`: the live file when relative, that exact file when absolute
/// (fixtures). A missing file means defaults.
pub fn app_settings(settings: &Path) -> Result<Value> {
    let parse = |bytes: &[u8]| -> Result<Value> {
        let value: Value = serde_json::from_slice(bytes)?;
        validate_app_settings(&value)?;
        if !value.is_object() {
            return Err(anyhow!("app-settings.json must be an object"));
        }
        Ok(value)
    };
    match webagent_configuration::live::parsed_path(settings, 64 * 1024, parse) {
        Ok(value) => Ok(value),
        Err(error) if webagent_configuration::live::missing(&error) => Ok(json!({})),
        Err(error) => Err(error),
    }
}
pub fn live_root(settings: &Path, root: &Path) -> Option<PathBuf> {
    (app_settings(settings)
        .is_ok_and(|s| s["development"]["live_ui_editing"].as_bool() == Some(true))
        && root.is_dir()
        && !root.is_symlink())
    .then(|| root.to_path_buf())
}
/// The app-wide UI switches the browser reads (`GET /api/v3/auth/ui-config`): derived from
/// the app settings only, with no private siblings and no chat presentation.
pub fn app_ui(settings: &Path) -> Result<Value, anyhow::Error> {
    let settings = app_settings(settings)?;
    let start_zone_px = pull_refresh_start_zone(&settings)?;
    // Only the switch reaches the UI; the relay address stays server-side.
    let feedback = crate::feedback::settings(&settings)?.enabled;
    Ok(
        json!({"app_ui":{"pull_to_refresh":{"start_zone_px":start_zone_px},"feedback":{"enabled":feedback}}}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pull_refresh_defaults_and_validation_belong_to_webapp() {
        assert_eq!(pull_refresh_start_zone(&json!({})).unwrap(), 50.0);
        for settings in [
            json!({"ui":false}),
            json!({"ui":{"pull_to_refresh":[]}}),
            json!({"ui":{"pull_to_refresh":{"start_zone_px":-1}}}),
            json!({"ui":{"pull_to_refresh":{"start_zone_px":"200"}}}),
            json!({"ui":{"pull_to_refresh":{"start_zone_px":null}}}),
        ] {
            assert!(pull_refresh_start_zone(&settings).is_err());
            assert!(validate_app_settings(&settings).is_err());
        }
    }
    #[test]
    fn search_descriptions_are_optional_trimmed_text_of_at_most_300_characters() {
        let settings = json!({"search":{"landing":{"description":"  Books tables. "},"app":{}}});
        assert_eq!(
            search_description(&settings, "landing").unwrap().as_deref(),
            Some("Books tables.")
        );
        assert_eq!(search_description(&settings, "app").unwrap(), None);
        assert_eq!(search_description(&json!({}), "landing").unwrap(), None);
        assert!(validate_app_settings(&settings).is_ok());
        let long = "x".repeat(301);
        for settings in [
            json!({"search":[]}),
            json!({"search":{"app":"text"}}),
            json!({"search":{"landing":{"description":""}}}),
            json!({"search":{"landing":{"description":"   "}}}),
            json!({"search":{"landing":{"description":7}}}),
            json!({"search":{"app":{"description":long}}}),
        ] {
            assert!(validate_app_settings(&settings).is_err(), "{settings}");
        }
    }
    #[test]
    fn app_ui_needs_only_the_settings_file_and_projects_no_chat_presentation() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("app-settings.json");
        std::fs::write(
            &path,
            json!({"ui":{"pull_to_refresh":{"start_zone_px":12.5}},"private_marker":"private","feedback":{"enabled":false,"relay_url":"https://relay.example/submit"}}).to_string(),
        )
        .unwrap();
        let result = app_ui(&path).unwrap();
        assert_eq!(
            result.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["app_ui"]
        );
        assert_eq!(
            result["app_ui"],
            json!({"pull_to_refresh":{"start_zone_px":12.5},"feedback":{"enabled":false}})
        );
        assert!(!result.to_string().contains("private"));
        std::fs::write(&path, "{").unwrap();
        assert!(app_ui(&path).is_err());
    }
    #[test]
    fn configuration_reloads_rejects_invalid_and_never_projects_private_siblings() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("config");
        std::fs::create_dir(&config).unwrap();
        let settings = config.join("app-settings.json");
        for zone in [50.0, 0.0, 200.0, 12.5] {
            let value = json!({"ui":{"pull_to_refresh":{"start_zone_px":zone}},"admin_database_encryption":{"enabled":true},"private_marker":"private"});
            std::fs::write(&settings, value.to_string()).unwrap();
            let result = app_ui(&settings).unwrap();
            assert_eq!(
                result["app_ui"],
                json!({"pull_to_refresh":{"start_zone_px":zone},"feedback":{"enabled":true}})
            );
            assert!(!result.to_string().contains("private"));
            assert_eq!(
                std::fs::read_to_string(&settings).unwrap(),
                value.to_string()
            );
        }
        std::fs::write(
            &settings,
            json!({"feedback":{"enabled":false,"relay_url":"https://relay.example/submit"}})
                .to_string(),
        )
        .unwrap();
        let result = app_ui(&settings).unwrap();
        assert_eq!(result["app_ui"]["feedback"], json!({"enabled":false}));
        assert!(!result.to_string().contains("relay.example"));
        for value in [
            json!({"ui":false}),
            json!({"ui":{"pull_to_refresh":{"start_zone_px":-1}}}),
            json!({"development":{"live_ui_editing":"yes"}}),
        ] {
            assert!(validate_app_settings(&value).is_err());
        }
        std::fs::write(&settings, "{").unwrap();
        assert!(app_ui(&settings).is_err());
        std::fs::write(&settings, "{}").unwrap();
        assert_eq!(
            app_ui(&settings).unwrap()["app_ui"]["pull_to_refresh"]["start_zone_px"],
            50.0
        );
    }
}
