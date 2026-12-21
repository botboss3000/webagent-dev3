//! Per-level runtime settings of one agent: run limits, the repeat and critical tool guards
//! and the model retry overlay. Saved on each capability level; a level's effective value is
//! the strictest of its own and every level above it. Unset limits mean no limit.
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Attempts per turn when no level sets them.
pub const DEFAULT_MAX_ATTEMPTS: u8 = 3;
/// Most attempts per turn a level may allow.
pub const MAX_ATTEMPTS: u8 = 10;
/// Longest wait a level may set between two model retries.
pub const MAX_RETRY_DELAY_SECONDS: u64 = 120;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RuntimeLimits {
    /// Model steps one run may take before it pauses; absent: no limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_steps: Option<u32>,
    /// Model calls one step may make without a usable reply (1-10); absent: 3.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_attempts: Option<u8>,
    /// Wall-clock seconds one run may take before it pauses; absent: no limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_run_seconds: Option<u32>,
    /// false: the repeat guard only warns (the repeated call runs). Absent: on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat_guard: Option<bool>,
    /// false: the critical tool guard only logs its verdict. Absent: on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub critical_guard: Option<bool>,
    /// Sparse model backup overlay (same fields as `config/chat/model-backup.json`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_backup: Option<Value>,
}

/// The stricter of two optional limits, where absent means no limit.
fn lower(a: Option<u32>, b: Option<u32>) -> Option<u32> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// A guard is on unless every level that names it turns it off.
fn guard_on(own: Option<bool>, upper: Option<bool>) -> Option<bool> {
    match (own, upper) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), _) | (_, Some(false)) => Some(false),
        _ => None,
    }
}

impl RuntimeLimits {
    pub fn validate(&self) -> Result<()> {
        if self.max_steps == Some(0) {
            bail!("runtime.max_steps must be at least 1 (leave it empty for no limit)");
        }
        if self
            .max_attempts
            .is_some_and(|n| n == 0 || n > MAX_ATTEMPTS)
        {
            bail!("runtime.max_attempts must be 1-{MAX_ATTEMPTS}");
        }
        if self.max_run_seconds == Some(0) {
            bail!("runtime.max_run_seconds must be at least 1 (leave it empty for no limit)");
        }
        if let Some(overlay) = &self.model_backup {
            let Some(map) = overlay.as_object() else {
                bail!("runtime.model_backup must be an object");
            };
            if let Some(delays) = map.get("retry_delays_seconds") {
                let ok = delays.as_array().is_some_and(|list| {
                    list.iter()
                        .all(|d| d.as_u64().is_some_and(|d| d <= MAX_RETRY_DELAY_SECONDS))
                });
                if !ok {
                    bail!("runtime.model_backup.retry_delays_seconds: each wait is at most {MAX_RETRY_DELAY_SECONDS} seconds");
                }
            }
        }
        Ok(())
    }

    /// This level's settings capped by the level above it (already effective): limits take the
    /// lower value, a guard stays on if either turns it on, and same-model retries take the
    /// fewer; other retry fields are this level's where set, else the upper level's.
    #[must_use]
    pub fn meet(&self, upper: &Self) -> Self {
        let model_backup = match (&self.model_backup, &upper.model_backup) {
            (Some(own), Some(up)) => {
                let mut merged = up.clone();
                if let (Some(target), Some(own)) = (merged.as_object_mut(), own.as_object()) {
                    for (key, value) in own {
                        target.insert(key.clone(), value.clone());
                    }
                    let fewer = [own.get("same_model_retries"), up.get("same_model_retries")]
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_u64)
                        .min();
                    if let Some(fewer) = fewer {
                        target.insert("same_model_retries".into(), fewer.into());
                    }
                }
                Some(merged)
            }
            (own, up) => own.clone().or_else(|| up.clone()),
        };
        Self {
            max_steps: lower(self.max_steps, upper.max_steps),
            max_attempts: lower(
                self.max_attempts.map(u32::from),
                upper.max_attempts.map(u32::from),
            )
            .and_then(|n| u8::try_from(n).ok()),
            max_run_seconds: lower(self.max_run_seconds, upper.max_run_seconds),
            repeat_guard: guard_on(self.repeat_guard, upper.repeat_guard),
            critical_guard: guard_on(self.critical_guard, upper.critical_guard),
            model_backup,
        }
    }

    /// Attempts per turn, with the built-in default when unset.
    #[must_use]
    pub fn attempts(&self) -> u8 {
        self.max_attempts.unwrap_or(DEFAULT_MAX_ATTEMPTS)
    }

    /// Whether the repeat guard holds repeated calls (false: warn only).
    #[must_use]
    pub fn repeat_guard_on(&self) -> bool {
        self.repeat_guard != Some(false)
    }

    /// Whether the critical tool guard holds unrequested critical calls (false: log only).
    #[must_use]
    pub fn critical_guard_on(&self) -> bool {
        self.critical_guard != Some(false)
    }

    /// Carries a save of the level above down to this one: a stricter upper value replaces this
    /// level's own; a looser one never flows down, and the setting is returned in `kept` when
    /// this level matched the upper level's old value. Returns whether this level changed.
    pub fn follow(&mut self, upper: &Self, upper_before: &Self, kept: &mut Vec<String>) -> bool {
        let mut changed = false;
        for (name, own, high, was) in [
            ("max_steps", &mut self.max_steps, upper.max_steps, upper_before.max_steps),
            (
                "max_run_seconds",
                &mut self.max_run_seconds,
                upper.max_run_seconds,
                upper_before.max_run_seconds,
            ),
        ] {
            changed |= follow_limit(name, own, high, was, kept);
        }
        let mut attempts = self.max_attempts.map(u32::from);
        if follow_limit(
            "max_attempts",
            &mut attempts,
            upper.max_attempts.map(u32::from),
            upper_before.max_attempts.map(u32::from),
            kept,
        ) {
            self.max_attempts = attempts.and_then(|n| u8::try_from(n).ok());
            changed = true;
        }
        for (name, own, high, was) in [
            ("repeat_guard", &mut self.repeat_guard, upper.repeat_guard, upper_before.repeat_guard),
            (
                "critical_guard",
                &mut self.critical_guard,
                upper.critical_guard,
                upper_before.critical_guard,
            ),
        ] {
            let on = |v: Option<bool>| v != Some(false);
            if on(high) && !on(*own) {
                *own = high;
                changed = true;
            } else if !on(high) && on(was) && on(*own) {
                kept.push(name.into());
            }
        }
        changed
    }
}

/// One limit following the level above: unset is the loosest value.
fn follow_limit(
    name: &str,
    own: &mut Option<u32>,
    high: Option<u32>,
    was: Option<u32>,
    kept: &mut Vec<String>,
) -> bool {
    let looser = |a: Option<u32>, b: Option<u32>| match (a, b) {
        (None, Some(_)) => true,
        (Some(a), Some(b)) => a > b,
        _ => false,
    };
    if looser(*own, high) {
        *own = high;
        return true;
    }
    if looser(high, was) && *own == was {
        kept.push(name.into());
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn meet_takes_the_strictest_value_and_keeps_guards_on() {
        let upper = RuntimeLimits {
            max_steps: Some(40),
            repeat_guard: Some(true),
            model_backup: Some(json!({"same_model_retries": 1, "jitter_percent": 10})),
            ..Default::default()
        };
        let own = RuntimeLimits {
            max_steps: Some(80),
            max_attempts: Some(5),
            repeat_guard: Some(false),
            critical_guard: Some(false),
            model_backup: Some(json!({"same_model_retries": 4, "jitter_percent": 50})),
            ..Default::default()
        };
        let effective = own.meet(&upper);
        assert_eq!(effective.max_steps, Some(40));
        assert_eq!(effective.attempts(), 5);
        assert_eq!(effective.max_run_seconds, None);
        assert!(effective.repeat_guard_on());
        assert!(!effective.critical_guard_on());
        assert_eq!(
            effective.model_backup,
            Some(json!({"same_model_retries": 1, "jitter_percent": 50}))
        );
        assert_eq!(RuntimeLimits::default().attempts(), DEFAULT_MAX_ATTEMPTS);
    }

    #[test]
    fn reductions_follow_down_and_raises_are_only_reported() {
        let before = RuntimeLimits {
            max_steps: Some(50),
            ..Default::default()
        };
        let mut lower = before.clone();
        let mut kept = Vec::new();
        let reduced = RuntimeLimits {
            max_steps: Some(20),
            repeat_guard: Some(true),
            ..Default::default()
        };
        assert!(lower.follow(&reduced, &before, &mut kept));
        assert_eq!(lower.max_steps, Some(20));
        assert!(kept.is_empty());
        let raised = RuntimeLimits {
            max_steps: None,
            repeat_guard: Some(false),
            ..Default::default()
        };
        assert!(!lower.follow(&raised, &reduced, &mut kept));
        assert_eq!(lower.max_steps, Some(20));
        assert!(lower.repeat_guard_on());
        assert_eq!(kept, vec!["max_steps".to_string(), "repeat_guard".to_string()]);
    }

    #[test]
    fn validation_bounds_attempts_and_retry_waits() {
        let attempts = |n| RuntimeLimits {
            max_attempts: Some(n),
            ..Default::default()
        };
        assert!(attempts(10).validate().is_ok());
        assert!(attempts(11).validate().is_err());
        assert!(attempts(0).validate().is_err());
        let waits = |w: u64| RuntimeLimits {
            model_backup: Some(json!({"retry_delays_seconds": [2, w]})),
            ..Default::default()
        };
        assert!(waits(120).validate().is_ok());
        assert!(waits(121).validate().is_err());
    }
}
