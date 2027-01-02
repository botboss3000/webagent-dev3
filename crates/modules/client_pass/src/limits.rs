//! The limits of website passes, kept in the access settings.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::ops::Deref;

/// The numbers a pass and what it opens are held to. Times are in seconds. They count only after
/// [`Limits::validate`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    /// The longest a pass may be valid, from `iat` to `exp`.
    pub max_lifetime_seconds: u64,
    /// How far the client's clock may be off.
    pub clock_allowance_seconds: u64,
    /// How long a widget credential lasts, counted from when its pass was made.
    pub credential_seconds: u64,
    /// Credentials one person keeps at once; a further one ends the oldest.
    pub live_credentials_per_person: u32,
    /// Accepted passes of one person in a minute.
    pub passes_per_person_per_minute: u32,
    /// People one connection may bring for the first time in a day.
    pub new_people_per_day: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_lifetime_seconds: 600,
            clock_allowance_seconds: 60,
            credential_seconds: 3600,
            live_credentials_per_person: 4,
            passes_per_person_per_minute: 20,
            new_people_per_day: 500,
        }
    }
}

/// Limits that [`Limits::validate`] found usable: the only ones a pass is checked with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ValidLimits(Limits);

impl Deref for ValidLimits {
    type Target = Limits;

    fn deref(&self) -> &Limits {
        &self.0
    }
}

/// A limit outside what the app allows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LimitsError {
    /// The named setting must lie between the two numbers.
    Range(&'static str, u64, u64),
    /// A pass could still be accepted when its credential has already ended.
    CredentialTooShort,
    /// Not the section `client_pass` of the access settings.
    Unreadable,
}

impl fmt::Display for LimitsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Range(name, min, max) => write!(f, "{name} must be {min} to {max}"),
            Self::CredentialTooShort => f.write_str(
                "credential_seconds must be more than max_lifetime_seconds and \
                 clock_allowance_seconds together",
            ),
            Self::Unreadable => f.write_str("client_pass holds an unknown or unusable setting"),
        }
    }
}

impl std::error::Error for LimitsError {}

impl Limits {
    /// The limits in the access settings `policy`; what is missing there takes the defaults.
    pub fn from_policy(policy: &Value) -> Result<ValidLimits, LimitsError> {
        let limits: Self = match policy.get("client_pass") {
            Some(section) => {
                serde_json::from_value(section.clone()).map_err(|_| LimitsError::Unreadable)?
            }
            None => Self::default(),
        };
        limits.validate()
    }

    /// Refuses a value that would weaken the pass or make it useless.
    pub fn validate(self) -> Result<ValidLimits, LimitsError> {
        for (name, value, min, max) in [
            ("max_lifetime_seconds", self.max_lifetime_seconds, 60, 600),
            (
                "clock_allowance_seconds",
                self.clock_allowance_seconds,
                0,
                60,
            ),
            ("credential_seconds", self.credential_seconds, 300, 3600),
            (
                "live_credentials_per_person",
                self.live_credentials_per_person.into(),
                1,
                16,
            ),
            (
                "passes_per_person_per_minute",
                self.passes_per_person_per_minute.into(),
                1,
                120,
            ),
            (
                "new_people_per_day",
                self.new_people_per_day.into(),
                1,
                100_000,
            ),
        ] {
            if !(min..=max).contains(&value) {
                return Err(LimitsError::Range(name, min, max));
            }
        }
        // A pass is accepted until its end plus the allowance, and its credential counts from
        // when it was made.
        if self.credential_seconds <= self.max_lifetime_seconds + self.clock_allowance_seconds {
            return Err(LimitsError::CredentialTooShort);
        }
        Ok(ValidLimits(self))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn the_shipped_limits_are_valid() {
        let valid = Limits::default().validate().unwrap();
        assert_eq!(*valid, Limits::default());
        assert_eq!(
            serde_json::from_str::<Limits>("{}").unwrap(),
            Limits::default()
        );
    }

    #[test]
    fn each_limit_holds_at_its_edges() {
        type Set = fn(&mut Limits, u64);
        let cases: [(&str, u64, u64, Set); 6] = [
            ("max_lifetime_seconds", 60, 600, |l, v| {
                l.max_lifetime_seconds = v;
            }),
            ("clock_allowance_seconds", 0, 60, |l, v| {
                l.clock_allowance_seconds = v;
            }),
            ("credential_seconds", 300, 3600, |l, v| {
                l.credential_seconds = v;
                l.max_lifetime_seconds = 60;
            }),
            ("live_credentials_per_person", 1, 16, |l, v| {
                l.live_credentials_per_person = v as u32;
            }),
            ("passes_per_person_per_minute", 1, 120, |l, v| {
                l.passes_per_person_per_minute = v as u32;
            }),
            ("new_people_per_day", 1, 100_000, |l, v| {
                l.new_people_per_day = v as u32;
            }),
        ];
        for (name, min, max, set) in cases {
            let with = |value| {
                let mut limits = Limits::default();
                set(&mut limits, value);
                limits.validate().map(drop)
            };
            let refused = Err(LimitsError::Range(name, min, max));
            assert_eq!(with(min), Ok(()), "{name}");
            assert_eq!(with(max), Ok(()), "{name}");
            assert_eq!(with(max + 1), refused, "{name}");
            if min > 0 {
                assert_eq!(with(min - 1), refused, "{name}");
            }
        }
    }

    #[test]
    fn a_credential_outlasts_every_pass_that_is_accepted() {
        let lasting = |credential_seconds| {
            let limits = Limits {
                credential_seconds,
                ..Limits::default()
            };
            limits.validate().map(drop)
        };
        assert_eq!(lasting(660), Err(LimitsError::CredentialTooShort));
        assert_eq!(lasting(661), Ok(()));
    }

    #[test]
    fn the_settings_file_is_read_and_checked() {
        let read = |section: Value| {
            Limits::from_policy(&serde_json::json!({ "client_pass": section }))
                .map(|limits| limits.passes_per_person_per_minute)
        };
        assert_eq!(read(serde_json::json!({})), Ok(20));
        assert_eq!(
            read(serde_json::json!({"passes_per_person_per_minute": 7})),
            Ok(7)
        );
        assert_eq!(
            *Limits::from_policy(&Value::Null).unwrap(),
            Limits::default()
        );
        assert!(read(serde_json::json!({"clock_allowance_seconds": 4_000_000_000_u64})).is_err());
        assert_eq!(
            read(serde_json::json!({"more": 1})),
            Err(LimitsError::Unreadable)
        );
    }

    #[test]
    fn unknown_and_negative_settings_are_refused() {
        for text in [r#"{"max_lifetime":60}"#, r#"{"credential_seconds":-1}"#] {
            assert!(serde_json::from_str::<Limits>(text).is_err(), "{text}");
        }
    }
}
