//! Running Browser Control limits from the live `browser-limits.json`, and the oldest Browser
//! Extension version the server still serves.
use anyhow::{bail, Result};
use serde_json::Value;

/// Live limits file, relative to the checkout.
pub const LIVE_LIMITS: &str = "config/browser/browser-limits.json";
const MAX_BYTES: u64 = 16 * 1024;

/// What one person may load through the server with the browser on an agent's Browser page
/// (docs/browser-page.md): a burst of requests and then a steady pace, for all websites together
/// and for each one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageLimits {
    pub requests_burst: u32,
    pub requests_per_second: u32,
    pub site_burst: u32,
    pub site_per_second: u32,
    /// Live connections (WebSockets) open at once.
    pub live_connections: usize,
    pub bytes_per_day: u64,
}

impl Default for PageLimits {
    fn default() -> Self {
        Self {
            requests_burst: 600,
            requests_per_second: 30,
            site_burst: 250,
            site_per_second: 12,
            live_connections: 12,
            bytes_per_day: 3072 * MEGABYTE,
        }
    }
}

const MEGABYTE: u64 = 1024 * 1024;

/// What several visitors may load together: from one client address, with one agent, or all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharedLimits {
    pub requests_per_second: u32,
    pub live_connections: usize,
    pub bytes_per_day: u64,
}

impl SharedLimits {
    const fn of(requests_per_second: u32, live_connections: usize, megabytes: u64) -> Self {
        Self {
            requests_per_second,
            live_connections,
            bytes_per_day: megabytes * MEGABYTE,
        }
    }

    fn parse(value: &Value) -> Result<Self> {
        only(
            value,
            &[
                "requests_per_second",
                "live_connections",
                "megabytes_per_day",
            ],
        )?;
        let number = |key, max| bounded(value, key, 1, max);
        Ok(Self::of(
            u32::try_from(number("requests_per_second", 5000)?)?,
            usize::try_from(number("live_connections", 250)?)?,
            number("megabytes_per_day", 10_000_000)?,
        ))
    }
}

/// The same browser for people without an account (docs/browser-visitors.md): tighter for each,
/// and together too, since anybody can become a new visitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisitorLimits {
    pub each: PageLimits,
    pub address: SharedLimits,
    pub agent: SharedLimits,
    pub all: SharedLimits,
    /// The visitors of all agents of one owner, who pays for them.
    pub owner_bytes_per_day: u64,
}

impl Default for VisitorLimits {
    fn default() -> Self {
        Self {
            each: PageLimits {
                requests_burst: 200,
                requests_per_second: 10,
                site_burst: 120,
                site_per_second: 6,
                live_connections: 3,
                bytes_per_day: 200 * MEGABYTE,
            },
            address: SharedLimits::of(20, 8, 600),
            agent: SharedLimits::of(60, 40, 5_000),
            all: SharedLimits::of(150, 120, 20_000),
            owner_bytes_per_day: 10_000 * MEGABYTE,
        }
    }
}

impl VisitorLimits {
    fn parse(value: &Value) -> Result<Self> {
        only(
            value,
            &["each", "address", "agent", "all", "owner_megabytes_per_day"],
        )?;
        Ok(Self {
            each: PageLimits::parse(&value["each"])?,
            address: SharedLimits::parse(&value["address"])?,
            agent: SharedLimits::parse(&value["agent"])?,
            all: SharedLimits::parse(&value["all"])?,
            owner_bytes_per_day: bounded(value, "owner_megabytes_per_day", 1, 10_000_000)?
                * MEGABYTE,
        })
    }
}

/// Refuses anything but an object with keys of `keys`.
fn only(value: &Value, keys: &[&str]) -> Result<()> {
    let known = value
        .as_object()
        .is_some_and(|object| object.keys().all(|key| keys.contains(&key.as_str())));
    if !known {
        bail!("Unknown browser page limit");
    }
    Ok(())
}

impl PageLimits {
    fn parse(value: &Value) -> Result<Self> {
        const KEYS: [&str; 6] = [
            "requests_burst",
            "requests_per_second",
            "site_burst",
            "site_per_second",
            "live_connections",
            "megabytes_per_day",
        ];
        only(value, &KEYS)?;
        let number = |key, max| -> Result<u32> { Ok(u32::try_from(bounded(value, key, 1, max)?)?) };
        Ok(Self {
            requests_burst: number("requests_burst", 5000)?,
            requests_per_second: number("requests_per_second", 500)?,
            site_burst: number("site_burst", 5000)?,
            site_per_second: number("site_per_second", 500)?,
            live_connections: usize::try_from(bounded(value, "live_connections", 1, 100)?)?,
            bytes_per_day: bounded(value, "megabytes_per_day", 1, 1_000_000)? * MEGABYTE,
        })
    }
}

/// How many private browsers run at once and how long an idle one stays open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub per_app: usize,
    pub per_user: usize,
    pub idle_seconds: u64,
    pub queued_idle_seconds: u64,
    /// How long a tool call waits in the queue before it answers that the browser is busy.
    pub max_wait_seconds: u64,
    /// The oldest browser extension version that may take actions (D4); older installs are
    /// told to update.
    pub min_extension_version: (u32, u32, u32),
    pub page: PageLimits,
    pub visitors: VisitorLimits,
}

impl Default for Limits {
    /// Used when the live file cannot be read.
    fn default() -> Self {
        Self {
            per_app: 5,
            per_user: 4,
            idle_seconds: 180,
            queued_idle_seconds: 30,
            max_wait_seconds: 600,
            min_extension_version: (0, 2, 0),
            page: PageLimits::default(),
            visitors: VisitorLimits::default(),
        }
    }
}

fn bounded(value: &Value, key: &str, min: u64, max: u64) -> Result<u64> {
    match value.get(key).and_then(Value::as_u64) {
        Some(number) if (min..=max).contains(&number) => Ok(number),
        _ => bail!("{key} must be an integer from {min} to {max}"),
    }
}

impl Limits {
    /// Parses and bounds the live file; unknown keys are refused.
    ///
    /// # Errors
    /// Invalid JSON, an unknown key or a value out of range.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let value: Value = serde_json::from_slice(bytes)?;
        let Some(object) = value.as_object() else {
            bail!("Browser limits must be an object");
        };
        const KEYS: [&str; 10] = [
            "_instructions",
            "schema_version",
            "max_running_per_app",
            "max_running_per_user",
            "idle_seconds",
            "queued_idle_seconds",
            "max_wait_seconds",
            "min_extension_version",
            "page",
            "visitors",
        ];
        if object.keys().any(|key| !KEYS.contains(&key.as_str())) {
            bail!("Unknown browser limit");
        }
        if value["schema_version"] != 1 {
            bail!("schema_version must be 1");
        }
        let per_app = bounded(&value, "max_running_per_app", 1, 50)?;
        let per_user = bounded(&value, "max_running_per_user", 1, 50)?;
        let idle_seconds = bounded(&value, "idle_seconds", 30, 3600)?;
        let queued_idle_seconds = bounded(&value, "queued_idle_seconds", 10, idle_seconds)?;
        let max_wait_seconds = bounded(&value, "max_wait_seconds", 30, 3600)?;
        // Optional: a file without it keeps the default minimum.
        let min_extension_version = match value.get("min_extension_version") {
            None => Self::default().min_extension_version,
            Some(text) => text
                .as_str()
                .and_then(crate::extension_version)
                .ok_or_else(|| anyhow::anyhow!("min_extension_version must look like 0.2.0"))?,
        };
        // Optional too, for a file from before the Browser page.
        let page = match value.get("page") {
            None => PageLimits::default(),
            Some(page) => PageLimits::parse(page)?,
        };
        let visitors = match value.get("visitors") {
            None => VisitorLimits::default(),
            Some(visitors) => VisitorLimits::parse(visitors)?,
        };
        Ok(Self {
            per_app: usize::try_from(per_app)?,
            per_user: usize::try_from(per_user)?,
            idle_seconds,
            queued_idle_seconds,
            max_wait_seconds,
            min_extension_version,
            page,
            visitors,
        })
    }

    /// The live limits; the defaults when the file is missing or invalid.
    #[must_use]
    pub fn live() -> Self {
        webagent_configuration::live::parsed(LIVE_LIMITS, MAX_BYTES, Self::parse)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn shipped_file_parses() {
        // The file is live: its values may be changed on the server, within the checked range.
        let bytes = include_bytes!("../../../../config/browser/browser-limits.json");
        Limits::parse(bytes).unwrap();
    }

    #[test]
    fn refuses_out_of_range_and_unknown() {
        let base = r#"{"schema_version":1,"max_running_per_app":5,"max_running_per_user":4,"idle_seconds":180,"queued_idle_seconds":30,"max_wait_seconds":600"#;
        // The values used when no file can be read.
        assert_eq!(
            Limits::parse(format!("{base}}}").as_bytes()).unwrap(),
            Limits::default()
        );
        assert!(Limits::parse(format!("{base},\"extra\":1}}").as_bytes()).is_err());
        let zero = base.replace("\"max_running_per_user\":4", "\"max_running_per_user\":0");
        assert!(Limits::parse(format!("{zero}}}").as_bytes()).is_err());
        let slow = base.replace("\"queued_idle_seconds\":30", "\"queued_idle_seconds\":600");
        assert!(Limits::parse(format!("{slow}}}").as_bytes()).is_err());
        let newer =
            Limits::parse(format!("{base},\"min_extension_version\":\"0.3.0\"}}").as_bytes());
        assert_eq!(newer.unwrap().min_extension_version, (0, 3, 0));
        assert_eq!(
            Limits::parse(format!("{base}}}").as_bytes())
                .unwrap()
                .min_extension_version,
            (0, 2, 0)
        );
        let page = r#""page":{"requests_burst":9,"requests_per_second":8,"site_burst":7,"site_per_second":6,"live_connections":5,"megabytes_per_day":4}"#;
        let read = Limits::parse(format!("{base},{page}}}").as_bytes()).unwrap();
        assert_eq!((read.page.site_burst, read.page.live_connections), (7, 5));
        assert_eq!(read.page.bytes_per_day, 4 * 1024 * 1024);
        for wrong in [
            page.replace(":9", ":0"),
            page.replace("site_burst", "sites"),
            r#""page":3"#.to_owned(),
        ] {
            assert!(Limits::parse(format!("{base},{wrong}}}").as_bytes()).is_err());
        }
        let shared = r#"{"requests_per_second":3,"live_connections":2,"megabytes_per_day":1}"#;
        let each = page.replace("\"page\":", "\"each\":");
        let visitors = format!(
            r#""visitors":{{{each},"address":{shared},"agent":{shared},"all":{shared},"owner_megabytes_per_day":9}}"#
        );
        let read = Limits::parse(format!("{base},{visitors}}}").as_bytes()).unwrap();
        assert_eq!(read.visitors.each.site_burst, 7);
        assert_eq!(read.visitors.address, SharedLimits::of(3, 2, 1));
        assert_eq!(read.visitors.owner_bytes_per_day, 9 * MEGABYTE);
        for wrong in [
            visitors.replace("\"address\"", "\"adress\""),
            visitors.replace(":3", ":0"),
            visitors.replace(",\"owner_megabytes_per_day\":9", ""),
        ] {
            assert!(Limits::parse(format!("{base},{wrong}}}").as_bytes()).is_err());
        }
        for bad in ["\"0.3\"", "3", "\"latest\""] {
            let text = format!("{base},\"min_extension_version\":{bad}}}");
            assert!(Limits::parse(text.as_bytes()).is_err(), "{bad}");
        }
    }
}
