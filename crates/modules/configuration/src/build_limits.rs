//! The build broker's limits (`config/system/build-limits.json`), with the bounds of `BUILD_LIMITS` in
//! `build-service/host.py`: the broker ignores a value out of range, so saving one is refused.
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;

pub const LIVE: &str = "config/system/build-limits.json";

/// Each limit with its lowest and highest value: minutes, or a number of runs or audits for the last two.
const LIMITS: [(&str, u64, u64); 5] = [
    ("check_compile_minutes", 10, 60),
    ("audit_minutes", 5, 60),
    ("audit_extra_minutes", 0, 30),
    ("audit_tries", 1, 10),
    ("audit_pause_failures", 2, 100),
];

/// The limits that count runs or audits; the others are minutes.
const COUNTS: [&str; 2] = ["audit_tries", "audit_pause_failures"];

/// Reject unknown keys and anything but whole numbers within the bounds. A missing limit is the broker's default.
pub fn validate(value: &Value) -> Result<()> {
    let object = value
        .as_object()
        .context("Configuration must be an object")?;
    for (key, limit) in object.iter().filter(|(key, _)| *key != "_instructions") {
        let Some((_, low, high)) = LIMITS.iter().find(|(name, ..)| name == key) else {
            bail!("Unknown build limit {key}");
        };
        let unit = if COUNTS.contains(&key.as_str()) {
            "a whole number"
        } else {
            "whole minutes"
        };
        ensure!(
            limit
                .as_u64()
                .is_some_and(|limit| (*low..=*high).contains(&limit)),
            "{key} must be {unit} from {low} to {high}"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn build_limits_are_whole_numbers_within_their_bounds() {
        for good in [
            json!({}),
            json!({"_instructions": "x", "check_compile_minutes": 10, "audit_minutes": 60}),
            json!({"audit_extra_minutes": 0}),
            json!({"audit_tries": 1, "audit_pause_failures": 100}),
        ] {
            validate(&good).unwrap();
        }
        for bad in [
            json!([]),
            json!({"audit_minutes": 500}),
            json!({"audit_minutes": 4}),
            json!({"audit_extra_minutes": 31}),
            json!({"audit_tries": 0}),
            json!({"audit_pause_failures": 1}),
            json!({"check_compile_minutes": 9}),
            json!({"check_compile_minutes": 20.5}),
            json!({"check_compile_minutes": "20"}),
            json!({"other": 20}),
        ] {
            assert!(validate(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_refused_count_is_not_called_minutes() {
        let said = |value| validate(&value).unwrap_err().to_string();
        assert_eq!(
            said(json!({"audit_tries": 0})),
            "audit_tries must be a whole number from 1 to 10"
        );
        assert_eq!(
            said(json!({"audit_pause_failures": 1})),
            "audit_pause_failures must be a whole number from 2 to 100"
        );
        assert_eq!(
            said(json!({"audit_minutes": 4})),
            "audit_minutes must be whole minutes from 5 to 60"
        );
    }
}
