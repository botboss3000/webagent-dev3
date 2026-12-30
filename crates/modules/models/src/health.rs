//! Shared model health: one active/inactive record per model target, with the pure failure rules
//! and probe schedule. Records hold no credentials and live in the shared application database.
use crate::model_selection::{Candidate, Catalog, FailureKind, ModelEntry};
use crate::storage::{Repository, RuntimeStorage};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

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

/// Seconds after the failure for probe number `attempt` (0-based), read live from
/// `config/models/model-health.json` (by default 5, 15, 30 and 60 minutes, then hourly up to
/// 24 hours). `None` once the window is used up.
#[must_use]
pub fn probe_offset(attempt: u32) -> Option<u64> {
    crate::health_settings::Settings::live()
        .probe
        .offset_seconds(attempt)
}

#[must_use]
pub fn next_probe_at(since: u64, attempt: u32) -> Option<u64> {
    probe_offset(attempt).map(|offset| since.saturating_add(offset))
}

/// A stable extra wait of up to `jitter_percent` of the probe offset (at most
/// `jitter_max_seconds`; by default 10 % and 60 s), so many models that failed together do
/// not all probe at the same second.
#[must_use]
pub fn probe_jitter(target: &str, since: u64, attempt: u32) -> u64 {
    crate::health_settings::Settings::live()
        .probe
        .jitter_seconds(target, since, attempt)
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
    /// Start of the latest failure; the automatic probe schedule starts from here.
    pub since: u64,
    /// Start of the current outage: stays fixed when another failure arrives while the model
    /// is already inactive, so notice entries and pushes stay one per outage.
    #[serde(default)]
    pub outage_since: u64,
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
            outage_since: at,
            attempts: 0,
            next_probe_at: next_probe_at(at, 0),
            last_check_at: None,
            lease_until: None,
            lease_owner: None,
            version: 1,
        }
    }

    /// Record a new failure: inactive at once, with a fresh probe schedule from this failure.
    /// The outage start moves only when the record was active before, so repeated failures
    /// while inactive keep one outage for notices and pushes.
    pub fn record_failure(&mut self, reason: HealthReason, at: u64) {
        if self.active || self.outage_since == 0 {
            self.outage_since = at;
        }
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
    outage_since INTEGER NOT NULL DEFAULT 0,\
    attempts INTEGER NOT NULL,\
    next_probe_at INTEGER,\
    last_check_at INTEGER,\
    lease_until INTEGER,\
    lease_owner TEXT,\
    version INTEGER NOT NULL)";

const NOTICE_TABLE: &str = "CREATE TABLE IF NOT EXISTS model_health_notice(\
    target TEXT NOT NULL,\
    outage INTEGER NOT NULL,\
    user_id TEXT NOT NULL,\
    role TEXT NOT NULL,\
    reference TEXT NOT NULL,\
    state TEXT NOT NULL,\
    reason TEXT,\
    user_state TEXT,\
    created_at INTEGER NOT NULL,\
    updated_at INTEGER NOT NULL,\
    PRIMARY KEY(target,outage,user_id))";

/// One tracked model health notice entry (one outage, one user), shared across workers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HealthNoticeRow {
    pub target: String,
    pub outage: u64,
    pub user_id: String,
    pub role: String,
    pub reference: String,
    pub state: String,
    pub reason: Option<String>,
    pub user_state: Option<String>,
}

/// One model target that can currently fail and notify its audience.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoticeTarget {
    pub name: String,
    pub platform: bool,
    pub owner: Option<String>,
    pub agents: BTreeSet<String>,
}

/// What notice delivery needs to know about the current models and agent rosters.
#[derive(Clone, Debug, Default)]
pub struct NoticeCatalog {
    pub targets: BTreeMap<String, NoticeTarget>,
    pub agent_targets: BTreeMap<String, BTreeSet<String>>,
    /// Connection id to whether it is revoked.
    pub connections: BTreeMap<String, bool>,
    /// Connections owned by an account with a stopped agent: an absent own target stays open,
    /// because the stopped agent's roster cannot be read and may still list it.
    pub stopped_connections: BTreeSet<String>,
    /// Platform catalog entry ids (raw, without the `platform:` prefix) still in the roster.
    pub platform_entries: BTreeSet<String>,
    /// Display names by health target, including targets no longer published.
    pub names: BTreeMap<String, String>,
    /// True when some agent's catalog or the platform roster could not be read; callers must
    /// not close an absent target as deleted until a complete pass succeeds.
    pub incomplete: bool,
}

fn merge_notice_catalog(
    models: &Catalog,
    platform_names: &BTreeMap<String, String>,
    catalog: &mut NoticeCatalog,
) {
    for (id, connection) in &models.connections {
        catalog.connections.insert(id.clone(), connection.revoked);
    }
    for (id, entry) in &models.entries {
        let target = entry_target(entry, models);
        let platform_name = models
            .platform_sources
            .contains_key(id)
            .then(|| {
                id.strip_prefix("platform:")
                    .and_then(|raw| platform_names.get(raw))
            })
            .flatten();
        catalog.names.insert(
            target,
            platform_name
                .cloned()
                .unwrap_or_else(|| entry.display_name.clone()),
        );
    }
}

/// The name of a health target from its own parts, when no catalog entry names it.
#[must_use]
pub fn fallback_target_name(target: &str) -> String {
    if let Some(rest) = target.strip_prefix("own\u{1f}") {
        return rest
            .split_once(TARGET_SEPARATOR)
            .map_or(rest, |(_, model)| model)
            .to_owned();
    }
    if let Some(rest) = target.strip_prefix("catalog\u{1f}") {
        return rest.strip_prefix("platform:").unwrap_or(rest).to_owned();
    }
    target.to_owned()
}

const SELECT: &str = "SELECT target,active,reason,since,outage_since,attempts,next_probe_at,last_check_at,lease_until,lease_owner,version FROM model_health";

fn row_record(row: &sqlx::sqlite::SqliteRow) -> Result<HealthRecord> {
    let active: i64 = row.try_get("active")?;
    let reason: Option<String> = row.try_get("reason")?;
    let opt_u64 = |name: &str| -> Result<Option<u64>> {
        let value: Option<i64> = row.try_get(name)?;
        Ok(value.and_then(|v| u64::try_from(v).ok()))
    };
    let since = u64::try_from(row.try_get::<i64, _>("since")?).unwrap_or(0);
    let outage_since = u64::try_from(row.try_get::<i64, _>("outage_since")?).unwrap_or(0);
    Ok(HealthRecord {
        target: row.try_get("target")?,
        active: active != 0,
        reason: reason.as_deref().and_then(HealthReason::parse),
        since,
        outage_since: if outage_since == 0 {
            since
        } else {
            outage_since
        },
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
        let has_column: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('model_health') \
             WHERE name='outage_since')",
        )
        .fetch_one(self.models_pool())
        .await?;
        if has_column {
            return Ok(());
        }
        // The table already exists in older databases: add the outage start, filled from since.
        let mut tx = self.models_pool().begin_with("BEGIN IMMEDIATE").await?;
        let has_column: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('model_health') \
             WHERE name='outage_since')",
        )
        .fetch_one(&mut *tx)
        .await?;
        if !has_column {
            sqlx::query(
                "ALTER TABLE model_health ADD COLUMN outage_since INTEGER NOT NULL DEFAULT 0",
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query("UPDATE model_health SET outage_since=since WHERE outage_since=0")
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn ensure_model_health_notices(&self) -> Result<()> {
        self.ensure_model_health().await?;
        sqlx::query(NOTICE_TABLE)
            .execute(self.models_pool())
            .await?;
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
            "INSERT INTO model_health(target,active,reason,since,outage_since,attempts,next_probe_at,last_check_at,lease_until,lease_owner,version) \
             VALUES(?,?,?,?,?,?,?,?,?,?,?) \
             ON CONFLICT(target) DO UPDATE SET active=excluded.active,reason=excluded.reason,since=excluded.since,\
             outage_since=excluded.outage_since,attempts=excluded.attempts,next_probe_at=excluded.next_probe_at,\
             last_check_at=excluded.last_check_at,lease_until=excluded.lease_until,\
             lease_owner=excluded.lease_owner,version=excluded.version",
        )
        .bind(&record.target)
        .bind(i64::from(record.active))
        .bind(record.reason.map(HealthReason::as_str))
        .bind(sql_u64(record.since))
        .bind(sql_u64(record.outage_since))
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

    /// The notice audience map and names for the current models and non-stopped agent rosters.
    pub async fn notice_catalog(&self) -> Result<NoticeCatalog> {
        let agents: Vec<(String, String)> =
            sqlx::query_as("SELECT id, owner_id FROM agent_directory ORDER BY id")
                .fetch_all(self.app_pool)
                .await?;
        let mut incomplete = false;
        let empty_platform = || crate::platform_catalog::Roster {
            revision: 1,
            draft: BTreeMap::new(),
            published_revision: None,
            history: Vec::new(),
        };
        let platform = match self.platform_roster().await {
            Ok(Some(platform)) => platform,
            Ok(None) => empty_platform(),
            Err(_) => {
                incomplete = true;
                empty_platform()
            }
        };
        let mut platform_names: BTreeMap<String, String> = platform
            .draft
            .iter()
            .map(|(id, entry)| (id.clone(), entry.display_name.clone()))
            .collect();
        if let Some(published) = platform.published() {
            for (id, entry) in &published.entries {
                platform_names
                    .entry(id.clone())
                    .or_insert_with(|| entry.display_name.clone());
            }
        }
        let mut catalog = NoticeCatalog::default();
        for raw in platform_names.keys() {
            catalog.platform_entries.insert(raw.clone());
        }
        for (raw, name) in &platform_names {
            catalog.names.insert(
                format!("catalog{TARGET_SEPARATOR}platform:{raw}"),
                name.clone(),
            );
        }
        let mut stopped_owners = BTreeSet::new();
        for (agent, owner) in &agents {
            // A stopped agent's roster cannot be read; its owner's partition still can. Skip its
            // roster without making the whole catalog incomplete, so other models can close.
            if self.storage.agent_stopped(agent).await? {
                stopped_owners.insert(owner.clone());
                continue;
            }
            let models = match self.agent_model_catalog(agent).await {
                Ok(models) => models,
                Err(_) => {
                    incomplete = true;
                    continue;
                }
            };
            merge_notice_catalog(&models, &platform_names, &mut catalog);
            let Some(roster) = models.agent_models.get(agent) else {
                continue;
            };
            for id in &roster.entry_ids {
                let mut ids = vec![id.clone()];
                if let Some(pin) = models.platform_sources.get(id) {
                    for backup in &pin.entry.backups {
                        ids.push(crate::account_catalog::platform_id(backup));
                    }
                }
                for item_id in ids {
                    let Some(entry) = models.entries.get(&item_id) else {
                        continue;
                    };
                    let Some(connection) = models.connections.get(&entry.connection_id) else {
                        continue;
                    };
                    let target = entry_target(entry, &models);
                    catalog
                        .agent_targets
                        .entry(agent.to_owned())
                        .or_default()
                        .insert(target.clone());
                    if entry.revision == 0
                        || connection.revision == 0
                        || connection.revoked
                        || !entry.allowed_agents.contains(agent)
                        || !connection.allowed_agents.contains(agent)
                    {
                        continue;
                    }
                    let platform = models.platform_sources.contains_key(&item_id)
                        || item_id.starts_with("platform:");
                    let name = catalog
                        .names
                        .get(&target)
                        .cloned()
                        .unwrap_or_else(|| entry.display_name.clone());
                    let owner = (!platform).then(|| connection.owner_id.clone());
                    let notice = catalog
                        .targets
                        .entry(target)
                        .or_insert_with(|| NoticeTarget {
                            name,
                            platform,
                            owner,
                            agents: BTreeSet::new(),
                        });
                    notice.agents.insert(agent.to_owned());
                }
            }
        }
        for owner in stopped_owners {
            let models = match self.model_catalog_of(&owner).await {
                Ok(models) => models,
                Err(_) => {
                    incomplete = true;
                    continue;
                }
            };
            merge_notice_catalog(&models, &platform_names, &mut catalog);
            for (id, connection) in &models.connections {
                if connection.owner_id == owner {
                    catalog.stopped_connections.insert(id.clone());
                }
            }
        }
        catalog.incomplete = incomplete;
        Ok(catalog)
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

    /// Drop one target's record, closing its open notice as cleared.
    pub async fn clear_model_health(&self, target: &str) -> Result<()> {
        self.ensure_model_health_notices().await?;
        let at = now();
        let mut tx = self.models_pool().begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("UPDATE model_health_notice SET state='closed',reason='cleared',updated_at=? WHERE target=? AND state='inactive'")
            .bind(sql_u64(at))
            .bind(target)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM model_health WHERE target=?")
            .bind(target)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Drop every own-model record of a connection whose key, transport, owner or revocation
    /// changed, or that was deleted, closing its open notices.
    pub async fn clear_connection_health(&self, connection_id: &str) -> Result<()> {
        self.ensure_model_health_notices().await?;
        let prefix = format!("own{TARGET_SEPARATOR}{connection_id}{TARGET_SEPARATOR}");
        let at = now();
        let mut tx = self.models_pool().begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("UPDATE model_health_notice SET state='closed',reason='changed',updated_at=? WHERE state='inactive' AND substr(target,1,length(?))=?")
            .bind(sql_u64(at))
            .bind(&prefix)
            .bind(&prefix)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM model_health WHERE substr(target,1,length(?))=?")
            .bind(&prefix)
            .bind(&prefix)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Close every open notice of an own-model connection, with the reason (`deleted`,
    /// `revoked` or `changed`).
    pub async fn close_connection_health_notices(
        &self,
        connection_id: &str,
        reason: &str,
        at: u64,
    ) -> Result<()> {
        self.ensure_model_health_notices().await?;
        let prefix = format!("own{TARGET_SEPARATOR}{connection_id}{TARGET_SEPARATOR}");
        sqlx::query("UPDATE model_health_notice SET state='closed',reason=?,updated_at=? WHERE state='inactive' AND substr(target,1,length(?))=?")
            .bind(reason)
            .bind(sql_u64(at))
            .bind(&prefix)
            .bind(&prefix)
            .execute(self.models_pool())
            .await?;
        Ok(())
    }

    /// Delete delivered recovered or closed notice rows last updated before `cutoff`.
    pub async fn prune_model_health_notices(&self, cutoff: u64) -> Result<u64> {
        self.ensure_model_health_notices().await?;
        let result = sqlx::query(
            "DELETE FROM model_health_notice WHERE state IN('recovered','closed') \
             AND user_state=state AND updated_at<?",
        )
        .bind(sql_u64(cutoff))
        .execute(self.models_pool())
        .await?;
        Ok(result.rows_affected())
    }

    /// Delete every notice row of an account that no longer exists.
    pub async fn delete_model_health_notices_for_user(&self, user_id: &str) -> Result<u64> {
        self.ensure_model_health_notices().await?;
        let result = sqlx::query("DELETE FROM model_health_notice WHERE user_id=?")
            .bind(user_id)
            .execute(self.models_pool())
            .await?;
        Ok(result.rows_affected())
    }

    /// Every tracked notice entry, ordered by target, outage and user.
    pub async fn model_health_notices(&self) -> Result<Vec<HealthNoticeRow>> {
        self.ensure_model_health_notices().await?;
        let rows = sqlx::query("SELECT target,outage,user_id,role,reference,state,reason,user_state FROM model_health_notice ORDER BY target,outage,user_id")
            .fetch_all(self.models_pool())
            .await?;
        let mut notices = Vec::with_capacity(rows.len());
        for row in &rows {
            let outage: i64 = row.try_get("outage")?;
            notices.push(HealthNoticeRow {
                target: row.try_get("target")?,
                outage: u64::try_from(outage).unwrap_or(0),
                user_id: row.try_get("user_id")?,
                role: row.try_get("role")?,
                reference: row.try_get("reference")?,
                state: row.try_get("state")?,
                reason: row.try_get("reason")?,
                user_state: row.try_get("user_state")?,
            });
        }
        Ok(notices)
    }

    /// Track one user's notice entry for an outage; true when it was new.
    #[allow(clippy::too_many_arguments)]
    pub async fn open_model_health_notice(
        &self,
        target: &str,
        outage: u64,
        user_id: &str,
        role: &str,
        reference: &str,
        reason: Option<&str>,
        at: u64,
    ) -> Result<bool> {
        self.ensure_model_health_notices().await?;
        let result = sqlx::query("INSERT OR IGNORE INTO model_health_notice(target,outage,user_id,role,reference,state,reason,user_state,created_at,updated_at) VALUES(?,?,?,?,?,'inactive',?,NULL,?,?)")
            .bind(target)
            .bind(sql_u64(outage))
            .bind(user_id)
            .bind(role)
            .bind(reference)
            .bind(reason)
            .bind(sql_u64(at))
            .bind(sql_u64(at))
            .execute(self.models_pool())
            .await?;
        Ok(result.rows_affected() == 1)
    }

    /// Change an entry's state when it differs from the new state.
    #[allow(clippy::too_many_arguments)]
    pub async fn set_model_health_notice(
        &self,
        target: &str,
        outage: u64,
        user_id: &str,
        state: &str,
        reason: Option<&str>,
        at: u64,
    ) -> Result<()> {
        self.ensure_model_health_notices().await?;
        sqlx::query("UPDATE model_health_notice SET state=?,reason=?,updated_at=? WHERE target=? AND outage=? AND user_id=? AND state<>?")
            .bind(state)
            .bind(reason)
            .bind(sql_u64(at))
            .bind(target)
            .bind(sql_u64(outage))
            .bind(user_id)
            .bind(state)
            .execute(self.models_pool())
            .await?;
        Ok(())
    }

    /// Remember which state was last saved to the user's notice entry.
    pub async fn mark_model_health_notice_user(
        &self,
        target: &str,
        outage: u64,
        user_id: &str,
        user_state: &str,
        at: u64,
    ) -> Result<()> {
        self.ensure_model_health_notices().await?;
        sqlx::query("UPDATE model_health_notice SET user_state=?,updated_at=? WHERE target=? AND outage=? AND user_id=?")
            .bind(user_state)
            .bind(sql_u64(at))
            .bind(target)
            .bind(sql_u64(outage))
            .bind(user_id)
            .execute(self.models_pool())
            .await?;
        Ok(())
    }

    /// The display name of a health target for messages: the platform catalog name for a
    /// catalog target, else the entry name from its own parts.
    pub async fn model_target_name(&self, target: &str) -> Result<String> {
        if let Some(rest) = target.strip_prefix("catalog\u{1f}") {
            let raw = rest.strip_prefix("platform:").unwrap_or(rest);
            if let Some(roster) = self.platform_roster().await? {
                if let Some(entry) = roster.draft.get(raw).or_else(|| {
                    roster
                        .published()
                        .and_then(|snapshot| snapshot.entries.get(raw))
                }) {
                    return Ok(entry.display_name.clone());
                }
            }
        }
        Ok(fallback_target_name(target))
    }

    /// Every health record, by target.
    pub async fn all_model_health(&self) -> Result<BTreeMap<String, HealthRecord>> {
        self.ensure_model_health().await?;
        let rows = sqlx::query(SELECT).fetch_all(self.models_pool()).await?;
        let mut records = BTreeMap::new();
        for row in &rows {
            let record = row_record(row)?;
            records.insert(record.target.clone(), record);
        }
        Ok(records)
    }

    async fn ensure_probe_requests(&self) -> Result<()> {
        sqlx::query("CREATE TABLE IF NOT EXISTS model_health_probe_request(target TEXT PRIMARY KEY,requested_at INTEGER NOT NULL,requester TEXT NOT NULL)")
            .execute(self.models_pool())
            .await?;
        Ok(())
    }

    /// Whether `target` is a catalog model for administrators only and `user` is none, so that
    /// they can't have it checked at the installation's cost.
    pub async fn probe_closed(&self, user: &str, target: &str) -> Result<bool> {
        let roster = self.platform_roster().await?;
        let published = roster.as_ref().and_then(|roster| roster.published());
        let entry = published.and_then(|snapshot| {
            let mut entries = snapshot.entries.values();
            entries.find(|entry| admin_entry_target(&entry.id) == target)
        });
        let Some(entry) = entry else {
            return Ok(false);
        };
        let catalog = self.access().owner_catalog(user).await?;
        Ok(crate::catalog_switch::closed(&catalog, entry))
    }

    /// Ask the worker for one manual probe of `target` at once. The model stays inactive until
    /// the probe succeeds; a failed manual check does not move its automatic schedule.
    pub async fn request_model_probe(&self, target: &str, requester: &str, at: u64) -> Result<()> {
        self.ensure_model_health().await?;
        self.ensure_probe_requests().await?;
        sqlx::query("INSERT INTO model_health_probe_request(target,requested_at,requester) VALUES(?,?,?) ON CONFLICT(target) DO UPDATE SET requested_at=excluded.requested_at,requester=excluded.requester")
            .bind(target)
            .bind(sql_u64(at))
            .bind(requester)
            .execute(self.models_pool())
            .await?;
        Ok(())
    }

    /// Targets with a manual probe waiting.
    pub async fn due_probe_requests(&self, at: u64) -> Result<Vec<String>> {
        self.ensure_probe_requests().await?;
        let targets = sqlx::query_scalar(
            "SELECT target FROM model_health_probe_request WHERE requested_at<=? ORDER BY requested_at",
        )
        .bind(sql_u64(at))
        .fetch_all(self.models_pool())
        .await?;
        Ok(targets)
    }

    /// Claim one manual probe request. Only one caller gets it.
    pub async fn take_probe_request(&self, target: &str, at: u64) -> Result<bool> {
        self.ensure_probe_requests().await?;
        let result = sqlx::query(
            "DELETE FROM model_health_probe_request WHERE target=? AND requested_at<=?",
        )
        .bind(target)
        .bind(sql_u64(at))
        .execute(self.models_pool())
        .await?;
        Ok(result.rows_affected() == 1)
    }

    /// Targets that have a probe running or waiting now.
    pub async fn checking_targets(&self, at: u64) -> Result<BTreeSet<String>> {
        self.ensure_model_health().await?;
        self.ensure_probe_requests().await?;
        let mut found: BTreeSet<String> = sqlx::query_scalar(
            "SELECT target FROM model_health WHERE lease_until IS NOT NULL AND lease_until>?",
        )
        .bind(sql_u64(at))
        .fetch_all(self.models_pool())
        .await?
        .into_iter()
        .collect();
        let requested: Vec<String> =
            sqlx::query_scalar("SELECT target FROM model_health_probe_request")
                .fetch_all(self.models_pool())
                .await?;
        found.extend(requested);
        Ok(found)
    }

    /// The status of every entry of `catalog` as its Models page shows it: active or inactive,
    /// the reason, whether a check runs now, whether the caller may Clear it and the agent's
    /// working backup when the entry is inactive.
    pub async fn health_view(
        &self,
        catalog: &Catalog,
        agent: Option<&str>,
        caller: &str,
        administrator: bool,
        refused: &BTreeSet<String>,
    ) -> Result<Value> {
        let at = now();
        let records = self.all_model_health().await?;
        let checking = self.checking_targets(at).await?;
        // The same ladder the picker uses for Standard: the appointment, its catalog
        // backups, aliases and their backups, never just every roster entry.
        let ladder: Vec<String> = agent
            .and_then(|agent| catalog.resolve(agent).ok())
            .map(|plan| {
                plan.candidates
                    .into_iter()
                    .map(|candidate| candidate.entry_id)
                    .collect()
            })
            .unwrap_or_default();
        let mut view = serde_json::Map::new();
        for (id, entry) in &catalog.entries {
            let platform = catalog.platform_sources.contains_key(id) || id.starts_with("platform:");
            let target = entry_target(entry, catalog);
            let inactive = records.get(&target).is_some_and(|record| !record.active);
            let record = records.get(&target);
            let running = checking.contains(&target)
                || record.is_some_and(|record| record.lease_until.is_some_and(|until| until > at));
            let backup = if inactive {
                ladder
                    .iter()
                    .filter(|ladder_id| *ladder_id != id && !refused.contains(*ladder_id))
                    .find_map(|ladder_id| {
                        let other = catalog.entries.get(ladder_id)?;
                        let other_target = entry_target(other, catalog);
                        let active = records
                            .get(&other_target)
                            .is_none_or(|record| record.active);
                        active.then(|| other.display_name.clone())
                    })
            } else {
                None
            };
            view.insert(
                id.clone(),
                json!({
                    "target": target,
                    "active": !inactive,
                    "reason": record.and_then(|record| record.reason.map(HealthReason::as_str)),
                    "since": record.map(|record| record.since),
                    "last_check_at": record.and_then(|record| record.last_check_at),
                    "checking": running,
                    "can_clear": administrator || (!platform && entry.owner_id == caller),
                    "credit": false,
                    "backup_in_use": backup,
                }),
            );
        }
        Ok(Value::Object(view))
    }

    /// The admin catalog's health view, by catalog entry id. Every administrator may Clear.
    pub async fn admin_health_view(&self, ids: &[String]) -> Result<Value> {
        let at = now();
        let records = self.all_model_health().await?;
        let checking = self.checking_targets(at).await?;
        let mut view = serde_json::Map::new();
        for id in ids {
            let target = admin_entry_target(id);
            let record = records.get(&target);
            let inactive = record.is_some_and(|record| !record.active);
            let running = checking.contains(&target)
                || record.is_some_and(|record| record.lease_until.is_some_and(|until| until > at));
            view.insert(
                id.clone(),
                json!({
                    "target": target,
                    "active": !inactive,
                    "reason": record.and_then(|record| record.reason.map(HealthReason::as_str)),
                    "since": record.map(|record| record.since),
                    "last_check_at": record.and_then(|record| record.last_check_at),
                    "checking": running,
                    "can_clear": true,
                    "credit": false,
                    "backup_in_use": null,
                }),
            );
        }
        Ok(Value::Object(view))
    }
}

/// The shared health target of a catalog entry: a platform entry has one global record, an own
/// entry shares its record by connection and upstream model.
#[must_use]
pub fn entry_target(entry: &ModelEntry, catalog: &Catalog) -> String {
    if catalog.platform_sources.contains_key(&entry.id) || entry.id.starts_with("platform:") {
        format!("catalog{TARGET_SEPARATOR}{}", entry.id)
    } else {
        own_target(&entry.connection_id, &entry.upstream_model)
    }
}

/// The health target of a Model Catalog entry by its raw catalog id.
#[must_use]
pub fn admin_entry_target(id: &str) -> String {
    format!("catalog{TARGET_SEPARATOR}platform:{id}")
}

/// The display name of a health target, including one no longer published.
#[must_use]
pub fn target_name(catalog: &NoticeCatalog, target: &str) -> String {
    catalog
        .names
        .get(target)
        .cloned()
        .unwrap_or_else(|| fallback_target_name(target))
}

/// Why an inactive target absent from the published rosters is closed: its connection or
/// catalog entry was deleted or revoked, or it is simply no longer used.
#[must_use]
pub fn close_reason(target: &str, catalog: &NoticeCatalog) -> &'static str {
    if let Some(rest) = target.strip_prefix("own\u{1f}") {
        let connection = rest.split(TARGET_SEPARATOR).next().unwrap_or("");
        return match catalog.connections.get(connection) {
            None => "deleted",
            Some(true) => "revoked",
            Some(false) => "unused",
        };
    }
    if let Some(rest) = target.strip_prefix("catalog\u{1f}") {
        let raw = rest.strip_prefix("platform:").unwrap_or(rest);
        return if catalog.platform_entries.contains(raw) {
            "unused"
        } else {
            "deleted"
        };
    }
    "unused"
}

/// Whether `agent` has no healthy model among its listed models: every listed target is
/// inactive, or is not in the published usable set and has no record.
#[must_use]
pub fn agent_has_no_healthy_model(
    agent: &str,
    records: &BTreeMap<String, HealthRecord>,
    catalog: &NoticeCatalog,
) -> bool {
    let Some(targets) = catalog.agent_targets.get(agent) else {
        return false;
    };
    !targets.is_empty()
        && targets.iter().all(|target| match records.get(target) {
            Some(record) => !record.active,
            None => !catalog.targets.contains_key(target),
        })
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
        assert_eq!(record.outage_since, 1000);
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
        // The outage start stays fixed while the model never recovered.
        assert_eq!(again.outage_since, 1000);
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
        // A manual probe request is visible as Checking, and only one worker claims it.
        let manual = own_target("connection", "manual");
        repo.request_model_probe(&manual, "alice", 4000)
            .await
            .unwrap();
        assert!(repo.checking_targets(4000).await.unwrap().contains(&manual));
        assert!(repo
            .due_probe_requests(4000)
            .await
            .unwrap()
            .contains(&manual));
        assert!(repo.take_probe_request(&manual, 4000).await.unwrap());
        assert!(!repo.take_probe_request(&manual, 4000).await.unwrap());
        assert!(!repo.checking_targets(4000).await.unwrap().contains(&manual));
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

    #[tokio::test]
    async fn notice_rows_are_one_per_outage_and_user_and_close_with_the_connection() {
        use crate::storage::fixtures::Fixture;
        let f = Fixture::new().await;
        let repo = f.repo();
        let target = own_target("connection", "model-a");
        assert!(repo
            .open_model_health_notice(
                &target,
                1000,
                "alice",
                "owner",
                "model_health:1000:x",
                Some("transient"),
                1000
            )
            .await
            .unwrap());
        assert!(!repo
            .open_model_health_notice(
                &target,
                1000,
                "alice",
                "owner",
                "model_health:1000:x",
                Some("transient"),
                1000
            )
            .await
            .unwrap());
        let rows = repo.model_health_notices().await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].state.as_str(), rows[0].role.as_str()),
            ("inactive", "owner")
        );
        repo.set_model_health_notice(&target, 1000, "alice", "recovered", None, 1100)
            .await
            .unwrap();
        repo.mark_model_health_notice_user(&target, 1000, "alice", "recovered", 1100)
            .await
            .unwrap();
        let row = &repo.model_health_notices().await.unwrap()[0];
        assert_eq!(row.state, "recovered");
        assert_eq!(row.user_state.as_deref(), Some("recovered"));
        // An open entry of the same connection closes as revoked.
        let other = own_target("connection", "model-b");
        repo.open_model_health_notice(
            &other,
            2000,
            "alice",
            "owner",
            "ref2",
            Some("quota_exhausted"),
            2000,
        )
        .await
        .unwrap();
        repo.close_connection_health_notices("connection", "revoked", 2100)
            .await
            .unwrap();
        let closed = repo
            .model_health_notices()
            .await
            .unwrap()
            .into_iter()
            .find(|row| row.target == other)
            .unwrap();
        assert_eq!(
            (closed.state.as_str(), closed.reason.as_deref()),
            ("closed", Some("revoked"))
        );
        // Clear closes an open entry as cleared.
        let third = own_target("connection", "model-c");
        repo.open_model_health_notice(
            &third,
            3000,
            "alice",
            "owner",
            "ref3",
            Some("transient"),
            3000,
        )
        .await
        .unwrap();
        repo.clear_model_health(&third).await.unwrap();
        let cleared = repo
            .model_health_notices()
            .await
            .unwrap()
            .into_iter()
            .find(|row| row.target == third)
            .unwrap();
        assert_eq!(cleared.reason.as_deref(), Some("cleared"));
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
