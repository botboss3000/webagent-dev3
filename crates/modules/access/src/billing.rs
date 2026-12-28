//! The rules of the connection to the private billing service that need neither a socket nor a
//! database: its live settings here, the form of its lines in [`wire`] and the checks of what
//! billing sends in [`messages`]. What the app keeps about billing is in `billing_link` and
//! written by `billing_store` (docs/billing.md).
pub mod messages;
pub mod wire;

use anyhow::{bail, Result};
use serde::Deserialize;

/// Live billing connection settings, relative to the checkout.
pub const LIVE: &str = "config/access/billing.json";
/// The most bytes of that file that are read.
pub const LIVE_BYTES: u64 = 16 * 1024;

/// Where the billing service's socket is and which system account must own it. No path: the
/// app runs without billing.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Absolute path of the service's socket file; null turns the connection off.
    #[serde(default)]
    pub socket_path: Option<String>,
    /// The service's system account id as the app sees it (checked on every connection).
    #[serde(default)]
    pub service_uid: Option<u32>,
    /// Seconds a request waits for its reply.
    #[serde(default = "default_timeout")]
    pub request_timeout_seconds: u64,
    /// Minutes without progress after which administrators are told.
    #[serde(default = "default_alert")]
    pub alert_after_minutes: u64,
    /// Minutes without progress after which catalog models pause for all but administrators.
    #[serde(default = "default_pause")]
    pub pause_after_minutes: u64,
}

fn default_timeout() -> u64 {
    10
}

fn default_alert() -> u64 {
    10
}

fn default_pause() -> u64 {
    60
}

impl Config {
    /// Parse and check the live file's bytes.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let config: Self = serde_json::from_slice(bytes)?;
        config.validate()?;
        Ok(config)
    }
    pub fn validate(&self) -> Result<()> {
        if !(1..=60).contains(&self.request_timeout_seconds) {
            bail!("request_timeout_seconds must be 1..=60");
        }
        for (name, minutes) in [
            ("alert_after_minutes", self.alert_after_minutes),
            ("pause_after_minutes", self.pause_after_minutes),
        ] {
            if !(1..=1440).contains(&minutes) {
                bail!("{name} must be 1..=1440");
            }
        }
        if let Some(path) = &self.socket_path {
            // A Unix socket path holds at most 107 bytes.
            if !path.starts_with('/') || path.len() > 107 || path.contains('\0') {
                bail!("socket_path must be an absolute path of at most 107 bytes");
            }
            if self.service_uid.is_none() {
                bail!("service_uid is required with a socket_path");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_needs_an_absolute_path_and_the_services_account() {
        assert_eq!(
            Config::parse(b"{}").unwrap(),
            Config {
                request_timeout_seconds: 10,
                alert_after_minutes: 10,
                pause_after_minutes: 60,
                ..Config::default()
            }
        );
        Config::parse(br#"{"socket_path":"/runtime/billing/billing.sock","service_uid":998}"#)
            .unwrap();
        for bad in [
            &br#"{"socket_path":"/run/b.sock"}"#[..],
            br#"{"socket_path":"run/b.sock","service_uid":1}"#,
            br#"{"request_timeout_seconds":0}"#,
            br#"{"alert_after_minutes":0}"#,
            br#"{"pause_after_minutes":1441}"#,
            br#"{"other":1}"#,
        ] {
            assert!(Config::parse(bad).is_err());
        }
    }
}
