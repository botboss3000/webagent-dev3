//! Shared model health: one active/inactive record per model target, with the pure failure rules
//! and probe schedule. Records hold no credentials and live in the shared application database.
use crate::model_selection::{Candidate, FailureKind};
use crate::storage::{Repository, RuntimeStorage};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

/// A model stays scheduled for probes up to this long after it became inactive.
pub const PROBE_WINDOW_SECONDS: u64 = 24 * 3600;
const TARGET_SEPARATOR: char = '\u{1f}';

/// Why a model is inactive. Only the provider's own model health, never a billing or plan refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthReason {
    QuotaExhausted,
    InvalidCredentials,
    ModelUnavailable,
    Transient,
}

impl HealthReason {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::QuotaExhausted => "quota_exhausted",
            Self::InvalidCredentials => "invalid_credentials",
            Self::ModelUnavailable => "model_unavailable",
            Self::Transient => "transient",
        }
    }
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "quota_exhausted" => Some(Self::QuotaExhausted),
            "invalid_credentials" => Some(Self::InvalidCredentials),
            "model_unavailable" => Some(Self::ModelUnavailable),
            "transient" => Some(Self::Transient),
            _ => None,
        }
    }
}

/// The shared record key of an own model: its connection plus upstream model. A catalog model
/// has one global record, shared by every user.
#[must_use]
pub fn own_target(connection_id: &str, upstream_model: &str) -> String {
    format!("own{TARGET_SEPARATOR}{connection_id}{TARGET_SEPARATOR}{upstream_model}")
}

#[must_use]
pub fn candidate_target(candidate: &Candidate) -> String {
    if candidate.platform.is_some() {
        format!("catalog{TARGET_SEPARATOR}{}", candidate.entry_id)
    } else {
        own_target(&candidate.connection_id, &candidate.upstream_model)
    }
}

/// Whether a failed call of `kind` makes its model inactive. Quota used up, a refused key and a
/// missing model mark at once; a temporary error only after its same-model retries are used up.
/// Malformed requests, policy refusals, context limits, cancels and protocol errors never do.
#[must_use]
pub fn failure_health_reason(kind: FailureKind, retries_exhausted: bool) -> Option<HealthReason> {
    match kind {
        FailureKind::QuotaExhausted => Some(HealthReason::QuotaExhausted),
        FailureKind::InvalidCredentials => Some(HealthReason::InvalidCredentials),
        FailureKind::ModelUnavailable => Some(HealthReason::ModelUnavailable),
        FailureKind::Transient if retries_exhausted => Some(HealthReason::Transient),
        _ => None,
    }
}

/// Seconds after the failure for probe number `attempt` (0-based): 5, 15, 30 and 60 minutes,
/// then hourly up to 24 hours. `None` once the window is used up.
#[must_use]
pub fn probe_offset(attempt: u32) -> Option<u64> {
    let offset = match attempt {
        0 => 300,
        1 => 900,
        2 => 1800,
        n => 3600 * u64::from(n - 2),
    };
    (offset <= PROBE_WINDOW_SECONDS).then_some(offset)
}

#[must_use]
pub fn next_probe_at(since: u64, attempt: u32) -> Option<u64> {
    probe_offset(attempt).map(|offset| since.saturating_add(offset))
}

#[must_use]
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

/// One model target's health. No credentials belong here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthRecord {
    pub target: String,
    pub active: bool,
    #[serde(default)]
    pub reason: Option<HealthReason>,
    pub since: u64,
    /// Automatic probes already attempted in this outage.
    pub attempts: u32,
    #[serde(default)]
    pub next_probe_at: Option<u64>,
    #[serde(default)]
    pub last_check_at: Option<u64>,
    #[serde(default)]
    pub lease_until: Option<u64>,
    #[serde(default)]
    pub lease_owner: Option<String>,
    pub version: u64,
}

impl HealthRecord {
    #[must_use]
    pub fn failed_at(target: impl Into<String>, reason: HealthReason, at: u64) -> Self {
        let target = target.into();
        Self {
            target,
            active: false,
            reason: Some(reason),
            since: at,
            attempts: 0,
            next_probe_at: next_probe_at(at, 0),
            last_check_at: None,
            lease_until: None,
            lease_owner: None,
            version: 1,
        }
    }

    /// Record a new failure: inactive at once, with a fresh probe schedule from this failure.
    pub fn record_failure(&mut self, reason: HealthReason, at: u64) {
        self.active = false;
        self.reason = Some(reason);
        self.since = at;
        self.attempts = 0;
        self.next_probe_at = next_probe_at(at, 0);
        self.lease_until = None;
        self.lease_owner = None;
        self.version = self.version.saturating_add(1);
    }

    /// Apply a probe that succeeded, only when it still checks `expected_version`.
    pub fn probe_succeeded(&mut self, at: u64, expected_version: u64) -> bool {
        if self.version != expected_version {
            return false;
        }
        self.active = true;
        self.reason = None;
        self.since = at;
        self.attempts = 0;
        self.next_probe_at = None;
        self.last_check_at = Some(at);
        self.lease_until = None;
        self.lease_owner = None;
        self.version = self.version.saturating_add(1);
        true
    }

    /// Apply a failed probe, only when it still checks `expected_version`. A manual check does
    /// not move the automatic schedule.
    pub fn probe_failed(&mut self, at: u64, expected_version: u64, manual: bool) -> bool {
        if self.version != expected_version || self.active {
            return false;
        }
        self.last_check_at = Some(at);
        self.lease_until = None;
        self.lease_owner = None;
        if !manual {
            self.attempts = self.attempts.saturating_add(1);
            self.next_probe_at = next_probe_at(self.since, self.attempts);
        }
        self.version = self.version.saturating_add(1);
        true
    }
}

/// Keep only active candidates in their ladder order. When every candidate is inactive, the
/// ladder stays as it is so the run keeps the existing wait and Resume path.
pub fn retain_active_candidates(candidates: &mut Vec<Candidate>, inactive: &BTreeSet<String>) {
    let original = candidates.clone();
    candidates.retain(|candidate| !inactive.contains(&candidate_target(candidate)));
    if candidates.is_empty() {
        *candidates = original;
    }
}

const TABLE: &str = "CREATE TABLE IF NOT EXISTS model_health(\
    target TEXT PRIMARY KEY,\
    active INTEGER NOT NULL,\
    reason TEXT,\
    since INTEGER NOT NULL,\
    attempts INTEGER NOT NULL,\
    next_probe_at INTEGER,\
    last_check_at INTEGER,\
    lease_until INTEGER,\
    lease_owner TEXT,\
    version INTEGER NOT NULL)";

const SELECT: &str = "SELECT target,active,reason,since,attempts,next_probe_at,last_check_at,lease_until,lease_owner,version FROM model_health";

fn row_record(row: &sqlx::sqlite::SqliteRow) -> Result<HealthRecord> {
    let active: i64 = row.try_get("active")?;
    let reason: Option<String> = row.try_get("reason")?;
    let opt_u64 = |name: &str| -> Result<Option<u64>> {
        let value: Option<i64> = row.try_get(name)?;
        Ok(value.and_then(|v| u64::try_from(v).ok()))
    };
    Ok(HealthRecord {
        target: row.try_get("target")?,
        active: active != 0,
        reason: reason.as_deref().and_then(HealthReason::parse),
        since: u64::try_from(row.try_get::<i64, _>("since")?).unwrap_or(0),
        attempts: u32::try_from(row.try_get::<i64, _>("attempts")?).unwrap_or(0),
        next_probe_at: opt_u64("next_probe_at")?,
        last_check_at: opt_u64("last_check_at")?,
        lease_until: opt_u64("lease_until")?,
        lease_owner: row.try_get("lease_owner")?,
        version: u64::try_from(row.try_get::<i64, _>("version")?).unwrap_or(0),
    })
}

fn sql_u64(value: u64) -> Option<i64> {
    i64::try_from(value).ok()
}

impl<C: RuntimeStorage> Repository<'_, C> {
    async fn ensure_model_health(&self) -> Result<()> {
        sqlx::query(TABLE).execute(self.models_pool()).await?;
        Ok(())
    }

    /// One target's health record, if it was ever written.
    pub async fn model_health(&self, target: &str) -> Result<Option<HealthRecord>> {
        self.ensure_model_health().await?;
        let row = sqlx::query(&format!("{SELECT} WHERE target=?"))
            .bind(target)
            .fetch_optional(self.models_pool())
            .await?;
        row.as_ref().map(row_record).transpose()
    }

    /// Every inactive model target, for the shared picker.
    pub async fn inactive_model_targets(&self) -> Result<BTreeSet<String>> {
        self.ensure_model_health().await?;
        let rows: Vec<String> =
            sqlx::query_scalar("SELECT target FROM model_health WHERE active=0")
                .fetch_all(self.models_pool())
                .await?;
        Ok(rows.into_iter().collect())
    }

    /// Record a model failure and return the saved record. A new failure on an inactive target
    /// starts a fresh schedule and advances the version, so an older probe result cannot clear it.
    pub async fn record_model_failure(
        &self,
        target: &str,
        reason: HealthReason,
        at: u64,
    ) -> Result<HealthRecord> {
        self.ensure_model_health().await?;
        let mut tx = self.models_pool().begin_with("BEGIN IMMEDIATE").await?;
        let existing = sqlx::query(&format!("{SELECT} WHERE target=?"))
            .bind(target)
            .fetch_optional(&mut *tx)
            .await?
            .as_ref()
            .map(row_record)
            .transpose()?;
        let record = match existing {
            Some(mut record) => {
                record.record_failure(reason, at);
                record
            }
            None => HealthRecord::failed_at(target, reason, at),
        };
        sqlx::query(
            "INSERT INTO model_health(target,active,reason,since,attempts,next_probe_at,last_check_at,lease_until,lease_owner,version) \
             VALUES(?,?,?,?,?,?,?,?,?,?) \
             ON CONFLICT(target) DO UPDATE SET active=excluded.active,reason=excluded.reason,since=excluded.since,\
             attempts=excluded.attempts,next_probe_at=excluded.next_probe_at,last_check_at=excluded.last_check_at,\
             lease_until=excluded.lease_until,lease_owner=excluded.lease_owner,version=excluded.version",
        )
        .bind(&record.target)
        .bind(i64::from(record.active))
        .bind(record.reason.map(HealthReason::as_str))
        .bind(sql_u64(record.since))
        .bind(i64::from(record.attempts))
        .bind(record.next_probe_at.and_then(sql_u64))
        .bind(record.last_check_at.and_then(sql_u64))
        .bind(record.lease_until.and_then(sql_u64))
        .bind(record.lease_owner.as_deref())
        .bind(sql_u64(record.version))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(record)
    }

    /// Drop one target's record.
    pub async fn clear_model_health(&self, target: &str) -> Result<()> {
        self.ensure_model_health().await?;
        sqlx::query("DELETE FROM model_health WHERE target=?")
            .bind(target)
            .execute(self.models_pool())
            .await?;
        Ok(())
    }

    /// Drop every own-model record of a connection whose key, transport, owner or revocation
    /// changed, or that was deleted.
    pub async fn clear_connection_health(&self, connection_id: &str) -> Result<()> {
        self.ensure_model_health().await?;
        let prefix = format!("own{TARGET_SEPARATOR}{connection_id}{TARGET_SEPARATOR}");
        sqlx::query("DELETE FROM model_health WHERE substr(target,1,length(?))=?")
            .bind(&prefix)
            .bind(&prefix)
            .execute(self.models_pool())
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_is_5_15_30_60_minutes_then_hourly_until_24_hours() {
        assert_eq!(probe_offset(0), Some(300));
        assert_eq!(probe_offset(1), Some(900));
        assert_eq!(probe_offset(2), Some(1800));
        assert_eq!(probe_offset(3), Some(3600));
        assert_eq!(probe_offset(4), Some(7200));
        assert_eq!(probe_offset(26), Some(86_400));
        assert_eq!(probe_offset(27), None);
        let since = 1_000_000;
        assert_eq!(next_probe_at(since, 0), Some(since + 300));
        assert_eq!(next_probe_at(since, 26), Some(since + 86_400));
        assert_eq!(next_probe_at(since, 27), None);
    }

    #[test]
    fn only_provider_failures_mark_a_model_and_transient_waits_for_retries() {
        assert_eq!(
            failure_health_reason(FailureKind::QuotaExhausted, false),
            Some(HealthReason::QuotaExhausted)
        );
        assert_eq!(
            failure_health_reason(FailureKind::InvalidCredentials, false),
            Some(HealthReason::InvalidCredentials)
        );
        assert_eq!(
            failure_health_reason(FailureKind::ModelUnavailable, false),
            Some(HealthReason::ModelUnavailable)
        );
        assert_eq!(failure_health_reason(FailureKind::Transient, false), None);
        assert_eq!(
            failure_health_reason(FailureKind::Transient, true),
            Some(HealthReason::Transient)
        );
        for kind in [
            FailureKind::MalformedRequest,
            FailureKind::ContextLimit,
            FailureKind::Cancelled,
            FailureKind::PolicyRejected,
            FailureKind::Protocol,
        ] {
            assert_eq!(failure_health_reason(kind, true), None, "{kind:?}");
        }
    }

    #[test]
    fn a_failed_probe_keeps_the_schedule_and_a_manual_check_does_not_move_it() {
        let mut record = HealthRecord::failed_at("own\u{1f}c\u{1f}m", HealthReason::Transient, 100);
        let version = record.version;
        // A stale probe result cannot clear a later failure.
        assert!(!record.probe_succeeded(200, version - 1));
        assert!(!record.active);
        assert!(record.probe_failed(150, version, false));
        assert_eq!(record.version, version + 1);
        assert_eq!(record.attempts, 1);
        assert_eq!(record.next_probe_at, Some(100 + 900));
        let version = record.version;
        assert!(record.probe_failed(170, version, true));
        assert_eq!(record.attempts, 1);
        assert_eq!(record.next_probe_at, Some(100 + 900));
        let version = record.version;
        assert!(record.probe_succeeded(500, version));
        assert!(record.active);
        assert_eq!(record.reason, None);
        assert_eq!(record.next_probe_at, None);
    }

    #[tokio::test]
    async fn failure_records_are_shared_and_cleared_with_the_connection() {
        use crate::storage::fixtures::Fixture;
        let f = Fixture::new().await;
        let repo = f.repo();
        assert!(repo.inactive_model_targets().await.unwrap().is_empty());
        let target = own_target("connection", "model-a");
        let record = repo
            .record_model_failure(&target, HealthReason::QuotaExhausted, 1000)
            .await
            .unwrap();
        assert!(!record.active);
        assert_eq!(record.version, 1);
        assert_eq!(
            repo.model_health(&target).await.unwrap(),
            Some(record.clone())
        );
        assert!(repo
            .inactive_model_targets()
            .await
            .unwrap()
            .contains(&target));
        let again = repo
            .record_model_failure(&target, HealthReason::InvalidCredentials, 2000)
            .await
            .unwrap();
        assert_eq!(again.version, 2);
        assert_eq!(again.since, 2000);
        assert_eq!(again.reason, Some(HealthReason::InvalidCredentials));
        repo.clear_connection_health("connection").await.unwrap();
        assert!(repo.inactive_model_targets().await.unwrap().is_empty());
    }

    #[test]
    fn the_picker_skips_inactive_models_and_keeps_the_ladder_when_none_is_active() {
        let candidate = |entry: &str, connection: &str, upstream: &str| -> Candidate {
            serde_json::from_value(serde_json::json!({
                "entry_id": entry,
                "entry_revision": 1,
                "connection_id": connection,
                "connection_revision": 1,
                "credential_ref": "credential",
                "transport": "openai_subscription",
                "upstream_model": upstream
            }))
            .unwrap()
        };
        let ladder = || {
            vec![
                candidate("a", "connection-a", "same"),
                candidate("b", "connection-b", "same"),
                candidate("c", "connection-c", "same"),
            ]
        };
        let mut candidates = ladder();
        let inactive = BTreeSet::from([
            own_target("connection-a", "same"),
            own_target("connection-b", "same"),
        ]);
        retain_active_candidates(&mut candidates, &inactive);
        assert_eq!(
            candidates
                .iter()
                .map(|c| c.entry_id.as_str())
                .collect::<Vec<_>>(),
            vec!["c"]
        );
        // Every model inactive: the ladder stays for the existing wait and Resume path.
        let mut candidates = ladder();
        let all = BTreeSet::from([
            own_target("connection-a", "same"),
            own_target("connection-b", "same"),
            own_target("connection-c", "same"),
        ]);
        retain_active_candidates(&mut candidates, &all);
        assert_eq!(
            candidates
                .iter()
                .map(|c| c.entry_id.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "b", "c"]
        );
    }

    #[test]
    fn own_targets_separate_connection_and_upstream_model() {
        assert_ne!(
            own_target("connection-a", "model"),
            own_target("connection-b", "model")
        );
        assert_ne!(
            own_target("connection-a", "model-a"),
            own_target("connection-a", "model-b")
        );
        assert_eq!(
            own_target("connection-a", "model"),
            own_target("connection-a", "model")
        );
    }
}
