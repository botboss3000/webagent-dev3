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

/// Presentation-only boot geometry; no private app-settings siblings enter the UI response.
pub fn chat_panel(settings: &Value) -> Result<Value> {
    let Some(panel) = settings.get("ui").and_then(|ui| ui.get("chat_panel")) else {
        return Ok(json!({"width":45.0,"unit":"%"}));
    };
    let width = panel
        .get("width")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite() && *n >= 0.0)
        .ok_or_else(|| anyhow!("Chat panel width must be a nonnegative number"))?;
    let unit = panel
        .get("unit")
        .and_then(Value::as_str)
        .filter(|unit| matches!(*unit, "px" | "%"))
        .ok_or_else(|| anyhow!("Chat panel unit must be px or %"))?;
    if unit == "%" && width > 100.0 {
        return Err(anyhow!("Chat panel percentage cannot exceed 100"));
    }
    Ok(json!({"width":width,"unit":unit}))
}

/// Mobile edge-to-edge switch; the inset shell remains the default.
pub fn mobile_full_height(settings: &Value) -> Result<bool> {
    let Some(mode) = settings.get("ui").and_then(|ui| ui.get("mobile_mode")) else {
        return Ok(false);
    };
    if !mode.is_object() {
        return Err(anyhow!("Invalid mobile mode settings"));
    }
    match mode.get("full_height") {
        None => Ok(false),
        Some(value) => value
            .as_bool()
            .ok_or_else(|| anyhow!("Mobile mode full_height must be a boolean")),
    }
}

pub fn validate_app_settings(settings: &Value) -> Result<()> {
    chat_panel(settings)?;
    pull_refresh_start_zone(settings)?;
    mobile_full_height(settings)?;
    crate::feedback::settings(settings)?;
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
#[derive(Debug)]
pub enum Error {
    Http(axum::http::StatusCode, &'static str),
    Settings(anyhow::Error),
}
/// Preserve the UI API's bounded status and public error messages.
pub async fn ui_config(chat_path: &Path, settings: &Path) -> Result<Value, Error> {
    use axum::http::StatusCode;
    let parse = |bytes: &[u8]| serde_json::from_slice::<Value>(bytes).map_err(Into::into);
    let chat_ui = webagent_configuration::live::parsed_path(chat_path, 4 * 1024 * 1024, parse)
        .map_err(|_| {
            Error::Http(
                StatusCode::SERVICE_UNAVAILABLE,
                "Chat UI configuration unavailable",
            )
        })?;
    if !chat_ui["chat_common"].is_object() {
        return Err(Error::Http(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Chat UI configuration invalid",
        ));
    }
    let settings = app_settings(settings).map_err(Error::Settings)?;
    let start_zone_px = pull_refresh_start_zone(&settings).map_err(Error::Settings)?;
    let panel = chat_panel(&settings).map_err(Error::Settings)?;
    let full_height = mobile_full_height(&settings).map_err(Error::Settings)?;
    // Only the switch reaches the UI; the relay address stays server-side.
    let feedback = crate::feedback::settings(&settings)
        .map_err(Error::Settings)?
        .enabled;
    Ok(
        json!({"chat_ui":chat_ui,"app_ui":{"chat_panel":panel,"pull_to_refresh":{"start_zone_px":start_zone_px},"mobile_mode":{"full_height":full_height},"feedback":{"enabled":feedback}}}),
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
    fn mobile_full_height_defaults_and_validation_belong_to_webapp() {
        assert!(!mobile_full_height(&json!({})).unwrap());
        assert!(mobile_full_height(&json!({"ui":{"mobile_mode":{"full_height":true}}})).unwrap());
        for settings in [
            json!({"ui":{"mobile_mode":false}}),
            json!({"ui":{"mobile_mode":[]}}),
            json!({"ui":{"mobile_mode":{"full_height":"yes"}}}),
            json!({"ui":{"mobile_mode":{"full_height":1}}}),
            json!({"ui":{"mobile_mode":{"full_height":null}}}),
        ] {
            assert!(mobile_full_height(&settings).is_err());
            assert!(validate_app_settings(&settings).is_err());
        }
    }
    #[tokio::test]
    async fn chat_boot_geometry_is_validated_and_reloaded() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("config")).unwrap();
        let path = root.path().join("config/app-settings.json");
        let chat = root.path().join("chat.json");
        std::fs::write(&chat, r#"{"chat_common":{}}"#).unwrap();
        for (width, unit) in [
            (420.0, "px"),
            (30.0, "%"),
            (0.0, "px"),
            (0.0, "%"),
            (100.0, "%"),
        ] {
            let panel = json!({"width":width,"unit":unit,"private":"never project"});
            let settings = json!({"ui":{"chat_panel":panel},"private":"never project"});
            validate_app_settings(&settings).unwrap();
            std::fs::write(&path, settings.to_string()).unwrap();
            let result = ui_config(&chat, &path).await.unwrap();
            assert_eq!(
                result["app_ui"]["chat_panel"],
                json!({"width":width,"unit":unit})
            );
            assert!(!result.to_string().contains("never project"));
        }
        for panel in [
            json!(null),
            json!({"width":-1,"unit":"px"}),
            json!({"width":101,"unit":"%"}),
            json!({"width":"420","unit":"px"}),
            json!({"width":20,"unit":"vw"}),
            json!({"width":10}),
        ] {
            let settings = json!({"ui":{"chat_panel":panel}});
            assert!(validate_app_settings(&settings).is_err());
            std::fs::write(&path, settings.to_string()).unwrap();
            assert!(ui_config(&chat, &path).await.is_err());
        }
    }
    #[tokio::test]
    async fn configuration_reloads_rejects_invalid_and_never_projects_private_siblings() {
        let root = tempfile::tempdir().unwrap();
        let chat = root.path().join("chat.json");
        let config = root.path().join("config");
        std::fs::create_dir(&config).unwrap();
        let settings = config.join("app-settings.json");
        std::fs::write(
            &chat,
            r#"{"chat_common":{"execution_mode":{"default_mode":"ask"}},"chat_mobile":{}}"#,
        )
        .unwrap();
        for zone in [50.0, 0.0, 200.0, 12.5] {
            let value = json!({"ui":{"pull_to_refresh":{"start_zone_px":zone}},"admin_database_encryption":{"enabled":true},"private_marker":"private"});
            std::fs::write(&settings, value.to_string()).unwrap();
            let result = ui_config(&chat, &settings).await.unwrap();
            assert_eq!(
                result["app_ui"],
                json!({"chat_panel":{"width":45.0,"unit":"%"},"pull_to_refresh":{"start_zone_px":zone},"mobile_mode":{"full_height":false},"feedback":{"enabled":true}})
            );
            assert_eq!(
                result["chat_ui"]["chat_common"]["execution_mode"]["default_mode"],
                "ask"
            );
            assert!(!result.to_string().contains("private"));
            assert_eq!(
                std::fs::read_to_string(&settings).unwrap(),
                value.to_string()
            );
        }
        std::fs::write(
            &settings,
            json!({"ui":{"mobile_mode":{"full_height":true}}}).to_string(),
        )
        .unwrap();
        assert_eq!(
            ui_config(&chat, &settings).await.unwrap()["app_ui"]["mobile_mode"],
            json!({"full_height":true})
        );
        std::fs::write(
            &settings,
            json!({"feedback":{"enabled":false,"relay_url":"https://relay.example/submit"}})
                .to_string(),
        )
        .unwrap();
        let result = ui_config(&chat, &settings).await.unwrap();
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
        assert!(ui_config(&chat, &settings).await.is_err());
        std::fs::write(&settings, "{}").unwrap();
        assert_eq!(
            ui_config(&chat, &settings).await.unwrap()["app_ui"]["pull_to_refresh"]
                ["start_zone_px"],
            50.0
        );
        assert_eq!(
            ui_config(&chat, &settings).await.unwrap()["app_ui"]["mobile_mode"]["full_height"],
            false
        );
        std::fs::write(&chat, "{}").unwrap();
        assert!(matches!(
            ui_config(&chat, &settings).await.unwrap_err(),
            Error::Http(axum::http::StatusCode::INTERNAL_SERVER_ERROR, _)
        ));
        std::fs::remove_file(&chat).unwrap();
        assert!(matches!(
            ui_config(&chat, &settings).await.unwrap_err(),
            Error::Http(axum::http::StatusCode::SERVICE_UNAVAILABLE, _)
        ));
    }
}
