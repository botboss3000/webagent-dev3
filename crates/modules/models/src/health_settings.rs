//! Live model health tunables: `config/models/model-health.json` (listed in `live-files.json`),
//! read on use. An invalid edit keeps the last good version; a file that has never been readable
//! gives [`Settings::default`], which matches the shipped file.
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

pub const LIVE: &str = "config/models/model-health.json";
const MAX_BYTES: u64 = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub schema_version: u32,
    pub probe: Probe,
}

/// Automatic probe schedule, call limits and spread of the model health worker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Probe {
    /// Minutes after the failure for the first probes, in increasing order.
    pub schedule_minutes: Vec<u64>,
    /// Minutes between later probes once `schedule_minutes` is used up.
    pub repeat_minutes: u64,
    /// Hours after the failure after which automatic probes stop.
    pub window_hours: u64,
    /// Output token limit of one probe call.
    pub output_tokens: u64,
    /// Seconds one probe call may take.
    pub timeout_seconds: u64,
    /// Most probes that run at the same time.
    pub max_parallel: u64,
    /// Percent of a probe offset added as jitter at most.
    pub jitter_percent: u64,
    /// Longest jitter wait in seconds.
    pub jitter_max_seconds: u64,
}

impl Default for Probe {
    fn default() -> Self {
        Self {
            schedule_minutes: vec![5, 15, 30, 60],
            repeat_minutes: 60,
            window_hours: 24,
            output_tokens: 16,
            timeout_seconds: 60,
            max_parallel: 2,
            jitter_percent: 10,
            jitter_max_seconds: 60,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: 1,
            probe: Probe::default(),
        }
    }
}

impl Probe {
    /// Seconds after the failure for probe number `attempt` (0-based), or `None` once the
    /// window is used up. The first probes follow `schedule_minutes`; later ones add
    /// `repeat_minutes` to the last entry each time.
    #[must_use]
    pub fn offset_seconds(&self, attempt: u32) -> Option<u64> {
        let schedule = &self.schedule_minutes;
        let last = *schedule.last()?;
        let minutes = if (attempt as usize) < schedule.len() {
            schedule[attempt as usize]
        } else {
            let later = u64::from(attempt) - schedule.len() as u64 + 1;
            last.saturating_add(self.repeat_minutes.saturating_mul(later))
        };
        let offset = minutes.saturating_mul(60);
        (offset <= self.window_hours.saturating_mul(3600)).then_some(offset)
    }

    /// Most probes the worker runs at the same time (at least one).
    #[must_use]
    pub fn parallel(&self) -> usize {
        usize::try_from(self.max_parallel).unwrap_or(1).max(1)
    }

    /// Time limit of one probe call.
    #[must_use]
    pub fn timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.timeout_seconds.max(1))
    }

    /// Output token limit of one probe call.
    #[must_use]
    pub fn output_limit(&self) -> usize {
        usize::try_from(self.output_tokens).unwrap_or(16)
    }

    /// A stable extra wait up to `jitter_percent` of the probe offset, at most
    /// `jitter_max_seconds`, so models that failed together do not probe at the same second.
    #[must_use]
    pub fn jitter_seconds(&self, target: &str, since: u64, attempt: u32) -> u64 {
        let mut hash: u64 = 1_469_598_103_934_665_603;
        for byte in target
            .bytes()
            .chain(since.to_le_bytes())
            .chain(attempt.to_le_bytes())
        {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(1_099_511_628_211);
        }
        let base = self.offset_seconds(attempt).unwrap_or(0);
        let max = (base.saturating_mul(self.jitter_percent) / 100).min(self.jitter_max_seconds);
        if max == 0 {
            0
        } else {
            hash % (max + 1)
        }
    }
}

impl Settings {
    /// The live settings, the last good version after an invalid edit, or the defaults.
    #[must_use]
    pub fn live() -> Self {
        webagent_configuration::live::parsed(LIVE, MAX_BYTES, Self::parse).unwrap_or_default()
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let settings: Self = serde_json::from_slice(bytes)?;
        settings.validate()?;
        Ok(settings)
    }

    fn validate(&self) -> Result<()> {
        let p = &self.probe;
        let schedule_ok = (1..=12).contains(&p.schedule_minutes.len())
            && p.schedule_minutes
                .iter()
                .all(|minute| (1..=1440).contains(minute))
            && p.schedule_minutes.windows(2).all(|pair| pair[0] < pair[1]);
        let checks = [
            (self.schema_version == 1, "schema_version must be 1"),
            (
                schedule_ok,
                "probe.schedule_minutes must be 1-12 increasing minutes (1-1440)",
            ),
            (
                (1..=1440).contains(&p.repeat_minutes),
                "probe.repeat_minutes must be 1-1440",
            ),
            (
                (1..=168).contains(&p.window_hours),
                "probe.window_hours must be 1-168",
            ),
            (
                (1..=256).contains(&p.output_tokens),
                "probe.output_tokens must be 1-256",
            ),
            (
                (5..=600).contains(&p.timeout_seconds),
                "probe.timeout_seconds must be 5-600",
            ),
            (
                (1..=8).contains(&p.max_parallel),
                "probe.max_parallel must be 1-8",
            ),
            (p.jitter_percent <= 50, "probe.jitter_percent must be 0-50"),
            (
                p.jitter_max_seconds <= 600,
                "probe.jitter_max_seconds must be 0-600",
            ),
        ];
        if let Some((_, message)) = checks.iter().find(|(ok, _)| !ok) {
            bail!("{LIVE}: {message}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_file_and_defaults_are_valid_and_unknown_fields_are_refused() {
        let shipped = include_bytes!("../../../../config/models/model-health.json");
        Settings::parse(shipped).unwrap();
        let defaults = Settings::default();
        let mut value = serde_json::to_value(&defaults).unwrap();
        assert_eq!(
            Settings::parse(&serde_json::to_vec(&value).unwrap()).unwrap(),
            defaults
        );
        assert_eq!(defaults.probe.output_tokens, 16);
        assert_eq!(defaults.probe.max_parallel, 2);
        value["probe"]["unknown"] = 1.into();
        assert!(Settings::parse(&serde_json::to_vec(&value).unwrap()).is_err());
    }

    #[test]
    fn invalid_ranges_and_schedules_are_rejected() {
        let mut settings = Settings::default();
        settings.schema_version = 2;
        assert!(settings.validate().is_err());
        let mut settings = Settings::default();
        settings.probe.schedule_minutes = vec![5, 5];
        assert!(settings.validate().is_err());
        let mut settings = Settings::default();
        settings.probe.schedule_minutes = vec![0];
        assert!(settings.validate().is_err());
        let mut settings = Settings::default();
        settings.probe.max_parallel = 9;
        assert!(settings.validate().is_err());
        let mut settings = Settings::default();
        settings.probe.timeout_seconds = 1;
        assert!(settings.validate().is_err());
    }

    #[test]
    fn a_configured_schedule_and_jitter_drive_the_probe_times() {
        let probe = Probe {
            schedule_minutes: vec![1, 4],
            repeat_minutes: 10,
            window_hours: 1,
            jitter_percent: 50,
            jitter_max_seconds: 10,
            ..Probe::default()
        };
        assert_eq!(probe.offset_seconds(0), Some(60));
        assert_eq!(probe.offset_seconds(1), Some(240));
        assert_eq!(probe.offset_seconds(2), Some(14 * 60));
        assert_eq!(probe.offset_seconds(3), Some(24 * 60));
        assert_eq!(probe.offset_seconds(5), Some(44 * 60));
        assert_eq!(probe.offset_seconds(6), Some(54 * 60));
        assert_eq!(probe.offset_seconds(7), None);
        assert!(probe.jitter_seconds("target", 1, 0) <= 10);
    }

    #[test]
    fn configured_call_limits_reach_the_worker() {
        let defaults = Probe::default();
        assert_eq!(defaults.parallel(), 2);
        assert_eq!(defaults.timeout(), std::time::Duration::from_secs(60));
        assert_eq!(defaults.output_limit(), 16);
        let tuned = Probe {
            max_parallel: 5,
            timeout_seconds: 120,
            output_tokens: 24,
            ..Probe::default()
        };
        assert_eq!(tuned.parallel(), 5);
        assert_eq!(tuned.timeout(), std::time::Duration::from_secs(120));
        assert_eq!(tuned.output_limit(), 24);
    }
}
