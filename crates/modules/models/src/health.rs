//! Shared model health: one active/inactive record per model target, with the pure failure rules
//! and probe schedule. Records hold no credentials and live in the shared application database.
use crate::model_selection::{Candidate, FailureKind};
use crate::storage::{Repository, RuntimeStorage};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::collections::{BTreeMap, BTreeSet};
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

/// A stable extra wait of up to 10 % of the probe offset (at most 60 s), so many models that
/// failed together do not all probe at the same second.
#[must_use]
pub fn probe_jitter(target: &str, since: u64, attempt: u32) -> u64 {
    let mut hash: u64 = 1_469_598_103_934_665_603;
    for byte in target
        .bytes()
        .chain(since.to_le_bytes())
        .chain(attempt.to_le_bytes())
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(1_099_511_628_211);
    }
    let base = probe_offset(attempt).unwrap_or(0);
    let max = (base / 10).min(60);
    if max == 0 {
        0
    } else {
        hash % (max + 1)
    }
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

    /// Every target in the published roster of a non-stopped agent, including catalog backups,
    /// with the candidate needed to probe it.
    pub async fn probe_targets(&self) -> Result<Vec<(String, Candidate)>> {
        let agents: Vec<String> = sqlx::query_scalar("SELECT id FROM agent_directory ORDER BY id")
            .fetch_all(self.app_pool)
            .await?;
        let mut found: BTreeMap<String, Candidate> = BTreeMap::new();
        let mut add = |catalog: &crate::model_selection::Catalog,
                       agent: &str,
                       id: &str,
                       found: &mut BTreeMap<String, Candidate>| {
            let Some(entry) = catalog.entries.get(id) else {
                return;
            };
            let Some(connection) = catalog.connections.get(&entry.connection_id) else {
                return;
            };
            if entry.revision == 0
                || connection.revision == 0
                || connection.revoked
                || !entry.allowed_agents.contains(agent)
                || !connection.allowed_agents.contains(agent)
            {
                return;
            }
            let platform = catalog.platform_sources.get(id).cloned();
            let candidate = Candidate {
                retired_limits: Default::default(),
                default_effort: None,
                platform,
                entry_id: id.to_owned(),
                entry_revision: entry.revision,
                connection_id: connection.id.clone(),
                connection_revision: connection.revision,
                connection_owner_id: connection.owner_id.clone(),
                credential_ref: connection.credential_ref.clone(),
                transport: connection.transport.clone(),
                upstream_model: entry.upstream_model.clone(),
                vision: entry.capabilities.contains("vision"),
                bridge_clients: entry.bridge_clients.clone(),
                bridge_route: entry.bridge_route.clone(),
                auto_resume_on_usage_reset: entry.auto_resume_on_usage_reset,
            };
            found
                .entry(candidate_target(&candidate))
                .or_insert(candidate);
        };
        for agent in agents {
            if self.storage.agent_stopped(&agent).await? {
                continue;
            }
            let Ok(catalog) = self.agent_model_catalog(&agent).await else {
                continue;
            };
            let Some(roster) = catalog.agent_models.get(&agent).cloned() else {
                continue;
            };
            for id in &roster.entry_ids {
                add(&catalog, &agent, id, &mut found);
                if let Some(pin) = catalog.platform_sources.get(id) {
                    for backup in &pin.entry.backups {
                        let backup_id = crate::account_catalog::platform_id(backup);
                        add(&catalog, &agent, &backup_id, &mut found);
                    }
                }
            }
        }
        Ok(found.into_iter().collect())
    }

    /// Inactive targets whose next probe is due, with the target's jitter applied.
    pub async fn due_probes(&self, at: u64) -> Result<Vec<HealthRecord>> {
        self.ensure_model_health().await?;
        let rows = sqlx::query(&format!(
            "{SELECT} WHERE active=0 AND next_probe_at IS NOT NULL"
        ))
        .fetch_all(self.models_pool())
        .await?;
        let mut due = Vec::new();
        for row in &rows {
            let record = row_record(row)?;
            let Some(next) = record.next_probe_at else {
                continue;
            };
            let when =
                next.saturating_add(probe_jitter(&record.target, record.since, record.attempts));
            if when <= at {
                due.push(record);
            }
        }
        Ok(due)
    }

    /// Take the server-wide probe worker lease: true for the holder, and for any worker once
    /// the lease has expired.
    pub async fn acquire_probe_worker(&self, owner: &str, at: u64, ttl: u64) -> Result<bool> {
        self.ensure_model_health().await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS model_health_worker(id INTEGER PRIMARY KEY CHECK(id=1),owner TEXT NOT NULL,lease_until INTEGER NOT NULL)")
            .execute(self.models_pool())
            .await?;
        sqlx::query(
            "INSERT OR IGNORE INTO model_health_worker(id,owner,lease_until) VALUES(1,'',0)",
        )
        .execute(self.models_pool())
        .await?;
        let result = sqlx::query("UPDATE model_health_worker SET owner=?,lease_until=? WHERE id=1 AND (owner=? OR lease_until<=?)")
            .bind(owner)
            .bind(sql_u64(at.saturating_add(ttl)))
            .bind(owner)
            .bind(sql_u64(at))
            .execute(self.models_pool())
            .await?;
        Ok(result.rows_affected() == 1)
    }

    /// Claim one target for a probe: only one probe at a time per target, and only when its
    /// version still matches the failure the probe is for.
    pub async fn claim_probe(
        &self,
        target: &str,
        expected_version: u64,
        owner: &str,
        at: u64,
        lease_until: u64,
    ) -> Result<bool> {
        self.ensure_model_health().await?;
        let result = sqlx::query(
            "UPDATE model_health SET lease_owner=?,lease_until=? WHERE target=? AND version=? AND active=0 AND (lease_until IS NULL OR lease_until<=?)",
        )
        .bind(owner)
        .bind(sql_u64(lease_until))
        .bind(target)
        .bind(sql_u64(expected_version))
        .bind(sql_u64(at))
        .execute(self.models_pool())
        .await?;
        Ok(result.rows_affected() == 1)
    }

    /// Apply a probe result only when it checks the record version; true when it was applied.
    pub async fn apply_probe_result(
        &self,
        target: &str,
        expected_version: u64,
        success: bool,
        manual: bool,
        at: u64,
    ) -> Result<bool> {
        self.ensure_model_health().await?;
        let mut tx = self.models_pool().begin_with("BEGIN IMMEDIATE").await?;
        let existing = sqlx::query(&format!("{SELECT} WHERE target=?"))
            .bind(target)
            .fetch_optional(&mut *tx)
            .await?
            .as_ref()
            .map(row_record)
            .transpose()?;
        let Some(mut record) = existing else {
            return Ok(false);
        };
        let applied = if success {
            record.probe_succeeded(at, expected_version)
        } else {
            record.probe_failed(at, expected_version, manual)
        };
        if !applied {
            return Ok(false);
        }
        sqlx::query(
            "UPDATE model_health SET active=?,reason=?,since=?,attempts=?,next_probe_at=?,last_check_at=?,lease_until=?,lease_owner=?,version=? WHERE target=?",
        )
        .bind(i64::from(record.active))
        .bind(record.reason.map(HealthReason::as_str))
        .bind(sql_u64(record.since))
        .bind(i64::from(record.attempts))
        .bind(record.next_probe_at.and_then(sql_u64))
        .bind(record.last_check_at.and_then(sql_u64))
        .bind(record.lease_until.and_then(sql_u64))
        .bind(record.lease_owner.as_deref())
        .bind(sql_u64(record.version))
        .bind(&record.target)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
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
        assert!(repo
            .due_probes(2000 + 300 + 60)
            .await
            .unwrap()
            .iter()
            .any(|due| due.target == target));
        assert!(repo
            .claim_probe(&target, again.version, "worker", 2300, 2400)
            .await
            .unwrap());
        assert!(!repo
            .claim_probe(&target, again.version, "other", 2300, 2400)
            .await
            .unwrap());
        assert!(repo
            .apply_probe_result(&target, again.version, true, false, 2400)
            .await
            .unwrap());
        assert!(repo.inactive_model_targets().await.unwrap().is_empty());
        // An older result cannot clear a newer failure.
        assert!(!repo
            .apply_probe_result(&target, again.version, true, false, 2500)
            .await
            .unwrap());
        let third = repo
            .record_model_failure(&target, HealthReason::QuotaExhausted, 3000)
            .await
            .unwrap();
        assert!(!repo
            .apply_probe_result(&target, third.version - 1, true, false, 3100)
            .await
            .unwrap());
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
