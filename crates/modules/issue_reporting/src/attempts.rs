//! Work attempts with leases (docs/issue-reporting.md "Work attempts"): who is working on an
//! entry, since when, and until when that still counts.
//!
//! `claim` starts one attempt per entry with a lease. The attempt stays `active` while its lease
//! runs: the worker renews it with `touch` (or any `issue_manage` call naming it), and an open
//! broker task renews it by itself through the build audit poll ([`Issues::broker_report`]).
//! An attempt whose lease ran out is `lapsed` on the next read or sweep: the entry goes back to
//! `open` when its task changed nothing, and to `needs_review` when it applied, queued or
//! released something, or when nobody could tell. It never silently goes back to `open`.
//! `release` ends an attempt the worker stops (`blocked`, `deferred` or `gave_up`, with a
//! handoff note); `resolve` ends it `finished`. Lease lengths and the sweep are live settings
//! in `config/issue_reporting/work-attempts.json`.
use super::{unix_now, Issues, ManageArgs};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use sqlx::Row;
use std::sync::atomic::{AtomicI64, Ordering};

/// The live settings file, relative to the checkout.
pub const LIVE_CONFIG: &str = "config/issue_reporting/work-attempts.json";
const MAX_BYTES: u64 = 4096;
/// Reasons `release` accepts.
pub const RELEASE_REASONS: &[&str] = &["blocked", "deferred", "gave_up"];
/// Longest handoff note or force reason, in bytes.
pub const HANDOFF_LIMIT: usize = 2_000;
/// Attempts `issue_read get` lists, newest first.
pub const ATTEMPTS_SHOWN: i64 = 3;

/// The tables work attempts need; applied with the rest of the schema.
pub(super) const SCHEMA: &str = "\
CREATE TABLE IF NOT EXISTS work_attempts(
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  entry_id INTEGER NOT NULL REFERENCES entries(id),
  worker TEXT NOT NULL,
  broker_task TEXT NOT NULL DEFAULT '',
  started_at INTEGER NOT NULL,
  last_seen_at INTEGER NOT NULL,
  lease_minutes INTEGER NOT NULL,
  lease_expires_at INTEGER NOT NULL,
  state TEXT NOT NULL DEFAULT 'active',
  ended_at INTEGER NOT NULL DEFAULT 0,
  end_reason TEXT NOT NULL DEFAULT '',
  handoff_note TEXT NOT NULL DEFAULT '',
  takeover_of INTEGER REFERENCES work_attempts(id),
  had_effect INTEGER NOT NULL DEFAULT -1,
  noted INTEGER NOT NULL DEFAULT 1);
CREATE UNIQUE INDEX IF NOT EXISTS work_attempts_one_active ON work_attempts(entry_id) WHERE state='active';
CREATE INDEX IF NOT EXISTS work_attempts_entry ON work_attempts(entry_id,id);
CREATE INDEX IF NOT EXISTS work_attempts_expiry ON work_attempts(lease_expires_at) WHERE state='active';
CREATE TABLE IF NOT EXISTS tracker_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);";

/// How leases behave; read live, so tuning needs no release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Lease a claim gets when it names none, in minutes.
    pub lease_minutes: i64,
    /// Longest lease a claim or an administrator may set, in minutes.
    pub max_lease_minutes: i64,
    /// Seconds between the build audit poll's sweeps of lapsed attempts (reads sweep anyway).
    pub sweep_seconds: i64,
    /// Whether an open broker task keeps its attempts' leases alive by itself.
    pub renew_from_broker: bool,
    /// Where an entry goes when its attempt lapsed with nothing done: `open` or `needs_review`.
    pub lapse_without_effect: String,
}

impl Settings {
    /// Parse and bound the settings file.
    ///
    /// # Errors
    /// Malformed JSON, an unknown key, or a value outside its bounds.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let value: Value = serde_json::from_slice(bytes)?;
        let Some(object) = value.as_object() else {
            bail!("work attempt settings must be an object");
        };
        const KEYS: [&str; 7] = [
            "_instructions",
            "schema_version",
            "lease_minutes",
            "max_lease_minutes",
            "sweep_seconds",
            "renew_from_broker",
            "lapse_without_effect",
        ];
        if let Some(key) = object.keys().find(|key| !KEYS.contains(&key.as_str())) {
            bail!("Unknown work attempt setting {key}");
        }
        if value["schema_version"] != 1 {
            bail!("schema_version must be 1");
        }
        let bounded = |key: &str, low: i64, high: i64| {
            value[key]
                .as_i64()
                .filter(|n| (low..=high).contains(n))
                .ok_or_else(|| anyhow::anyhow!("{key} must be {low} to {high}"))
        };
        let max_lease_minutes = bounded("max_lease_minutes", 5, 7 * 24 * 60)?;
        let lease_minutes = bounded("lease_minutes", 5, max_lease_minutes)?;
        let sweep_seconds = bounded("sweep_seconds", 30, 3_600)?;
        let Some(renew_from_broker) = value["renew_from_broker"].as_bool() else {
            bail!("renew_from_broker must be true or false");
        };
        let lapse_without_effect = match value["lapse_without_effect"].as_str() {
            Some(to @ ("open" | "needs_review")) => to.to_owned(),
            _ => bail!("lapse_without_effect must be open or needs_review"),
        };
        Ok(Self {
            lease_minutes,
            max_lease_minutes,
            sweep_seconds,
            renew_from_broker,
            lapse_without_effect,
        })
    }

    /// The live settings; the shipped file's values when it is missing or invalid.
    #[must_use]
    pub fn live() -> Self {
        webagent_configuration::live::parsed(LIVE_CONFIG, MAX_BYTES, Self::parse)
            .unwrap_or_else(|_| Self::shipped())
    }

    fn shipped() -> Self {
        Self::parse(include_bytes!(
            "../../../../config/issue_reporting/work-attempts.json"
        ))
        .expect("shipped work attempt settings are valid")
    }
}

/// When the poll last swept, so it sweeps at most every `sweep_seconds`.
static LAST_SWEEP: AtomicI64 = AtomicI64::new(0);

/// Why the attempt fields of `args` cannot be used, or `None`.
pub(super) fn check(args: &ManageArgs, settings: &Settings) -> Option<String> {
    if let Some(minutes) = args.lease_minutes {
        if !(5..=settings.max_lease_minutes).contains(&minutes) {
            return Some(format!(
                "lease_minutes must be 5 to {} (the live max_lease_minutes)",
                settings.max_lease_minutes
            ));
        }
    }
    for (value, field) in [(&args.reason, "reason"), (&args.handoff, "handoff")] {
        if value.as_deref().is_some_and(|v| v.len() > HANDOFF_LIMIT) {
            return Some(format!("{field} is longer than {HANDOFF_LIMIT} bytes"));
        }
    }
    let attempts = args.attempts.as_deref().unwrap_or(&[]);
    match args.action.trim() {
        "touch" if attempts.is_empty() => {
            Some("touch needs attempts: the ids claim returned".into())
        }
        "release" if attempts.is_empty() => {
            Some("release needs attempts: the ids claim returned".into())
        }
        "release" => match args.reason.as_deref().map(str::trim) {
            Some(reason) if RELEASE_REASONS.contains(&reason) => None,
            _ => Some(format!(
                "release needs reason: one of {}",
                RELEASE_REASONS.join(", ")
            )),
        },
        "set_lease" if attempts.is_empty() || args.lease_minutes.is_none() => {
            Some("set_lease needs attempts and lease_minutes".into())
        }
        "claim" | "resolve" if args.force == Some(true) => {
            if args.reason.as_deref().map_or("", str::trim).is_empty() {
                Some("force needs a reason, kept on the attempt it ends".into())
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Notes for broker task `task` naming the entries `claim` skipped and why, a few per note so
/// none is cut at the broker's 1,000 characters.
fn unclaimed_notes(task: &str, claim: &Value) -> Vec<Value> {
    let skipped = claim["skip_reasons"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    skipped
        .chunks(4)
        .map(|few| {
            let list: Vec<String> = few
                .iter()
                .map(|skip| {
                    let reason = skip["reason"].as_str().unwrap_or("not claimed");
                    format!("#{}: {}", skip["entry"], super::clip(reason, 180))
                })
                .collect();
            json!({"task": task, "text": format!(
                "Issues this task named but could not claim, so its release will not mark them fixed. {}. \
                 Check the numbers; a repeated begin with issues adds the right ones.",
                list.join("; ")
            )})
        })
        .collect()
}

impl Issues {
    /// Lapse every active attempt whose lease ran out at `now` and move its entry on. Cheap (one
    /// indexed query when nothing lapsed), so every read runs it.
    pub(super) async fn sweep_lapsed(&self, now: i64) -> Result<Vec<Value>> {
        let settings = Settings::live();
        let rows = sqlx::query(
            "SELECT id,entry_id,worker,broker_task,had_effect FROM work_attempts
             WHERE state='active' AND lease_expires_at<?",
        )
        .bind(now)
        .fetch_all(&self.pool)
        .await?;
        let mut lapsed = Vec::new();
        for row in rows {
            let id: i64 = row.get("id");
            let entry: i64 = row.get("entry_id");
            let task: String = row.get("broker_task");
            let effect: i64 = row.get("had_effect");
            // Unknown effects of a broker task count as effects: the task may have landed.
            let to = if effect == 1 || (effect == -1 && !task.is_empty()) {
                "needs_review"
            } else {
                settings.lapse_without_effect.as_str()
            };
            // The attempt and its entry move together, so a crash never strands either.
            let mut tx = self.pool.begin().await?;
            let ended = sqlx::query(
                "UPDATE work_attempts SET state='lapsed',ended_at=?,end_reason='lease ran out'
                 WHERE id=? AND state='active'",
            )
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
            if ended.rows_affected() == 0 {
                continue;
            }
            sqlx::query(
                "UPDATE entries SET status=?,updated_at=? WHERE id=? AND status='in_progress'",
            )
            .bind(to)
            .bind(now)
            .bind(entry)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            let why = match (to, effect, task.is_empty()) {
                ("needs_review", 1, _) => format!("task {task} applied, queued or released work"),
                ("needs_review", -1, false) => {
                    format!("nobody could tell whether task {task} changed anything")
                }
                ("needs_review", _, _) => "the live settings send lapsed work to review".to_owned(),
                _ => "nothing was applied or released".to_owned(),
            };
            self.comment(
                entry,
                &format!(
                    "Work attempt {id} by {} lapsed: its lease ran out. Moved to {to}: {why}.",
                    row.get::<String, _>("worker")
                ),
                "issue tracker",
            )
            .await?;
            lapsed.push(json!({"attempt": id, "entry": entry, "status": to}));
        }
        Ok(lapsed)
    }

    /// [`Self::sweep_lapsed`] when the live `sweep_seconds` passed since the last poll sweep.
    pub async fn sweep_if_due(&self) -> Result<()> {
        let now = unix_now();
        let every = Settings::live().sweep_seconds;
        let last = LAST_SWEEP.load(Ordering::Relaxed);
        if now - last >= every
            && LAST_SWEEP
                .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            self.sweep_lapsed(now).await?;
        }
        Ok(())
    }

    /// Move entry `entry` to `status` when it is still `in_progress`.
    async fn set_entry_status(&self, entry: i64, status: &str) -> Result<()> {
        sqlx::query("UPDATE entries SET status=?,updated_at=? WHERE id=? AND status='in_progress'")
            .bind(status)
            .bind(unix_now())
            .bind(entry)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The active attempt on `entry`: `(id, worker, broker_task, lease_expires_at)`.
    async fn active_attempt(&self, entry: i64) -> Result<Option<(i64, String, String, i64)>> {
        Ok(sqlx::query_as(
            "SELECT id,worker,broker_task,lease_expires_at FROM work_attempts
             WHERE entry_id=? AND state='active'",
        )
        .bind(entry)
        .fetch_optional(&self.pool)
        .await?)
    }

    /// Why attempt `id` cannot be used: it does not exist, or it ended (and what replaced it).
    async fn stale_reason(&self, id: i64) -> Result<String> {
        let row: Option<(i64, String, String)> =
            sqlx::query_as("SELECT entry_id,state,end_reason FROM work_attempts WHERE id=?")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        let Some((entry, state, reason)) = row else {
            return Ok(format!("No work attempt is numbered {id}"));
        };
        Ok(match self.active_attempt(entry).await? {
            Some((current, worker, ..)) => format!(
                "attempt {id} is {state} ({reason}); superseded by attempt {current} ({worker})"
            ),
            None => format!("attempt {id} is {state} ({reason}); claim entry {entry} again"),
        })
    }

    /// End active attempt `id` as `state` with `reason` and `handoff`.
    async fn end_attempt(&self, id: i64, state: &str, reason: &str, handoff: &str) -> Result<bool> {
        let changed = sqlx::query(
            "UPDATE work_attempts SET state=?,ended_at=?,end_reason=?,handoff_note=?
             WHERE id=? AND state='active'",
        )
        .bind(state)
        .bind(unix_now())
        .bind(reason)
        .bind(handoff)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(changed.rows_affected() > 0)
    }

    /// Start attempts on `entries` for `user` (see the module docs). An entry with a live attempt
    /// is skipped unless `force`, which ends it `taken_over` and queues a note to its task.
    pub(super) async fn claim_attempts(&self, args: &ManageArgs, user: &str) -> Result<Value> {
        let now = unix_now();
        self.sweep_lapsed(now).await?;
        let settings = Settings::live();
        let minutes = args.lease_minutes.unwrap_or(settings.lease_minutes);
        let task = args.broker_id.as_deref().unwrap_or("").trim();
        let force = args.force == Some(true);
        let reason = args.reason.as_deref().unwrap_or("").trim();
        let (mut claimed, mut attempts, mut skipped, mut skip_reasons) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for &entry in args.entries.as_deref().unwrap_or(&[]) {
            // One transaction per entry: the takeover, the entry's status and the new attempt land
            // together, so a crash never leaves an entry in progress without a live attempt.
            let mut tx = self.pool.begin().await?;
            let mut takeover_of = None;
            if let Some((current, worker, _, expires)) = self.active_attempt(entry).await? {
                if !force {
                    skipped.push(entry);
                    skip_reasons.push(
                        json!({"entry": entry, "attempt": current, "reason": format!(
                        "being worked on by {worker} (attempt {current}, lease until {expires}); \
                         pass force with a reason to take it over")}),
                    );
                    continue;
                }
                // The owning task hears about it through the next build audit poll.
                sqlx::query(
                    "UPDATE work_attempts SET state='taken_over',ended_at=?,end_reason=?,noted=0
                     WHERE id=? AND state='active'",
                )
                .bind(now)
                .bind(format!("taken over by {user}: {reason}"))
                .bind(current)
                .execute(&mut *tx)
                .await?;
                takeover_of = Some(current);
            } else {
                // A lapsed or released attempt is simply continued, and linked.
                takeover_of = sqlx::query_scalar(
                    "SELECT id FROM work_attempts WHERE entry_id=? AND state IN ('lapsed','released')
                     ORDER BY id DESC LIMIT 1",
                )
                .bind(entry)
                .fetch_optional(&mut *tx)
                .await?
                .or(takeover_of);
            }
            let changed = sqlx::query(
                "UPDATE entries SET status='in_progress',claimed_by=?,claimed_task=?,claimed_at=?,
                 updated_at=? WHERE id=? AND status IN ('open','in_progress','needs_review')",
            )
            .bind(user)
            .bind(task)
            .bind(now)
            .bind(now)
            .bind(entry)
            .execute(&mut *tx)
            .await?;
            if changed.rows_affected() == 0 {
                let status: Option<String> =
                    sqlx::query_scalar("SELECT status FROM entries WHERE id=?")
                        .bind(entry)
                        .fetch_optional(&mut *tx)
                        .await?;
                skipped.push(entry);
                skip_reasons.push(json!({"entry": entry, "reason": match status {
                    Some(status) => format!(
                        "it is {status}; only open, in-progress or needs-review entries can be claimed"
                    ),
                    None => "no such entry".to_owned(),
                }}));
                continue;
            }
            let expires = now + minutes * 60;
            // A claim that raced another one meets the one-active-attempt index and is skipped.
            let id: Option<i64> = sqlx::query_scalar(
                "INSERT INTO work_attempts(entry_id,worker,broker_task,started_at,last_seen_at,
                 lease_minutes,lease_expires_at,takeover_of) VALUES(?,?,?,?,?,?,?,?)
                 ON CONFLICT DO NOTHING RETURNING id",
            )
            .bind(entry)
            .bind(user)
            .bind(task)
            .bind(now)
            .bind(now)
            .bind(minutes)
            .bind(expires)
            .bind(takeover_of)
            .fetch_optional(&mut *tx)
            .await?;
            let Some(id) = id else {
                skipped.push(entry);
                skip_reasons
                    .push(json!({"entry": entry, "reason": "claimed by someone else just now"}));
                continue;
            };
            tx.commit().await?;
            claimed.push(entry);
            attempts.push(
                json!({"entry": entry, "attempt": id, "lease_expires_at": expires,
                                 "takeover_of": takeover_of}),
            );
        }
        Ok(
            json!({"action": "claim", "claimed": claimed, "attempts": attempts,
                  "lease_minutes": minutes, "skipped": skipped, "skip_reasons": skip_reasons}),
        )
    }

    /// `touch`, `release` or `set_lease` on the attempts `args` names.
    pub(super) async fn attempt_action(&self, args: &ManageArgs) -> Result<Value> {
        let now = unix_now();
        self.sweep_lapsed(now).await?;
        let action = args.action.trim();
        let (mut done, mut skipped) = (Vec::new(), Vec::new());
        for &id in args.attempts.as_deref().unwrap_or(&[]) {
            let row: Option<(i64, i64)> = sqlx::query_as(
                "SELECT entry_id,lease_minutes FROM work_attempts WHERE id=? AND state='active'",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
            let Some((entry, minutes)) = row else {
                skipped.push(json!({"attempt": id, "reason": self.stale_reason(id).await?}));
                continue;
            };
            match action {
                "release" => {
                    let reason = args.reason.as_deref().unwrap_or("").trim();
                    let handoff = args.handoff.as_deref().unwrap_or("").trim();
                    self.end_attempt(id, "released", reason, handoff).await?;
                    let to = if reason == "deferred" {
                        "deferred"
                    } else {
                        "open"
                    };
                    self.set_entry_status(entry, to).await?;
                    let mut note = format!("Work attempt {id} released ({reason}); moved to {to}.");
                    if !handoff.is_empty() {
                        note.push_str(" Handoff: ");
                        note.push_str(handoff);
                    }
                    self.comment(entry, &note, "issue tracker").await?;
                    done.push(json!({"attempt": id, "entry": entry, "status": to}));
                }
                _ => {
                    let minutes = if action == "set_lease" {
                        args.lease_minutes.unwrap_or(minutes)
                    } else {
                        minutes
                    };
                    self.renew(id, minutes, now).await?;
                    done.push(json!({"attempt": id, "entry": entry,
                                     "lease_expires_at": now + minutes * 60}));
                }
            }
        }
        Ok(json!({"action": action, "done": done, "skipped": skipped}))
    }

    /// Renew attempt `id` at `now` for `minutes`.
    async fn renew(&self, id: i64, minutes: i64, now: i64) -> Result<()> {
        sqlx::query(
            "UPDATE work_attempts SET last_seen_at=?,lease_minutes=?,lease_expires_at=?
             WHERE id=? AND state='active'",
        )
        .bind(now)
        .bind(minutes)
        .bind(now + minutes * 60)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Before `resolve`: which of `entries` a live attempt of someone else holds. The caller's own
    /// attempts (named in `attempts`) are renewed; a stale one is refused with what replaced it.
    /// `force` with a reason lets an administrator resolve over another's attempt.
    pub(super) async fn resolve_guard(&self, args: &ManageArgs) -> Result<Vec<Value>> {
        self.sweep_lapsed(unix_now()).await?;
        let own = args.attempts.as_deref().unwrap_or(&[]);
        let mut refused = Vec::new();
        for &id in own {
            let active: Option<i64> = sqlx::query_scalar(
                "SELECT entry_id FROM work_attempts WHERE id=? AND state='active'",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
            if active.is_none() {
                refused.push(json!({"attempt": id, "reason": self.stale_reason(id).await?}));
            }
        }
        if args.force == Some(true) {
            return Ok(refused);
        }
        for &entry in args.entries.as_deref().unwrap_or(&[]) {
            if let Some((current, worker, ..)) = self.active_attempt(entry).await? {
                if !own.contains(&current) {
                    refused.push(
                        json!({"entry": entry, "attempt": current, "reason": format!(
                        "being worked on by {worker} (attempt {current}); pass that attempt, \
                         or force with a reason")}),
                    );
                }
            }
        }
        Ok(refused)
    }

    /// End every active attempt on `entries` as `state` (after resolve, merge or set_status).
    pub(super) async fn end_attempts_on(
        &self,
        entries: &[i64],
        state: &str,
        reason: &str,
    ) -> Result<()> {
        for &entry in entries {
            if let Some((id, ..)) = self.active_attempt(entry).await? {
                self.end_attempt(id, state, reason, "").await?;
            }
        }
        Ok(())
    }

    /// The attempts on `entry`, newest first, at most [`ATTEMPTS_SHOWN`].
    pub(super) async fn recent_attempts(&self, entry: i64) -> Result<Vec<Value>> {
        let rows = sqlx::query(
            "SELECT id,worker,broker_task,started_at,last_seen_at,lease_minutes,lease_expires_at,
                 state,ended_at,end_reason,handoff_note,takeover_of,had_effect
             FROM work_attempts WHERE entry_id=? ORDER BY id DESC LIMIT ?",
        )
        .bind(entry)
        .bind(ATTEMPTS_SHOWN)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|row| {
                json!({
                    "attempt": row.get::<i64, _>("id"),
                    "worker": row.get::<String, _>("worker"),
                    "broker_task": row.get::<String, _>("broker_task"),
                    "started_at": row.get::<i64, _>("started_at"),
                    "last_seen_at": row.get::<i64, _>("last_seen_at"),
                    "lease_minutes": row.get::<i64, _>("lease_minutes"),
                    "lease_expires_at": row.get::<i64, _>("lease_expires_at"),
                    "state": row.get::<String, _>("state"),
                    "ended_at": row.get::<i64, _>("ended_at"),
                    "end_reason": row.get::<String, _>("end_reason"),
                    "handoff_note": row.get::<String, _>("handoff_note"),
                    "takeover_of": row.get::<Option<i64>, _>("takeover_of"),
                    "had_effect": match row.get::<i64, _>("had_effect") {
                        1 => json!(true),
                        0 => json!(false),
                        _ => Value::Null,
                    },
                })
            })
            .collect())
    }

    /// Apply broker task events (auto-claim and auto-finish, for in-app and local operators alike):
    /// `begin` claims the task's `issues` for its `worker`; `released` ends the task's attempts
    /// with their entries `unverified` by `commit`; `ended` (failed or abandoned) lapses them now
    /// by the lapse rules, with `had_effect`. Returns the ids of the events applied, which the
    /// broker stops listing once told, and notes (`{"task", "text"}`) naming the issues a task
    /// could not claim. Send both in one request: if it fails, the events come back and the
    /// notes with them.
    pub async fn broker_events(&self, events: &[Value]) -> Result<(Vec<Value>, Vec<Value>)> {
        let (mut applied, mut notes) = (Vec::new(), Vec::new());
        for event in events {
            let task = event["task"].as_str().unwrap_or("").trim();
            if task.is_empty() || task.len() > super::COMMIT_LIMIT {
                continue;
            }
            match event["event"].as_str().unwrap_or("") {
                "begin" => {
                    let entries: Vec<i64> = event["issues"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_i64)
                        .filter(|n| *n > 0)
                        .take(100)
                        .collect();
                    if !entries.is_empty() {
                        // A worker who claimed first and began the task later: the task adopts the
                        // live attempt that names no task, so it renews and finishes it.
                        for entry in &entries {
                            sqlx::query(
                                "UPDATE work_attempts SET broker_task=?
                                 WHERE entry_id=? AND state='active' AND broker_task=''",
                            )
                            .bind(task)
                            .bind(entry)
                            .execute(&self.pool)
                            .await?;
                        }
                        let worker = event["worker"].as_str().unwrap_or("broker task");
                        // A repeated begin (new numbers, a reopened task) names entries it holds.
                        let held: Vec<i64> = sqlx::query_scalar(
                            "SELECT entry_id FROM work_attempts
                             WHERE state='active' AND broker_task=? AND lease_expires_at>=?",
                        )
                        .bind(task)
                        .bind(unix_now())
                        .fetch_all(&self.pool)
                        .await?;
                        let wanted: Vec<i64> = entries
                            .into_iter()
                            .filter(|entry| !held.contains(entry))
                            .collect();
                        let claim = self.claim(&wanted, task, &super::clip(worker, 200)).await?;
                        notes.extend(unclaimed_notes(task, &claim));
                    }
                }
                "released" => {
                    // The task's live attempts, and its lapsed ones still newest on their entry (the
                    // session went quiet, then released anyway). Released or taken-over attempts
                    // are left: their worker gave up or someone else holds the entry now.
                    let entries: Vec<i64> = sqlx::query_scalar(
                        "SELECT a.entry_id FROM work_attempts a JOIN entries e ON e.id=a.entry_id
                         WHERE a.broker_task=? AND a.state IN ('active','lapsed')
                         AND e.status IN ('open','in_progress','needs_review')
                         AND a.id=(SELECT MAX(id) FROM work_attempts b WHERE b.entry_id=a.entry_id)",
                    )
                    .bind(task)
                    .fetch_all(&self.pool)
                    .await?;
                    let commit =
                        super::clip(event["commit"].as_str().unwrap_or(""), super::COMMIT_LIMIT);
                    self.end_attempts_on(&entries, "finished", &format!("task {task} released"))
                        .await?;
                    self.resolve(
                        &entries,
                        "unverified",
                        &commit,
                        &format!("Released by broker task {task}; confirm the fix, then mark it resolved."),
                    )
                    .await?;
                }
                "ended" => {
                    let effect = i64::from(event["had_effect"] == true);
                    sqlx::query(
                        "UPDATE work_attempts SET had_effect=MAX(had_effect,?),lease_expires_at=0
                         WHERE state='active' AND broker_task=?",
                    )
                    .bind(effect)
                    .bind(task)
                    .execute(&self.pool)
                    .await?;
                    self.sweep_lapsed(unix_now()).await?;
                }
                _ => continue,
            }
            applied.push(event["id"].clone());
        }
        Ok((applied, notes))
    }

    /// What the build audit poll sends the broker: the tasks of active attempts, and one note for
    /// each forced takeover not told yet (`{"task", "text", "attempt"}`).
    pub async fn broker_request(&self) -> Result<Value> {
        let tasks: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT broker_task FROM work_attempts WHERE state='active' AND broker_task<>''",
        )
        .fetch_all(&self.pool)
        .await?;
        let notes = sqlx::query(
            "SELECT id,entry_id,broker_task,end_reason FROM work_attempts
             WHERE noted=0 AND broker_task<>'' ORDER BY id LIMIT 20",
        )
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|row| {
            json!({
                "attempt": row.get::<i64, _>("id"),
                "task": row.get::<String, _>("broker_task"),
                "text": format!(
                    "Issue #{}: your work attempt {} was {}. Stop work on it, or talk to them.",
                    row.get::<i64, _>("entry_id"),
                    row.get::<i64, _>("id"),
                    row.get::<String, _>("end_reason")
                ),
            })
        })
        .collect::<Vec<_>>();
        Ok(json!({"tasks": tasks, "notes": notes}))
    }

    /// Apply the broker's answer: `{"tasks": {TASK: {"open": bool, "had_effect": bool}}}`, and
    /// the notes in `sent` (attempt ids) the broker reported as `noted`. A listed open task renews its
    /// attempts when the live `renew_from_broker` allows; its effects are recorded either way.
    pub async fn broker_report(&self, answer: &Value, sent: &[i64]) -> Result<()> {
        let now = unix_now();
        let renew = Settings::live().renew_from_broker;
        for (task, state) in answer["tasks"].as_object().into_iter().flatten() {
            let effect = i64::from(state["had_effect"] == true);
            sqlx::query(
                "UPDATE work_attempts SET had_effect=MAX(had_effect,?)
                 WHERE state='active' AND broker_task=?",
            )
            .bind(effect)
            .bind(task)
            .execute(&self.pool)
            .await?;
            if renew && state["open"] == true {
                sqlx::query(
                    "UPDATE work_attempts SET last_seen_at=?,lease_expires_at=?+lease_minutes*60
                     WHERE state='active' AND broker_task=?",
                )
                .bind(now)
                .bind(now)
                .bind(task)
                .execute(&self.pool)
                .await?;
            }
        }
        for id in sent {
            sqlx::query("UPDATE work_attempts SET noted=1 WHERE id=?")
                .bind(id)
                .execute(&self.pool)
                .await?;
        }
        Ok(())
    }

    /// Once per database: entries left `in_progress` by the claims before attempts existed get no
    /// lease. One with a claimed broker task goes to `needs_review` (it may have landed), any other
    /// back to `open`, each with a comment. Returns the changed rows.
    pub(super) async fn migrate_old_claims(&self) -> Result<Vec<Value>> {
        let done: Option<String> =
            sqlx::query_scalar("SELECT value FROM tracker_meta WHERE key='attempts_migrated'")
                .fetch_optional(&self.pool)
                .await?;
        if done.is_some() {
            return Ok(Vec::new());
        }
        let rows: Vec<(i64, String)> = sqlx::query_as(
            "SELECT id,claimed_task FROM entries e WHERE status='in_progress'
             AND NOT EXISTS(SELECT 1 FROM work_attempts a WHERE a.entry_id=e.id AND a.state='active')",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut changed = Vec::new();
        for (entry, task) in rows {
            let to = if task.is_empty() {
                "open"
            } else {
                "needs_review"
            };
            self.set_entry_status(entry, to).await?;
            let note = if task.is_empty() {
                "Claimed before work attempts existed, with no task named; back to open.".to_owned()
            } else {
                format!("Claimed by task {task} before work attempts existed; check whether its work landed.")
            };
            self.comment(entry, &note, "issue tracker").await?;
            changed.push(json!({"entry": entry, "status": to}));
        }
        sqlx::query("INSERT OR IGNORE INTO tracker_meta(key,value) VALUES('attempts_migrated',?)")
            .bind(unix_now().to_string())
            .execute(&self.pool)
            .await?;
        if !changed.is_empty() {
            let rows = Value::from(changed.clone());
            tracing::info!(%rows, "Old issue claims migrated to work attempts");
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::Settings;
    use crate::{Issues, ManageArgs};
    use serde_json::Value;

    fn shipped() -> &'static [u8] {
        include_bytes!("../../../../config/issue_reporting/work-attempts.json")
    }

    #[test]
    fn shipped_settings_parse_and_bounds_hold() {
        let settings = Settings::parse(shipped()).unwrap();
        assert_eq!(settings.lease_minutes, 30);
        let mut value: Value = serde_json::from_slice(shipped()).unwrap();
        value["lease_minutes"] = 100_000.into();
        assert!(Settings::parse(value.to_string().as_bytes()).is_err());
        value["lease_minutes"] = 30.into();
        value["lapse_without_effect"] = "resolved".into();
        assert!(Settings::parse(value.to_string().as_bytes()).is_err());
    }

    async fn tracker_with_entry() -> (tempfile::TempDir, Issues, i64) {
        let folder = tempfile::tempdir().unwrap();
        let issues = Issues::open(folder.path()).await.unwrap();
        let written = issues
            .submit(
                &crate::tests::submission("bug", "Lease test", "Tracker"),
                "sid",
                "admin",
            )
            .await
            .unwrap()
            .unwrap();
        let entry = crate::tests::only_entry(&written);
        (folder, issues, entry)
    }

    fn manage(action: &str, entries: &[i64]) -> ManageArgs {
        ManageArgs {
            action: action.to_owned(),
            entries: Some(entries.to_vec()),
            ..ManageArgs::default()
        }
    }

    async fn status(issues: &Issues, entry: i64) -> String {
        issues.get(entry).await.unwrap().unwrap()["entry"]["status"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn expire(issues: &Issues, attempt: i64) {
        sqlx::query("UPDATE work_attempts SET lease_expires_at=0 WHERE id=?")
            .bind(attempt)
            .execute(&issues.pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_lapsed_attempt_without_a_task_goes_back_to_open() {
        let (_folder, issues, entry) = tracker_with_entry().await;
        let claim = issues
            .manage(&manage("claim", &[entry]), "w1")
            .await
            .unwrap();
        let attempt = claim["attempts"][0]["attempt"].as_i64().unwrap();
        assert_eq!(status(&issues, entry).await, "in_progress");
        expire(&issues, attempt).await;
        assert_eq!(status(&issues, entry).await, "open");
        let got = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(got["attempts"][0]["state"], "lapsed");
    }

    #[tokio::test]
    async fn a_lapsed_task_with_unknown_or_real_effects_needs_review() {
        let (_folder, issues, entry) = tracker_with_entry().await;
        let mut args = manage("claim", &[entry]);
        args.broker_id = Some("task-a".into());
        let claim = issues.manage(&args, "w1").await.unwrap();
        let attempt = claim["attempts"][0]["attempt"].as_i64().unwrap();
        let answer = serde_json::json!({"tasks": {"task-a": {"open": true, "had_effect": true}}});
        issues.broker_report(&answer, &[]).await.unwrap();
        expire(&issues, attempt).await;
        assert_eq!(status(&issues, entry).await, "needs_review");
        assert_eq!(
            issues.get(entry).await.unwrap().unwrap()["attempts"][0]["had_effect"],
            true
        );
    }

    #[tokio::test]
    async fn a_live_attempt_blocks_claims_and_resolves_until_forced() {
        let (_folder, issues, entry) = tracker_with_entry().await;
        let mut args = manage("claim", &[entry]);
        args.broker_id = Some("task-a".into());
        let first = issues.manage(&args, "w1").await.unwrap();
        let attempt = first["attempts"][0]["attempt"].as_i64().unwrap();
        let second = issues
            .manage(&manage("claim", &[entry]), "w2")
            .await
            .unwrap();
        assert_eq!(second["skipped"][0], entry);
        let resolve = issues
            .manage(&manage("resolve", &[entry]), "w2")
            .await
            .unwrap();
        assert_eq!(resolve["refused"][0]["attempt"], attempt);
        assert_eq!(status(&issues, entry).await, "in_progress");
        let mut forced = manage("claim", &[entry]);
        forced.force = Some(true);
        forced.reason = Some("stuck for a day".into());
        let taken = issues.manage(&forced, "w2").await.unwrap();
        assert_eq!(taken["attempts"][0]["takeover_of"], attempt);
        let request = issues.broker_request().await.unwrap();
        assert_eq!(request["notes"][0]["task"], "task-a");
        // The old id is stale now and says what replaced it.
        let mut touch = manage("touch", &[]);
        touch.attempts = Some(vec![attempt]);
        let touched = issues.manage(&touch, "w1").await.unwrap();
        assert!(touched["skipped"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("superseded by attempt"));
    }

    #[tokio::test]
    async fn release_and_resolve_end_the_attempt() {
        let (_folder, issues, entry) = tracker_with_entry().await;
        let claim = issues
            .manage(&manage("claim", &[entry]), "w1")
            .await
            .unwrap();
        let attempt = claim["attempts"][0]["attempt"].as_i64().unwrap();
        let mut release = manage("release", &[]);
        release.attempts = Some(vec![attempt]);
        release.reason = Some("blocked".into());
        release.handoff = Some("needs the broker fix first".into());
        issues.manage(&release, "w1").await.unwrap();
        assert_eq!(status(&issues, entry).await, "open");
        let again = issues
            .manage(&manage("claim", &[entry]), "w2")
            .await
            .unwrap();
        assert_eq!(again["attempts"][0]["takeover_of"], attempt);
        let mut resolve = manage("resolve", &[entry]);
        resolve.attempts = Some(vec![again["attempts"][0]["attempt"].as_i64().unwrap()]);
        issues.manage(&resolve, "w2").await.unwrap();
        let got = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(got["entry"]["status"], "resolved");
        assert_eq!(got["attempts"][0]["state"], "finished");
    }

    /// The operator path and the in-app path reach the tracker the same way: broker events.
    #[tokio::test]
    async fn broker_events_claim_at_begin_and_finish_at_release() {
        let (_folder, issues, entry) = tracker_with_entry().await;
        let begin = serde_json::json!([{"id": "e1", "task": "t-local", "event": "begin",
                                        "issues": [entry], "worker": "t480/claude-code"}]);
        let (applied, notes) = issues
            .broker_events(begin.as_array().unwrap())
            .await
            .unwrap();
        assert_eq!(applied, vec![serde_json::json!("e1")]);
        assert!(notes.is_empty());
        assert_eq!(status(&issues, entry).await, "in_progress");
        let released = serde_json::json!([{"id": "e2", "task": "t-local", "event": "released",
                                           "commit": "abc123"}]);
        issues
            .broker_events(released.as_array().unwrap())
            .await
            .unwrap();
        let got = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(got["entry"]["status"], "unverified");
        assert_eq!(got["entry"]["resolution_commit"], "abc123");
        assert_eq!(got["attempts"][0]["state"], "finished");
        // An in-app task that failed after applying work goes to review, never back to open.
        let (_f2, issues, entry) = tracker_with_entry().await;
        let events = serde_json::json!([
            {"id": "a", "task": "t-app", "event": "begin", "issues": [entry], "worker": "admin"},
            {"id": "b", "task": "t-app", "event": "ended", "had_effect": true}]);
        issues
            .broker_events(events.as_array().unwrap())
            .await
            .unwrap();
        assert_eq!(status(&issues, entry).await, "needs_review");
    }

    #[tokio::test]
    async fn a_begin_says_what_it_could_not_claim_and_a_repeat_claims_a_lapsed_entry_again() {
        let (_folder, issues, entry) = tracker_with_entry().await;
        let begin = |task: &str, entries: &[i64]| {
            vec![
                serde_json::json!({"id": "b", "task": task, "event": "begin",
                                    "issues": entries, "worker": "w"}),
            ]
        };
        let (_, notes) = issues
            .broker_events(&begin("t1", &[entry, entry + 999]))
            .await
            .unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["task"], "t1");
        let text = notes[0]["text"].as_str().unwrap();
        assert!(text.contains(&format!("#{}: no such entry", entry + 999)));
        assert!(!text.contains(&format!("#{entry}:")));
        // Begun again while the attempt lives: nothing to say, and the attempt stays.
        let (_, notes) = issues.broker_events(&begin("t1", &[entry])).await.unwrap();
        assert!(notes.is_empty());
        // Another task hears who holds it.
        let (_, notes) = issues.broker_events(&begin("t2", &[entry])).await.unwrap();
        assert!(notes[0]["text"]
            .as_str()
            .unwrap()
            .contains("being worked on by w"));
        // Lapsed, then reopened: the same begin claims it again.
        let got = issues.get(entry).await.unwrap().unwrap();
        expire(&issues, got["attempts"][0]["attempt"].as_i64().unwrap()).await;
        assert_eq!(status(&issues, entry).await, "needs_review");
        issues.broker_events(&begin("t1", &[entry])).await.unwrap();
        assert_eq!(status(&issues, entry).await, "in_progress");
        // Expired but not swept yet: the begin claims it again as well.
        let got = issues.get(entry).await.unwrap().unwrap();
        let live = got["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|attempt| attempt["state"] == "active")
            .unwrap();
        expire(&issues, live["attempt"].as_i64().unwrap()).await;
        issues.broker_events(&begin("t1", &[entry])).await.unwrap();
        assert_eq!(status(&issues, entry).await, "in_progress");
        // A fixed entry is named with its status.
        issues.resolve(&[entry], "resolved", "c", "").await.unwrap();
        issues
            .end_attempts_on(&[entry], "finished", "done")
            .await
            .unwrap();
        let (_, notes) = issues.broker_events(&begin("t3", &[entry])).await.unwrap();
        assert!(notes[0]["text"]
            .as_str()
            .unwrap()
            .contains("it is resolved"));
    }

    #[tokio::test]
    async fn a_refused_merge_keeps_the_attempt() {
        let (_folder, issues, entry) = tracker_with_entry().await;
        issues
            .manage(&manage("claim", &[entry]), "w1")
            .await
            .unwrap();
        let mut merge = manage("merge", &[]);
        merge.entry = Some(entry);
        merge.into = Some(entry + 999);
        issues.manage(&merge, "w1").await.unwrap();
        let got = issues.get(entry).await.unwrap().unwrap();
        assert_eq!(got["attempts"][0]["state"], "active");
    }

    #[tokio::test]
    async fn a_task_adopts_an_earlier_claim_and_releases_after_a_lapse() {
        let (_folder, issues, entry) = tracker_with_entry().await;
        assert!(crate::check_manage(&manage("claim", &[entry])).is_none());
        let claim = issues
            .manage(&manage("claim", &[entry]), "w1")
            .await
            .unwrap();
        let attempt = claim["attempts"][0]["attempt"].as_i64().unwrap();
        let begin =
            serde_json::json!([{"id": "b", "task": "t9", "event": "begin", "issues": [entry]}]);
        issues
            .broker_events(begin.as_array().unwrap())
            .await
            .unwrap();
        assert_eq!(
            issues.get(entry).await.unwrap().unwrap()["attempts"][0]["broker_task"],
            "t9"
        );
        let report = serde_json::json!({"tasks": {"t9": {"open": false, "had_effect": false}}});
        issues.broker_report(&report, &[]).await.unwrap();
        expire(&issues, attempt).await;
        assert_eq!(status(&issues, entry).await, "open");
        let released =
            serde_json::json!([{"id": "r", "task": "t9", "event": "released", "commit": "c1"}]);
        issues
            .broker_events(released.as_array().unwrap())
            .await
            .unwrap();
        assert_eq!(status(&issues, entry).await, "unverified");
    }

    #[tokio::test]
    async fn old_claims_migrate_once() {
        let (_folder, issues, entry) = tracker_with_entry().await;
        sqlx::query("UPDATE entries SET status='in_progress',claimed_task='t' WHERE id=?")
            .bind(entry)
            .execute(&issues.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM tracker_meta")
            .execute(&issues.pool)
            .await
            .unwrap();
        let changed = issues.migrate_old_claims().await.unwrap();
        assert_eq!(changed[0]["status"], "needs_review");
        assert!(issues.migrate_old_claims().await.unwrap().is_empty());
    }
}
