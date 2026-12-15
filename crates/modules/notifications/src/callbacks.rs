//! Rules for per-session signed callbacks, including destination, signing and retry policy.

use serde::Deserialize;
use std::time::Duration;

pub const SETTINGS_PATH: &str = "config/notifications/callbacks.json";
pub const MAX_ADDRESS_BYTES: usize = 2_000;
pub const MAX_ATTEMPTS: u8 = 6;
pub const RECEIPT_LIMIT: usize = 20;
pub const DELIVERY_RETENTION_SECONDS: i64 = 30 * 24 * 60 * 60;
/// The last live-file error that was logged, so the polling dispatcher logs it once.
static LAST_LIVE_ERROR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
pub const CALLBACK_EVENTS: [&str; 3] = [
    "run.completed",
    "run.failed",
    "run.waiting_approval",
];

/// Parses the live callback policy and rejects malformed or unsafe settings.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Always 1.
    pub schema_version: u32,
    /// Editing notes for people; ignored.
    #[serde(rename = "_instructions")]
    pub instructions: String,
    pub enabled: bool,
    pub allowed_hosts: Vec<String>,
    pub max_active: u32,
    pub default_expiry_seconds: u64,
    pub max_expiry_seconds: u64,
    pub timeout_seconds: u64,
    pub max_attempts: u8,
    pub backoff_seconds: Vec<u64>,
    pub concurrency: u32,
    pub disable_after_failed_events: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: 1,
            instructions: String::new(),
            enabled: false,
            allowed_hosts: Vec::new(),
            max_active: 200,
            default_expiry_seconds: 7 * 24 * 60 * 60,
            max_expiry_seconds: 30 * 24 * 60 * 60,
            timeout_seconds: 10,
            max_attempts: MAX_ATTEMPTS,
            backoff_seconds: vec![10, 60, 300, 900, 3600],
            concurrency: 4,
            disable_after_failed_events: 10,
        }
    }
}

impl Settings {
    /// Parses the callback settings file and refuses unknown fields or unsafe bounds.
    pub fn parse(bytes: &[u8]) -> anyhow::Result<Self> {
        let settings: Self = serde_json::from_slice(bytes)?;
        settings.validate().map_err(anyhow::Error::msg)?;
        Ok(settings)
    }

    /// Reads the live callback settings and fails closed to disabled defaults.
    /// A file that cannot be used is logged (once per distinct error), because the fallback
    /// silently turns callbacks off.
    pub fn live() -> Self {
        match webagent_configuration::live::parsed(SETTINGS_PATH, 8_192, Self::parse) {
            Ok(settings) => settings,
            Err(error) => {
                let message = format!("{error:#}");
                let mut last = LAST_LIVE_ERROR
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if last.as_deref() != Some(message.as_str()) {
                    eprintln!(
                        "Callback settings {SETTINGS_PATH} are unusable; callbacks stay off: {message}"
                    );
                    *last = Some(message);
                }
                Self::default()
            }
        }
    }

    /// Confirms that the live settings preserve the bounded delivery policy.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.schema_version != 1
            || self.max_active == 0
            || self.default_expiry_seconds == 0
            || self.max_expiry_seconds < self.default_expiry_seconds
            || self.max_expiry_seconds > 30 * 24 * 60 * 60
            || self.timeout_seconds == 0
            || self.timeout_seconds > 10
            || self.max_attempts == 0
            || self.max_attempts > MAX_ATTEMPTS
            || self.backoff_seconds != [10, 60, 300, 900, 3600]
            || self.concurrency == 0
            || self.concurrency > 4
            || self.disable_after_failed_events == 0
            || self.allowed_hosts.iter().any(|host| !valid_allowed_host(host))
        {
            return Err("callback settings are invalid");
        }
        Ok(())
    }

    /// Whether administrators have enabled callbacks for at least one explicit hostname.
    pub fn available(&self) -> bool {
        self.enabled && !self.allowed_hosts.is_empty() && self.validate().is_ok()
    }
}

/// Checks that a configured hostname is one exact lower-case DNS name.
fn valid_allowed_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 || host != host.to_ascii_lowercase() {
        return false;
    }
    let mut labels = host.split('.');
    labels.all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            && label.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            && label.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
    }) && host.contains('.')
}

/// Request fields accepted when creating a callback.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateRequest {
    pub url: String,
    pub expires_in: Option<u64>,
}

/// Builds the exact bytes covered by the callback HMAC.
pub fn signature_message(timestamp: &str, event_id: &str, body: &[u8]) -> Vec<u8> {
    let mut message = Vec::with_capacity(timestamp.len() + event_id.len() + body.len() + 2);
    message.extend_from_slice(timestamp.as_bytes());
    message.push(b'.');
    message.extend_from_slice(event_id.as_bytes());
    message.push(b'.');
    message.extend_from_slice(body);
    message
}

/// Uses the configured default lifetime or validates an explicit requested lifetime.
pub fn expiry_seconds(request: &CreateRequest, settings: &Settings) -> Result<u64, &'static str> {
    let seconds = request.expires_in.unwrap_or(settings.default_expiry_seconds);
    if seconds == 0 || seconds > settings.max_expiry_seconds {
        return Err("callback expiration is outside the allowed range");
    }
    Ok(seconds)
}

/// Generates a one-time 256-bit callback secret using two UUIDv4 values.
pub fn new_secret() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

/// Returns only the next permitted retry time and never extends beyond the attempt limit.
pub fn retry_at(attempt: u8, now: i64, settings: &Settings) -> Option<i64> {
    if attempt == 0 || attempt >= settings.max_attempts {
        return None;
    }
    settings
        .backoff_seconds
        .get(usize::from(attempt - 1))
        .and_then(|delay| i64::try_from(*delay).ok())
        .and_then(|delay| now.checked_add(delay))
}

/// Converts an HTTP response status into the receipt's non-sensitive status class.
pub fn status_class(status: u16) -> String {
    format!("{}xx", status / 100)
}

/// The delay a disabled callback dispatcher may wait before checking live settings again.
pub const fn disabled_wait() -> Duration {
    Duration::from_secs(300)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings {
            enabled: true,
            allowed_hosts: vec!["hooks.example.com".into()],
            ..Settings::default()
        }
    }

    #[test]
    fn settings_fail_closed_and_require_exact_lowercase_hostnames() {
        assert!(!Settings::default().available());
        let mut invalid = settings();
        invalid.allowed_hosts = vec!["*.example.com".into()];
        assert!(invalid.validate().is_err());
        invalid.allowed_hosts = vec!["Hooks.example.com".into()];
        assert!(invalid.validate().is_err());
        invalid.allowed_hosts = vec!["hooks.example.com".into()];
        assert!(invalid.available());
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn shipped_settings_file_parses() {
        let shipped = Settings::parse(include_bytes!(
            "../../../../config/notifications/callbacks.json"
        ))
        .expect("shipped callbacks.json parses");
        assert_eq!(shipped.schema_version, 1);
        assert!(!shipped.instructions.is_empty());
        // Turning callbacks on in the shipped file (with a host) must make them available.
        let mut value: serde_json::Value =
            serde_json::from_slice(include_bytes!("../../../../config/notifications/callbacks.json"))
                .unwrap();
        value["enabled"] = true.into();
        value["allowed_hosts"] = serde_json::json!(["hooks.example.com"]);
        let enabled = Settings::parse(&serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(enabled.available());
        value["unexpected"] = true.into();
        assert!(Settings::parse(&serde_json::to_vec(&value).unwrap()).is_err());
        value.as_object_mut().unwrap().remove("unexpected");
        value["schema_version"] = 2.into();
        assert!(Settings::parse(&serde_json::to_vec(&value).unwrap()).is_err());
    }

    #[test]
    fn expiration_and_retry_are_bounded() {
        let config = settings();
        assert_eq!(expiry_seconds(&CreateRequest { url: String::new(), expires_in: None }, &config), Ok(7 * 24 * 60 * 60));
        assert!(expiry_seconds(&CreateRequest { url: String::new(), expires_in: Some(0) }, &config).is_err());
        assert!(expiry_seconds(&CreateRequest { url: String::new(), expires_in: Some(31 * 24 * 60 * 60) }, &config).is_err());
        assert_eq!(retry_at(1, 100, &config), Some(110));
        assert_eq!(retry_at(5, 100, &config), Some(3700));
        assert_eq!(retry_at(6, 100, &config), None);
    }

    #[test]
    fn signature_message_binds_timestamp_event_id_and_exact_body() {
        assert_eq!(
            signature_message("1700000000", "event-1", b"{}"),
            b"1700000000.event-1.{}".to_vec()
        );
    }
}
