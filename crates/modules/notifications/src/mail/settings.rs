//! The live mail settings (`config/notifications/mail.json`): the submission server, the
//! sender address, the address links in mails point at, and the durable sending caps. None of
//! it is secret; the password is only in [`super::PASSWORD_FILE`].
use anyhow::{bail, Result};
use serde_json::{Map, Value};

/// Live mail settings, relative to the checkout.
pub const LIVE: &str = "config/notifications/mail.json";
const MAX_BYTES: u64 = 16 * 1024;

/// How the connection to the submission server is encrypted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tls {
    /// TLS from the first byte (usually port 465).
    Implicit,
    /// Plain greeting, then `STARTTLS` before anything else is sent (usually port 587).
    StartTls,
}

/// Durable caps on queued mail, counted from the outbox rows (a restart does not reset them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Mail from the app in any 60 seconds, except sign-in warnings (`outbox::WARNINGS`,
    /// `outbox::ADDRESS_WARNINGS` and, once that kind is added, device mails), which have only
    /// per-address caps.
    pub per_minute: i64,
    /// The same in any 24 hours.
    pub per_day: i64,
    /// Mail to one address (any account) in any hour, counted per pool: links and other mail,
    /// sign-in warnings, and warnings to a replaced or removed address each get this many.
    pub per_address_per_hour: i64,
    /// The same in any 24 hours.
    pub per_address_per_day: i64,
    /// Verification links one account may ask for in any hour.
    pub verification_per_account_per_hour: i64,
    /// Verification links one account may ask for in any 24 hours.
    pub verification_per_account_per_day: i64,
}

/// The parsed live settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub host: String,
    pub port: u16,
    pub tls: Tls,
    pub username: String,
    pub from_address: String,
    pub from_name: String,
    pub reply_to: Option<String>,
    /// `https://<host>` the links in mails open (never taken from a request's Host header).
    pub app_url: String,
    pub limits: Limits,
    /// Minutes to wait before each retry after a temporary failure; then the mail is given up.
    pub retry_minutes: Vec<i64>,
}

fn object<'a>(value: &'a Value, what: &str, keys: &[&str]) -> Result<&'a Map<String, Value>> {
    let Some(map) = value.as_object() else {
        bail!("{what} must be an object");
    };
    if let Some(unknown) = map
        .keys()
        .find(|key| !keys.contains(&key.as_str()) && key.as_str() != "_instructions")
    {
        bail!("Unknown mail setting {unknown}");
    }
    Ok(map)
}

fn text<'a>(map: &'a Map<String, Value>, key: &str, max: usize) -> Result<&'a str> {
    match map.get(key).and_then(Value::as_str) {
        Some(value) if value.len() <= max && !value.chars().any(char::is_control) => Ok(value),
        _ => bail!("{key} must be text of at most {max} characters"),
    }
}

fn number(map: &Map<String, Value>, key: &str, min: i64, max: i64) -> Result<i64> {
    match map.get(key).and_then(Value::as_i64) {
        Some(value) if (min..=max).contains(&value) => Ok(value),
        _ => bail!("{key} must be a whole number from {min} to {max}"),
    }
}

/// A host name of letters, digits, dots and dashes (no scheme, port, path or user).
fn host_ok(host: &str) -> bool {
    host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

/// `https://` and a host name, with an optional port and nothing after it.
fn app_url_ok(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let (name, port) = rest
        .split_once(':')
        .map_or((rest, None), |(name, port)| (name, Some(port)));
    host_ok(name) && port.is_none_or(|port| port.parse::<u16>().is_ok_and(|port| port > 0))
}

impl Settings {
    /// Parse and check a settings file; unknown keys and out-of-range values are refused.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let value: Value = serde_json::from_slice(bytes)?;
        let top = object(
            &value,
            "Mail settings",
            &["smtp", "app_url", "limits", "retry_minutes"],
        )?;
        let smtp = object(
            &value["smtp"],
            "smtp",
            &[
                "host",
                "port",
                "tls",
                "username",
                "from_address",
                "from_name",
                "reply_to",
            ],
        )?;
        let host = text(smtp, "host", 253)?;
        if !host.is_empty() && !host_ok(host) {
            bail!("host must be a plain host name");
        }
        let tls = match text(smtp, "tls", 16)? {
            "implicit" => Tls::Implicit,
            "starttls" => Tls::StartTls,
            _ => bail!("tls must be implicit or starttls"),
        };
        let from_address = text(smtp, "from_address", 254)?;
        let reply_to = text(smtp, "reply_to", 254)?;
        for address in [from_address, reply_to] {
            if !address.is_empty() && !super::valid_address(address) {
                bail!("from_address and reply_to must be plain email addresses");
            }
        }
        let from_name = text(smtp, "from_name", 64)?;
        if from_name.is_empty()
            || !from_name
                .bytes()
                .all(|byte| (b' '..=b'~').contains(&byte) && !b"\"\\<>".contains(&byte))
        {
            bail!("from_name must be plain printable text without quotes or angle brackets");
        }
        let app_url = top
            .get("app_url")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !app_url.is_empty() && !app_url_ok(app_url) {
            bail!("app_url must be https:// and a host name, with no path");
        }
        let limits = object(
            &value["limits"],
            "limits",
            &[
                "per_minute",
                "per_day",
                "per_address_per_hour",
                "per_address_per_day",
                "verification_per_account_per_hour",
                "verification_per_account_per_day",
            ],
        )?;
        let retry_minutes = match top.get("retry_minutes") {
            Some(Value::Array(items)) if items.len() <= 5 => items
                .iter()
                .map(|item| match item.as_i64() {
                    Some(minutes) if (1..=1440).contains(&minutes) => Ok(minutes),
                    _ => bail!("retry_minutes must hold minutes from 1 to 1440"),
                })
                .collect::<Result<Vec<_>>>()?,
            _ => bail!("retry_minutes must be a list of at most 5 waits"),
        };
        Ok(Self {
            host: host.to_owned(),
            port: u16::try_from(number(smtp, "port", 1, 65_535)?)?,
            tls,
            username: text(smtp, "username", 256)?.to_owned(),
            from_address: from_address.to_owned(),
            from_name: from_name.to_owned(),
            reply_to: (!reply_to.is_empty()).then(|| reply_to.to_owned()),
            app_url: app_url.to_owned(),
            limits: Limits {
                per_minute: number(limits, "per_minute", 1, 1_000)?,
                per_day: number(limits, "per_day", 1, 100_000)?,
                per_address_per_hour: number(limits, "per_address_per_hour", 1, 100)?,
                per_address_per_day: number(limits, "per_address_per_day", 1, 1_000)?,
                verification_per_account_per_hour: number(
                    limits,
                    "verification_per_account_per_hour",
                    1,
                    100,
                )?,
                verification_per_account_per_day: number(
                    limits,
                    "verification_per_account_per_day",
                    1,
                    1_000,
                )?,
            },
            retry_minutes,
        })
    }

    /// The live settings (last good version when the file stops validating); an error when
    /// they were never readable, which every caller treats as "not set up".
    pub fn live() -> Result<Self> {
        webagent_configuration::live::parsed(LIVE, MAX_BYTES, Self::parse)
    }

    /// Whether this server can send mail: a submission server and its user name, a sender and
    /// the link address.
    #[must_use]
    pub fn configured(&self) -> bool {
        !self.host.is_empty()
            && !self.username.is_empty()
            && !self.from_address.is_empty()
            && !self.app_url.is_empty()
    }

    /// The non-secret settings as the administrator's Mail section shows them.
    #[must_use]
    pub fn view(&self) -> Value {
        serde_json::json!({
            "configured": self.configured(),
            "host": self.host,
            "port": self.port,
            "tls": match self.tls { Tls::Implicit => "implicit", Tls::StartTls => "starttls" },
            "from_address": self.from_address,
            "app_url": self.app_url,
            "limits": {
                "per_minute": self.limits.per_minute,
                "per_day": self.limits.per_day,
                "per_address_per_hour": self.limits.per_address_per_hour,
                "per_address_per_day": self.limits.per_address_per_day,
            },
        })
    }
}
