//! Daily usage ledger in the shared `app.db`: per requester and per agent, per UTC day, the
//! model turns, tokens and known provider cost (numbers and ids only, no content). Daily turn
//! limits (account levels' `daily_turns`; agents' capability levels set their own) are
//! checked against it at message admission and before each model turn; cost is recorded and
//! shown, never limited (plus tier spec 8.1). Rows older than [`RETENTION_DAYS`] are deleted by
//! the first write of each day.
//!
//! Beside it, the usage feed (plus tier spec 8.6): `usage_turns`, one append-only row per run
//! flush with the tokens, compute time and cost the run added since its last flush, named by
//! agent owner, agent, requester and model; and `usage_owner`, the agent owner's day and month
//! totals, and `usage_agent`, each agent's day and month totals per model (its owner's
//! Dashboard page reads them). A run flushes during a model call at most once a minute (inside
//! that call's ledger transaction) and once when it finishes, stops, pauses or parks; nothing
//! else is written per model or tool call. A flush also happens when a run's model changes
//! (failover, a mode or composer change), charging the earlier model's tokens to it; after a loop
//! restart the first switch is not split. `usage_marks` holds what each run has flushed, so a repeated or
//! recovered flush adds only the difference. In a loop process both writes are queued for its
//! shared-database writer ([`crate::usage_writer`]) instead of being made inside the run step.
//! Run status and compaction calls may be served by another model than the run's: the feed names
//! the model that served them, under marks of their own (`<run>:status:<entry>`,
//! `<run>:compaction:<entry>`). The daily counts leave Run status calls out.
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::{Sqlite, SqlitePool, Transaction};
use std::sync::atomic::{AtomicI64, Ordering};
use webagent_access::authority::LiveAccess;
use webagent_access::run_limits::daily_refusal;
use webagent_models::model_selection::Candidate;

/// Usage of one requester (the account that sent the run's message).
pub const REQUESTER: &str = "requester";
/// Usage of one agent by non-administrators.
pub const AGENT: &str = "agent";
/// Platform usage of catalog-model probes; counts for no user's limit or billing.
pub const PLATFORM: &str = "platform";
/// Command processor time of one run (its `cpu_ms`, on the days its commands ran).
pub const RUN: &str = "run";
/// Command processor time on all of one owner's agents per day (non-administrator requesters).
pub const OWNER: &str = "owner";
/// Days of rows kept (today included).
pub const RETENTION_DAYS: i64 = 35;

/// One model call's numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Turn {
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// Known provider cost in millionths of a US dollar (0 when not reported).
    pub cost_micros: u64,
    /// The agent's payer is charged for it ([`paid`]): it does not count toward the requester's
    /// daily model calls.
    pub paid: bool,
}

impl Turn {
    /// The call `webagent_usage::record` just stored as `run.usage.latest` (null: a turn only).
    #[must_use]
    pub fn latest(run: &serde_json::Value, paid: bool) -> Self {
        let latest = &run["usage"]["latest"];
        Self {
            input_tokens: latest["input_tokens"].as_u64().unwrap_or(0),
            output_tokens: latest["output_tokens"].as_u64().unwrap_or(0),
            cost_micros: latest["cost_usd"]
                .as_f64()
                .filter(|cost| cost.is_finite() && *cost >= 0.0)
                .map_or(0, |cost| (cost * 1_000_000.0).round() as u64),
            paid,
        }
    }
}

/// Whether a call to `candidate` under `access` is charged to the agent's payer: a catalog model
/// while billing charges for them. Such a call is limited by the payer's balance, not by the
/// daily model calls.
#[must_use]
pub fn paid(candidate: &Candidate, access: &LiveAccess) -> bool {
    access.owner_catalog.charged && candidate.catalog_model()
}

/// [`paid`] for `entry_id` in the plan of `view`, the run view a call is made on.
#[must_use]
pub fn paid_call(view: &Value, entry_id: &str, access: &LiveAccess) -> bool {
    access.owner_catalog.charged && catalog_entry(view, entry_id)
}

/// [`paid`] for the call `run` makes now.
#[must_use]
pub fn paid_step(run: &Value, access: &LiveAccess) -> bool {
    let index = run["failover_state"]["candidate_index"]
        .as_u64()
        .and_then(|index| usize::try_from(index).ok())
        .unwrap_or(0);
    access.owner_catalog.charged && catalog_candidate(&run["selection_plan"]["candidates"][index])
}

/// Whether `entry_id` is a catalog model in the plan of `view`.
#[must_use]
pub fn catalog_entry(view: &Value, entry_id: &str) -> bool {
    view["selection_plan"]["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|candidate| candidate["entry_id"] == entry_id && catalog_candidate(candidate))
}

fn catalog_candidate(candidate: &Value) -> bool {
    serde_json::from_value::<Candidate>(candidate.clone())
        .is_ok_and(|candidate| candidate.catalog_model())
}

/// The UTC day number of a Unix time.
#[must_use]
pub fn day(unix_seconds: u64) -> i64 {
    i64::try_from(unix_seconds / 86_400).unwrap_or(i64::MAX)
}

fn today() -> i64 {
    day(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs()))
}

/// Create the tables; idempotent.
pub fn schema(pool: &SqlitePool) -> impl std::future::Future<Output = Result<()>> + Send + '_ {
    webagent_boundary::future(schema_body(pool))
}
async fn schema_body(pool: &SqlitePool) -> Result<()> {
    sqlx::query("CREATE TABLE IF NOT EXISTS usage_turns(seq INTEGER PRIMARY KEY AUTOINCREMENT,owner_id TEXT NOT NULL,agent_id TEXT NOT NULL,requester_id TEXT NOT NULL,model TEXT NOT NULL,catalog INTEGER NOT NULL,input_tokens INTEGER NOT NULL,cached_input_tokens INTEGER NOT NULL,output_tokens INTEGER NOT NULL,compute_ms INTEGER NOT NULL,cost_micros INTEGER,finished_at INTEGER NOT NULL)")
        .execute(pool)
        .await?;
    sqlx::query("CREATE INDEX IF NOT EXISTS usage_turns_finished ON usage_turns(finished_at)")
        .execute(pool)
        .await?;
    // One agent's people (Members and access).
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS usage_turns_agent ON usage_turns(agent_id,finished_at)",
    )
    .execute(pool)
    .await?;
    sqlx::query("CREATE TABLE IF NOT EXISTS usage_owner(owner_id TEXT NOT NULL,period TEXT NOT NULL,number INTEGER NOT NULL,input_tokens INTEGER NOT NULL DEFAULT 0,cached_input_tokens INTEGER NOT NULL DEFAULT 0,output_tokens INTEGER NOT NULL DEFAULT 0,compute_ms INTEGER NOT NULL DEFAULT 0,cost_micros INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(owner_id,period,number)) WITHOUT ROWID")
        .execute(pool)
        .await?;
    sqlx::query("CREATE TABLE IF NOT EXISTS usage_marks(run_id TEXT PRIMARY KEY,owner_id TEXT NOT NULL,agent_id TEXT NOT NULL,requester_id TEXT NOT NULL,model TEXT NOT NULL,catalog INTEGER NOT NULL,input_tokens INTEGER NOT NULL,cached_input_tokens INTEGER NOT NULL,output_tokens INTEGER NOT NULL,compute_ms INTEGER NOT NULL,cost_micros INTEGER NOT NULL,flushed_at INTEGER NOT NULL,calls INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID")
        .execute(pool)
        .await?;
    // Marks made before model calls were counted.
    let has: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pragma_table_info('usage_marks') WHERE name='calls'",
    )
    .fetch_one(pool)
    .await?;
    if has == 0 {
        sqlx::query("ALTER TABLE usage_marks ADD COLUMN calls INTEGER NOT NULL DEFAULT 0")
            .execute(pool)
            .await?;
    }
    // Each agent's model calls and usage per model, per UTC day and month (`cost_micros` null
    // while no flush of that model reported a cost; `own_cost_micros` is the part of models the
    // agent's owner connected, all that anybody but an administrator is shown).
    sqlx::query("CREATE TABLE IF NOT EXISTS usage_agent(agent_id TEXT NOT NULL,period TEXT NOT NULL,number INTEGER NOT NULL,model TEXT NOT NULL,calls INTEGER NOT NULL DEFAULT 0,input_tokens INTEGER NOT NULL DEFAULT 0,cached_input_tokens INTEGER NOT NULL DEFAULT 0,output_tokens INTEGER NOT NULL DEFAULT 0,compute_ms INTEGER NOT NULL DEFAULT 0,cost_micros INTEGER,own_cost_micros INTEGER,PRIMARY KEY(agent_id,period,number,model)) WITHOUT ROWID")
        .execute(pool)
        .await?;
    // Tables made before the cost of the owner's own models was kept apart.
    let has: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pragma_table_info('usage_agent') WHERE name='own_cost_micros'",
    )
    .fetch_one(pool)
    .await?;
    if has == 0 {
        sqlx::query("ALTER TABLE usage_agent ADD COLUMN own_cost_micros INTEGER")
            .execute(pool)
            .await?;
    }
    sqlx::query("CREATE TABLE IF NOT EXISTS usage_daily(scope TEXT NOT NULL,id TEXT NOT NULL,day INTEGER NOT NULL,turns INTEGER NOT NULL DEFAULT 0,input_tokens INTEGER NOT NULL DEFAULT 0,output_tokens INTEGER NOT NULL DEFAULT 0,cost_micros INTEGER NOT NULL DEFAULT 0,cpu_ms INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(scope,id,day))")
        .execute(pool)
        .await?;
    // Tables made before command processor time was counted.
    let has: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pragma_table_info('usage_daily') WHERE name='cpu_ms'",
    )
    .fetch_one(pool)
    .await?;
    if has == 0 {
        sqlx::query("ALTER TABLE usage_daily ADD COLUMN cpu_ms INTEGER NOT NULL DEFAULT 0")
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// The last day this process pruned old rows.
static PRUNED: AtomicI64 = AtomicI64::new(i64::MIN);

/// Add one model call on `day` to the requester and, for a non-administrator, to the agent.
pub async fn record_on(
    pool: &SqlitePool,
    requester: &str,
    agent: Option<&str>,
    day: i64,
    turn: Turn,
) -> Result<()> {
    record_with(pool, requester, agent, day, turn, None).await
}

/// [`record_on`], also flushing a run's usage feed in the same transaction when one is given.
async fn record_with(
    pool: &SqlitePool,
    requester: &str,
    agent: Option<&str>,
    day: i64,
    turn: Turn,
    flush: Option<(&str, &RunParty, RunTotals)>,
) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    turn_in(&mut tx, requester, agent, day, turn).await?;
    if let Some((run, party, totals)) = flush {
        flush_in(&mut tx, run, Some(party), totals, now()).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Record one answered model health probe. An own-model probe counts like a normal call for the
/// connection owner (tokens, cost and a daily call). A catalog-model probe counts for no user's
/// limit or billing and is stored as platform usage.
pub async fn record_probe(
    pool: &SqlitePool,
    owner: Option<&str>,
    catalog: bool,
    response: &Value,
) -> Result<()> {
    let usage = response.get("usage").cloned().unwrap_or(Value::Null);
    let input = usage["input_tokens"]
        .as_u64()
        .or_else(|| usage["prompt_tokens"].as_u64())
        .unwrap_or(0);
    let output = usage["output_tokens"]
        .as_u64()
        .or_else(|| usage["completion_tokens"].as_u64())
        .unwrap_or(0);
    let cost_micros = usage["cost_usd"]
        .as_f64()
        .filter(|cost| cost.is_finite() && *cost >= 0.0)
        .map_or(0, |cost| (cost * 1_000_000.0).round() as u64);
    let day = today();
    if catalog {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("INSERT INTO usage_daily(scope,id,day,turns,input_tokens,output_tokens,cost_micros) VALUES(?,?,?,0,?,?,?) ON CONFLICT(scope,id,day) DO UPDATE SET input_tokens=input_tokens+excluded.input_tokens,output_tokens=output_tokens+excluded.output_tokens,cost_micros=cost_micros+excluded.cost_micros")
            .bind(PLATFORM)
            .bind(PLATFORM)
            .bind(day)
            .bind(i64::try_from(input).unwrap_or(i64::MAX))
            .bind(i64::try_from(output).unwrap_or(i64::MAX))
            .bind(i64::try_from(cost_micros).unwrap_or(i64::MAX))
            .execute(&mut *tx)
            .await?;
        prune_in(&mut tx, day).await?;
        tx.commit().await?;
        Ok(())
    } else if let Some(owner) = owner.filter(|owner| !owner.is_empty()) {
        let turn = Turn {
            input_tokens: input,
            output_tokens: output,
            cost_micros,
            paid: false,
        };
        record_on(pool, owner, None, day, turn).await
    } else {
        Ok(())
    }
}

/// One model call's daily counts inside `tx` (the ledger write of [`record_with`] and of the
/// loop's shared-database writer, [`crate::usage_writer`]). A paid call adds its tokens and cost
/// to both, but no turn to the requester's, which the daily limit reads.
pub(crate) async fn turn_in(
    tx: &mut Transaction<'_, Sqlite>,
    requester: &str,
    agent: Option<&str>,
    day: i64,
    turn: Turn,
) -> Result<()> {
    let mine = i64::from(!turn.paid);
    for (scope, id, turns) in [(REQUESTER, Some(requester), mine), (AGENT, agent, 1)] {
        let Some(id) = id else { continue };
        sqlx::query("INSERT INTO usage_daily(scope,id,day,turns,input_tokens,output_tokens,cost_micros) VALUES(?,?,?,?,?,?,?) ON CONFLICT(scope,id,day) DO UPDATE SET turns=turns+excluded.turns,input_tokens=input_tokens+excluded.input_tokens,output_tokens=output_tokens+excluded.output_tokens,cost_micros=cost_micros+excluded.cost_micros")
            .bind(scope)
            .bind(id)
            .bind(day)
            .bind(turns)
            .bind(i64::try_from(turn.input_tokens).unwrap_or(i64::MAX))
            .bind(i64::try_from(turn.output_tokens).unwrap_or(i64::MAX))
            .bind(i64::try_from(turn.cost_micros).unwrap_or(i64::MAX))
            .execute(&mut **tx)
            .await?;
    }
    prune_in(tx, day).await?;
    Ok(())
}

/// Delete usage rows older than the retention window once per new day in this process.
async fn prune_in(tx: &mut Transaction<'_, Sqlite>, day: i64) -> Result<()> {
    if PRUNED.swap(day, Ordering::Relaxed) != day {
        sqlx::query("DELETE FROM usage_daily WHERE day<?")
            .bind(day - RETENTION_DAYS + 1)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// Whether a call by `principal` also counts for its agent: not for an administrator, and
/// not for a test account, whose usage stays under the test account so a test never uses
/// up an agent's daily allowance that real users share.
#[must_use]
pub fn charges_agent(principal: &webagent_access::Principal) -> bool {
    !principal.administrator() && !principal.test_account
}

/// Add one model call made for `access` (its requester and agent) today; `run` is the run
/// record holding that call, whose usage feed is flushed with it when a minute has passed
/// since its last flush (or at its first call). In a loop process the write is queued for the
/// shared-database writer ([`crate::usage_writer`]), which the daily-limit check counts while
/// it is queued; elsewhere (or while that writer stops) it is written here.
pub async fn record(pool: &SqlitePool, access: &LiveAccess, turn: Turn, run: &Value) -> Result<()> {
    let agent = charges_agent(&access.principal).then_some(access.agent_id.as_str());
    let now = now();
    let party = RunParty::of(access, run);
    let totals = RunTotals::of(run);
    let mut switched = false;
    if let Some(id) = run["id"].as_str() {
        if let Some((old, old_totals)) = model_switch(id, &party, totals) {
            // The earlier model's unflushed calls, as of the end of its last call, go under it;
            // the new model's call below then flushes at once, so the mark names it.
            switched = true;
            submit_flush(pool, id, Some(old), old_totals, now).await?;
        }
    }
    let due = run["id"]
        .as_str()
        .filter(|id| switched || flush_due(id, now));
    let record = crate::usage_writer::Record::Turn {
        requester: access.principal.user_id.clone(),
        agent: agent.map(str::to_owned),
        day: today(),
        turn,
        flush: due.map(|id| (id.to_owned(), party, totals)),
        at: now,
    };
    if let Err(crate::usage_writer::Record::Turn {
        requester,
        agent,
        day,
        turn,
        flush,
        ..
    }) = crate::usage_writer::submit(pool, record).await
    {
        let flush = flush
            .as_ref()
            .map(|(id, party, totals)| (id.as_str(), party, *totals));
        record_with(pool, &requester, agent.as_deref(), day, turn, flush).await?;
    }
    if let Some(id) = due {
        flushed(id, now, false);
    }
    Ok(())
}

/// One scope's model turns on `day` (zero when no row exists).
pub async fn used(pool: &SqlitePool, scope: &str, id: &str, day: i64) -> Result<u64> {
    let turns: Option<i64> =
        sqlx::query_scalar("SELECT turns FROM usage_daily WHERE scope=? AND id=? AND day=?")
            .bind(scope)
            .bind(id)
            .bind(day)
            .fetch_optional(pool)
            .await?;
    Ok(turns.map_or(0, |turns| u64::try_from(turns).unwrap_or(0)))
}

/// One scope's model turns on `day` as the daily limits count them: the stored ones plus this
/// process's queued, not yet written ones (LOOP-WRITER), so a queue never lets a run pass its
/// limit.
pub async fn counted(pool: &SqlitePool, scope: &str, id: &str, day: i64) -> Result<u64> {
    Ok(used(pool, scope, id, day).await? + crate::usage_writer::pending(pool, scope, id, day))
}

/// Why `access`'s requester may not use another model turn on its agent on `day`, or `None`.
/// Administrators are never limited. Reads only the ledger rows a limit applies to.
pub async fn refusal_on(
    pool: &SqlitePool,
    access: &LiveAccess,
    day: i64,
) -> Result<Option<String>> {
    if access.principal.administrator() {
        return Ok(None);
    }
    // A guest using someone else's agent is the owner's visitor: when the owner's plan sets a
    // visitor ceiling, that (enforced per agent at message admission) replaces the guest
    // account's own daily limit. Without one, the guest's own limit still applies.
    let owner_pays = access.principal.role == webagent_access::Role::Guest
        && access.agent_owner_id != access.principal.user_id
        && access.owner_totals().visitor_daily_turns.is_some();
    if let Some(limit) = access.tier.daily_turns.filter(|_| !owner_pays) {
        let mine = counted(pool, REQUESTER, &access.principal.user_id, day).await?;
        if let Some(refusal) = daily_refusal(mine, Some(limit), "your account level") {
            return Ok(Some(refusal));
        }
    }
    Ok(None)
}

/// Add one finished command's processor time to its run, to its requester's day and, when
/// given, to the agent owner's day.
pub async fn record_command_on(
    pool: &SqlitePool,
    requester: &str,
    run: &str,
    owner: Option<&str>,
    day: i64,
    cpu_ms: u64,
) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    for (scope, id) in [
        (REQUESTER, Some(requester)),
        (RUN, Some(run)),
        (OWNER, owner),
    ] {
        let Some(id) = id else { continue };
        sqlx::query("INSERT INTO usage_daily(scope,id,day,cpu_ms) VALUES(?,?,?,?) ON CONFLICT(scope,id,day) DO UPDATE SET cpu_ms=cpu_ms+excluded.cpu_ms")
            .bind(scope)
            .bind(id)
            .bind(day)
            .bind(i64::try_from(cpu_ms).unwrap_or(i64::MAX))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// [`record_command_on`] for today, for `access`'s requester and (unless an administrator or
/// test account ran it) the agent's owner.
pub async fn record_command(
    pool: &SqlitePool,
    access: &LiveAccess,
    run: &str,
    cpu_ms: u64,
) -> Result<()> {
    let owner = (charges_agent(&access.principal) && !access.agent_owner_id.is_empty())
        .then_some(access.agent_owner_id.as_str());
    let day = today();
    record_command_on(pool, &access.principal.user_id, run, owner, day, cpu_ms).await?;
    compute_alerts(pool, access, day, cpu_ms).await
}

/// Command processor milliseconds on all of `owner`'s agents on UTC day `day`.
pub async fn owner_compute_ms(pool: &SqlitePool, owner: &str, day: i64) -> Result<u64> {
    let used: Option<i64> =
        sqlx::query_scalar("SELECT cpu_ms FROM usage_daily WHERE scope=? AND id=? AND day=?")
            .bind(OWNER)
            .bind(owner)
            .bind(day)
            .fetch_optional(pool)
            .await?;
    Ok(u64::try_from(used.unwrap_or(0)).unwrap_or(0))
}

/// Why `access`'s requester may not start another command in `run` on `day`: the run's or the
/// account's command processor time is used up. Administrators are never limited.
pub async fn command_refusal_on(
    pool: &SqlitePool,
    access: &LiveAccess,
    run: &str,
    day: i64,
) -> Result<Option<String>> {
    if access.principal.administrator() {
        return Ok(None);
    }
    let limits = access.run_limits;
    if let Some(limit) = limits.command_cpu_seconds_per_run {
        let used: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(cpu_ms),0) FROM usage_daily WHERE scope=? AND id=?",
        )
        .bind(RUN)
        .bind(run)
        .fetch_one(pool)
        .await?;
        if used >= i64::from(limit) * 1000 {
            return Ok(Some(format!(
                "Command budget used: this run's commands have used their {limit} seconds of processor time. Start a new run to continue."
            )));
        }
    }
    if let Some(limit) = limits.command_cpu_seconds_per_user_day {
        let used: Option<i64> =
            sqlx::query_scalar("SELECT cpu_ms FROM usage_daily WHERE scope=? AND id=? AND day=?")
                .bind(REQUESTER)
                .bind(&access.principal.user_id)
                .bind(day)
                .fetch_optional(pool)
                .await?;
        if used.unwrap_or(0) >= i64::from(limit) * 1000 {
            return Ok(Some(format!(
                "Command budget used: your account's commands have used their {limit} seconds of processor time today. It resets at 00:00 UTC."
            )));
        }
    }
    // The owner's plan: processor time on all their agents together today.
    if let Some(limit) = access.owner_totals().compute_seconds_per_day {
        let used: Option<i64> =
            sqlx::query_scalar("SELECT cpu_ms FROM usage_daily WHERE scope=? AND id=? AND day=?")
                .bind(OWNER)
                .bind(&access.agent_owner_id)
                .bind(day)
                .fetch_optional(pool)
                .await?;
        if used.unwrap_or(0) >= i64::from(limit) * 1000 {
            return Ok(Some(format!(
                "Compute limit reached: this agent's owner's plan allows {} of commands a day on all their agents. It resets at 00:00 UTC.",
                minutes(limit)
            )));
        }
    }
    Ok(None)
}

/// Owner limit alerts waiting to become notices: one row per owner, limit, period and level
/// (80 or 100 percent), so each is raised once; `limit_value` is the limit it was raised at.
/// Delivered rows are deleted once older than [`ALERTS_KEPT_DAYS`].
const ALERTS_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS owner_alerts(owner_id TEXT NOT NULL,kind TEXT NOT NULL,period INTEGER NOT NULL,level INTEGER NOT NULL,limit_value INTEGER NOT NULL,delivered INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(owner_id,kind,period,level)) WITHOUT ROWID";
/// Days delivered owner alerts are kept (they stop a repeat on the same day).
pub const ALERTS_KEPT_DAYS: i64 = 2;
/// Owner alert kinds. The agent kinds are stored as `<kind>@<agent id>` ([`agent_alert`]).
pub const ALERT_COMPUTE: &str = "compute";
pub const ALERT_RUNS: &str = "runs_at_once";
/// An agent's people of the last 30 days.
pub const ALERT_AGENT_USERS: &str = "agent_users";
/// An agent's people with a run going at once.
pub const ALERT_AGENT_AT_ONCE: &str = "agent_users_at_once";
/// People on an agent reached their level's limits (messages or runs at once); level 100 only.
pub const ALERT_LEVEL_LIMITS: &str = "level_limits";

/// The stored kind of an alert about one agent.
#[must_use]
pub fn agent_alert(kind: &str, agent: &str) -> String {
    format!("{kind}@{agent}")
}

/// Raise `owner`'s alert for `kind` at `level` percent of `limit` on UTC day `period` (once),
/// and bring their `owner_alert` due row to now so the API turns it into a notice.
pub async fn raise_owner_alert(
    pool: &SqlitePool,
    owner: &str,
    kind: &str,
    period: i64,
    level: u32,
    limit: u32,
) -> Result<()> {
    sqlx::query(ALERTS_SCHEMA).execute(pool).await?;
    let added = sqlx::query("INSERT INTO owner_alerts(owner_id,kind,period,level,limit_value) VALUES(?,?,?,?,?) ON CONFLICT DO NOTHING")
        .bind(owner)
        .bind(kind)
        .bind(period)
        .bind(level)
        .bind(limit)
        .execute(pool)
        .await?
        .rows_affected();
    if added > 0 {
        crate::due::earlier(
            pool,
            owner,
            crate::due::OWNER_ALERT,
            u64::try_from(now()).unwrap_or(0),
        )
        .await?;
    }
    Ok(())
}

/// `owner`'s undelivered alerts (kind, level, limit), marked delivered; old delivered rows go.
pub fn take_owner_alerts<'a>(
    pool: &'a SqlitePool,
    owner: &'a str,
) -> impl std::future::Future<Output = Result<Vec<(String, u32, u32)>>> + Send + 'a {
    webagent_boundary::future(take_owner_alerts_body(pool, owner))
}
async fn take_owner_alerts_body(pool: &SqlitePool, owner: &str) -> Result<Vec<(String, u32, u32)>> {
    sqlx::query(ALERTS_SCHEMA).execute(pool).await?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let rows: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT kind,level,limit_value FROM owner_alerts WHERE owner_id=? AND delivered=0 ORDER BY period,kind,level",
    )
    .bind(owner)
    .fetch_all(&mut *tx)
    .await?;
    sqlx::query("UPDATE owner_alerts SET delivered=1 WHERE owner_id=? AND delivered=0")
        .bind(owner)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM owner_alerts WHERE owner_id=? AND delivered=1 AND period<?")
        .bind(owner)
        .bind(today() - ALERTS_KEPT_DAYS)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(rows
        .into_iter()
        .map(|(kind, level, limit)| {
            (
                kind,
                u32::try_from(level).unwrap_or(0),
                u32::try_from(limit).unwrap_or(0),
            )
        })
        .collect())
}

/// The percent levels `used_before` → `used_after` (of `limit`) crossed: 80 and/or 100.
#[must_use]
pub fn crossed(used_before: u64, used_after: u64, limit: u64) -> Vec<u32> {
    [80_u32, 100]
        .into_iter()
        .filter(|level| {
            let mark = limit.saturating_mul(u64::from(*level)).div_ceil(100);
            limit > 0 && used_before < mark && used_after >= mark
        })
        .collect()
}

/// After a command: raise the owner's compute alerts its time crossed (owners with a limit).
async fn compute_alerts(
    pool: &SqlitePool,
    access: &LiveAccess,
    day: i64,
    cpu_ms: u64,
) -> Result<()> {
    let Some(limit) = access.owner_totals().compute_seconds_per_day else {
        return Ok(());
    };
    if !charges_agent(&access.principal) || access.agent_owner_id.is_empty() {
        return Ok(());
    }
    let used: Option<i64> =
        sqlx::query_scalar("SELECT cpu_ms FROM usage_daily WHERE scope=? AND id=? AND day=?")
            .bind(OWNER)
            .bind(&access.agent_owner_id)
            .bind(day)
            .fetch_optional(pool)
            .await?;
    let after = u64::try_from(used.unwrap_or(0)).unwrap_or(0);
    for level in crossed(after.saturating_sub(cpu_ms), after, u64::from(limit) * 1000) {
        raise_owner_alert(
            pool,
            &access.agent_owner_id,
            ALERT_COMPUTE,
            day,
            level,
            limit,
        )
        .await?;
    }
    Ok(())
}

/// `owner`'s alerts raised on UTC day `day` (kind, level, limit), delivered or not: the
/// limit notices their Dashboard shows.
pub async fn current_owner_alerts(
    pool: &SqlitePool,
    owner: &str,
    day: i64,
) -> Result<Vec<(String, u32, u32)>> {
    sqlx::query(ALERTS_SCHEMA).execute(pool).await?;
    let rows: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT kind,level,limit_value FROM owner_alerts WHERE owner_id=? AND period=? ORDER BY kind,level",
    )
    .bind(owner)
    .bind(day)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(kind, level, limit)| {
            (
                kind,
                u32::try_from(level).unwrap_or(0),
                u32::try_from(limit).unwrap_or(0),
            )
        })
        .collect())
}

/// The owner's notice for an alert (counts only; no names of the people who used it).
/// `kind` may name an agent (`<kind>@<agent>`); `agent_name` is that agent's name.
#[must_use]
pub fn alert_text(kind: &str, level: u32, limit: u32, agent_name: Option<&str>) -> Option<String> {
    let (kind, agent) = kind
        .split_once('@')
        .map_or((kind, None), |(kind, agent)| (kind, Some(agent)));
    // The agent as a sentence's subject, and in the middle of one.
    let (name, named) = match (agent, agent_name) {
        (Some(_), Some(agent)) => (
            format!("Your agent “{agent}”"),
            format!("your agent “{agent}”"),
        ),
        _ => (
            "One of your agents".to_owned(),
            "one of your agents".to_owned(),
        ),
    };
    Some(match (kind, level) {
        (ALERT_COMPUTE, 80) => format!(
            "Your agents have used 80% of your plan's {} of commands today. It resets at 00:00 UTC.",
            minutes(limit)
        ),
        (ALERT_COMPUTE, 100) => format!(
            "Your agents have used all of your plan's {} of commands today; further commands wait until 00:00 UTC.",
            minutes(limit)
        ),
        (ALERT_RUNS, 80) => format!(
            "Your agents are using 80% of your plan's {limit} runs at once."
        ),
        (ALERT_RUNS, 100) => format!(
            "Your agents reached your plan's {limit} runs at once; new messages wait until a run finishes."
        ),
        (ALERT_AGENT_USERS, 80) => format!(
            "{name} has had 80% of its {limit} people in the last 30 days."
        ),
        (ALERT_AGENT_USERS, 100) => format!(
            "{name} has had its {limit} people in the last 30 days; new people can't start until someone has been away 30 days."
        ),
        (ALERT_AGENT_AT_ONCE, 80) => format!(
            "{name} is serving 80% of the {limit} people it can serve at once."
        ),
        (ALERT_AGENT_AT_ONCE, 100) => format!(
            "{name} is serving the {limit} people it can serve at once; anyone else now waits in line, so their replies start later."
        ),
        (ALERT_LEVEL_LIMITS, 100) => format!(
            "People using {named} reached their level's limits today (messages or runs at once). You can raise a level's limits on the agent's Identity page."
        ),
        _ => return None,
    })
}

/// The next UTC midnight after `now` (Unix seconds), when daily limits reset.
#[must_use]
pub fn next_reset(now: u64) -> u64 {
    (now / 86_400 + 1) * 86_400
}

/// `seconds` in words: whole hours from two hours, else minutes from two minutes.
fn minutes(seconds: u32) -> String {
    match seconds {
        s if s >= 7_200 && s % 3_600 == 0 => format!("{} hours", s / 3_600),
        s if s >= 120 => format!("{} minutes", s / 60),
        s => format!("{s} seconds"),
    }
}

/// [`command_refusal_on`] for today.
pub async fn command_refusal(
    pool: &SqlitePool,
    access: &LiveAccess,
    run: &str,
) -> Result<Option<String>> {
    command_refusal_on(pool, access, run, today()).await
}

/// The tools whose commands count against the command budget: workspace and Sandbox commands.
#[must_use]
pub fn metered(name: &str) -> bool {
    matches!(
        name,
        "shell" | "python" | "sandbox_shell" | "sandbox_python"
    )
}

/// Commands going now, per run and per account, in this process (the loop runs them all).
static RUNNING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, u32>>> =
    std::sync::LazyLock::new(Default::default);

/// One running command's place in the per-run and per-account counts; dropping it frees it.
#[derive(Debug)]
pub struct CommandSlot(Vec<String>);

impl CommandSlot {
    /// Take a place for a command of `run`, or say which limit is full. Administrators are
    /// counted but never refused.
    pub fn take(access: &LiveAccess, run: &str) -> std::result::Result<Self, String> {
        let limits = access.run_limits;
        let keys = [
            (
                format!("run:{run}"),
                limits.concurrent_commands_per_run,
                "this run",
            ),
            (
                format!("user:{}", access.principal.user_id),
                limits.concurrent_commands_per_user,
                "your account",
            ),
        ];
        let mut running = RUNNING.lock().unwrap_or_else(|error| error.into_inner());
        if !access.principal.administrator() {
            for (key, limit, whose) in &keys {
                if let Some(limit) = limit {
                    if running.get(key).copied().unwrap_or(0) >= *limit {
                        return Err(format!(
                            "Command limit reached: {whose} may run {limit} command{} at once. Wait for one to finish.",
                            if *limit == 1 { "" } else { "s" }
                        ));
                    }
                }
            }
        }
        let keys: Vec<String> = keys.into_iter().map(|(key, _, _)| key).collect();
        for key in &keys {
            *running.entry(key.clone()).or_insert(0) += 1;
        }
        Ok(Self(keys))
    }
}

impl Drop for CommandSlot {
    fn drop(&mut self) {
        let mut running = RUNNING.lock().unwrap_or_else(|error| error.into_inner());
        for key in &self.0 {
            if let Some(count) = running.get_mut(key) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    running.remove(key);
                }
            }
        }
    }
}

/// [`refusal_on`] for today.
pub async fn refusal(pool: &SqlitePool, access: &LiveAccess) -> Result<Option<String>> {
    refusal_on(pool, access, today()).await
}

/// Seconds between a running run's usage flushes.
pub const FLUSH_SECONDS: i64 = 60;
/// Usage rows are kept this long (seconds).
const ROWS_KEPT: i64 = 35 * 86_400;
/// Days of owner day and month totals kept.
const OWNER_TOTAL_DAYS: i64 = 400;

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

/// A run's usage totals so far, as its record's `usage` holds them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RunTotals {
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    /// Provider-reported cost in millionths of a US dollar.
    pub cost_micros: u64,
    /// Calls that reported a cost (with none, the run's rows carry no cost).
    pub known_cost_calls: u64,
    /// Model calls the run has made.
    pub calls: u64,
}

impl RunTotals {
    /// The totals of `run` (zero before its first model call) without its Run status and
    /// compaction calls, which are flushed under the model that served them ([`ModelShare`]).
    #[must_use]
    pub fn of(run: &Value) -> Self {
        ModelShare::all(run)
            .iter()
            .fold(Self::numbers(&run["usage"]), |totals, share| {
                totals.without(&share.totals)
            })
    }

    fn numbers(usage: &Value) -> Self {
        let count = |field: &str| usage[field].as_u64().unwrap_or(0);
        let cost = usage["known_cost_usd"]
            .as_f64()
            .filter(|cost| cost.is_finite() && *cost >= 0.0);
        let calls = count("reported_calls") + count("unreported_calls");
        let unknown = count("unknown_cost_calls");
        Self {
            input_tokens: count("input_tokens"),
            cached_input_tokens: count("cached_input_tokens"),
            output_tokens: count("output_tokens"),
            cost_micros: cost.map_or(0, |cost| (cost * 1_000_000.0).round() as u64),
            known_cost_calls: calls.saturating_sub(unknown),
            calls,
        }
    }

    fn without(self, share: &Self) -> Self {
        Self {
            input_tokens: self.input_tokens.saturating_sub(share.input_tokens),
            cached_input_tokens: self
                .cached_input_tokens
                .saturating_sub(share.cached_input_tokens),
            output_tokens: self.output_tokens.saturating_sub(share.output_tokens),
            cost_micros: self.cost_micros.saturating_sub(share.cost_micros),
            known_cost_calls: self.known_cost_calls.saturating_sub(share.known_cost_calls),
            calls: self.calls.saturating_sub(share.calls),
        }
    }
}

/// Count the call just recorded as the run's latest under the model that ran it as well:
/// `run[field]` holds each model's share of the run's total usage, by roster entry (or by model
/// name when it has none).
pub fn record_share<'run>(
    run: &'run mut Value,
    field: &str,
    entry_id: &str,
    model: &str,
) -> &'run mut Value {
    let key = if entry_id.is_empty() { model } else { entry_id };
    record_row(run, field, key, entry_id, model)
}

fn record_row<'run>(
    run: &'run mut Value,
    field: &str,
    key: &str,
    entry_id: &str,
    model: &str,
) -> &'run mut Value {
    let latest = run["usage"]["latest"].clone();
    let row = &mut run[field][key];
    row["entry_id"] = json!(entry_id);
    row["model"] = json!(model);
    for field in [
        "input_tokens",
        "output_tokens",
        "cached_input_tokens",
        "cache_write_tokens",
    ] {
        let total = row[field].as_u64().unwrap_or(0);
        row[field] = json!(total.saturating_add(latest[field].as_u64().unwrap_or(0)));
    }
    row["calls"] = json!(row["calls"].as_u64().unwrap_or(0) + 1);
    if let Some(cost) = latest["cost_usd"].as_f64() {
        row["known_cost_usd"] = json!(row["known_cost_usd"].as_f64().unwrap_or(0.0) + cost);
    }
    row
}

/// Count what the call just recorded as the run's latest cost as the cost of an own model, unless
/// the entry that answered (`entry_id`) is of the Model catalog or not known: `usage.own_cost_usd`.
/// Whoever is no administrator reads only that part (`webagent_usage::hide_catalog_cost`).
pub fn record_own_cost(run: &mut Value, entry_id: &str) {
    if entry_id.is_empty() || entry_id.starts_with("platform:") {
        return;
    }
    let usage = &mut run["usage"];
    if !usage["latest"].is_object() {
        return;
    }
    let cost = usage["latest"]["cost_usd"].as_f64().unwrap_or(0.0);
    usage["own_cost_usd"] = json!(usage["own_cost_usd"].as_f64().unwrap_or(0.0) + cost);
    usage["latest"]["own"] = json!(true);
}

/// [`record_own_cost`] for a reply, which the run's current candidate gave.
pub fn record_own_reply(run: &mut Value) {
    let index = run["failover_state"]["candidate_index"]
        .as_u64()
        .and_then(|index| usize::try_from(index).ok())
        .unwrap_or(0);
    let entry = run["selection_plan"]["candidates"][index]["entry_id"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    record_own_cost(run, &entry);
}

/// Where a run keeps the shares the usage feed charges to the model that served them, and their
/// name in the feed's marks. `compaction_feed` is apart from `compaction_usage`, whose older rows
/// the feed already counted under the run's model.
const FED_SHARES: [(&str, &str); 2] = [
    ("status_usage", "status"),
    ("compaction_feed", "compaction"),
];

/// [`record_share`] for an answered Run status call (`status_usage`).
pub fn record_status_share(
    run: &mut Value,
    entry_id: &str,
    model: &str,
    connection_owner_id: &str,
) {
    record_own_cost(run, entry_id);
    record_fed_share(run, "status_usage", entry_id, model, connection_owner_id);
}

/// [`record_share`] for a compaction call: `compaction_usage` for the Models pages and
/// `compaction_feed` for the usage feed.
pub fn record_compaction_share(
    run: &mut Value,
    entry_id: &str,
    model: &str,
    connection_owner_id: &str,
) {
    record_own_cost(run, entry_id);
    record_share(run, "compaction_usage", entry_id, model);
    record_fed_share(run, "compaction_feed", entry_id, model, connection_owner_id);
}

/// Who added the connection of `entry_id` in the plan of `view`, the run view a call is made on;
/// empty when the plan does not say (one made before plans kept it).
#[must_use]
pub fn connection_owner(view: &Value, entry_id: &str) -> String {
    view["selection_plan"]["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|candidate| candidate["entry_id"] == entry_id)
        .and_then(|candidate| candidate["connection_owner_id"].as_str())
        .unwrap_or("")
        .to_owned()
}

/// [`record_share`] with what the share's feed rows need: who added the model's connection and
/// how many calls reported no cost. A call without a known owner goes to a row of its own, which
/// the feed leaves under the run's own model: guessing could charge an owner for their own model,
/// and one row for both would book the call twice once a later call names the owner.
fn record_fed_share(
    run: &mut Value,
    field: &str,
    entry_id: &str,
    model: &str,
    connection_owner_id: &str,
) {
    let unknown = run["usage"]["latest"]["cost_usd"].is_null();
    let row = if connection_owner_id.is_empty() {
        let key = format!("{entry_id}?{model}");
        record_row(run, field, &key, entry_id, model)
    } else {
        let row = record_share(run, field, entry_id, model);
        row["connection_owner_id"] = json!(connection_owner_id);
        row
    };
    row["unknown_cost_calls"] =
        json!(row["unknown_cost_calls"].as_u64().unwrap_or(0) + u64::from(unknown));
}

/// What one model's Run status or compaction calls used in a run (a row of [`FED_SHARES`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelShare {
    pub key: String,
    pub model: String,
    pub connection_owner_id: String,
    pub totals: RunTotals,
}

impl ModelShare {
    /// Every model's share in `run` whose connection owner is known.
    #[must_use]
    pub fn all(run: &Value) -> Vec<Self> {
        let text = |value: &Value| value.as_str().unwrap_or("").to_owned();
        FED_SHARES
            .iter()
            .flat_map(|(field, name)| {
                let rows = run[*field].as_object().into_iter().flatten();
                rows.map(move |(key, row)| (format!("{name}:{key}"), row))
            })
            .filter(|(_, row)| row["connection_owner_id"].is_string())
            .map(|(key, row)| {
                let mut numbers = row.clone();
                numbers["reported_calls"] = row["calls"].clone();
                Self {
                    key,
                    model: text(&row["model"]).chars().take(128).collect(),
                    connection_owner_id: text(&row["connection_owner_id"]),
                    totals: RunTotals::numbers(&numbers),
                }
            })
            .collect()
    }
}

/// Whether a model whose connection `added` added is a catalog model for the agent of `owner`.
fn catalog_model(added: Option<&str>, owner: &str) -> bool {
    added.is_none_or(|added| added.is_empty() || added != owner)
}

/// Whose usage a run's rows are: the agent's owner (who pays), the agent, the requester and
/// the model of the current call, and whether that model is a catalog model (any model whose
/// connection the agent's owner did not add; own models are never metered, spec 3.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunParty {
    pub owner: String,
    pub agent: String,
    pub requester: String,
    pub model: String,
    pub catalog: bool,
}

impl RunParty {
    /// The party of `run`'s current call for `access` (the call's live access).
    #[must_use]
    pub fn of(access: &LiveAccess, run: &Value) -> Self {
        Self::for_run(
            &access.agent_owner_id,
            &access.agent_id,
            &access.principal.user_id,
            run,
        )
    }

    /// The party of `run`'s current call on `agent`, owned by `owner`, for `requester`.
    #[must_use]
    pub fn for_run(owner: &str, agent: &str, requester: &str, run: &Value) -> Self {
        let index = run["failover_state"]["candidate_index"]
            .as_u64()
            .unwrap_or(0);
        let candidate = usize::try_from(index)
            .ok()
            .and_then(|index| run["selection_plan"]["candidates"].get(index));
        let model = candidate
            .and_then(|candidate| candidate["upstream_model"].as_str())
            .or_else(|| run["model"]["model"].as_str())
            .or_else(|| run["provider_selection"]["model"].as_str())
            .unwrap_or("");
        let connection_owner =
            candidate.and_then(|candidate| candidate["connection_owner_id"].as_str());
        Self {
            owner: owner.to_owned(),
            agent: agent.to_owned(),
            requester: requester.to_owned(),
            model: model.chars().take(128).collect(),
            catalog: catalog_model(connection_owner, owner),
        }
    }
}

/// When each run of this process last flushed during a model call (Unix seconds).
static LAST_FLUSH: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, i64>>> =
    std::sync::LazyLock::new(Default::default);

/// Whether `run`'s usage should flush with its model call at `now`: at its first call in this
/// process and then once [`FLUSH_SECONDS`] have passed.
fn flush_due(run: &str, now: i64) -> bool {
    let last = LAST_FLUSH.lock().unwrap_or_else(|error| error.into_inner());
    last.get(run).is_none_or(|at| now - at >= FLUSH_SECONDS)
}

/// Note `run`'s flush at `now`, or forget it once the run has stopped (`ended`).
fn flushed(run: &str, now: i64, ended: bool) {
    let mut last = LAST_FLUSH.lock().unwrap_or_else(|error| error.into_inner());
    if ended {
        last.remove(run);
        return;
    }
    // Runs that ended in another process are never forgotten here; bound the map.
    if last.len() >= 10_000 {
        last.clear();
    }
    last.insert(run.to_owned(), now);
}

/// Each run's party and totals at its previous model call in this process.
static LAST_SEEN: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, (RunParty, RunTotals)>>,
> = std::sync::LazyLock::new(Default::default);

/// Note `run`'s call by `party` with `totals`; when the previous call in this process was by a
/// different model (or catalog flag), that party and its totals, whose unflushed usage must be
/// flushed under it first.
fn model_switch(run: &str, party: &RunParty, totals: RunTotals) -> Option<(RunParty, RunTotals)> {
    let mut seen = LAST_SEEN.lock().unwrap_or_else(|error| error.into_inner());
    // Runs that ended in another process are never forgotten here; bound the map.
    if seen.len() >= 10_000 {
        seen.clear();
    }
    seen.insert(run.to_owned(), (party.clone(), totals))
        .filter(|(old, _)| old.model != party.model || old.catalog != party.catalog)
}

/// Flush `run`'s usage as `party` (or the mark's party) with `totals`: queued for the loop's
/// writer, or written here when there is none.
async fn submit_flush(
    pool: &SqlitePool,
    run: &str,
    party: Option<RunParty>,
    totals: RunTotals,
    at: i64,
) -> Result<()> {
    let record = crate::usage_writer::Record::Flush {
        run: run.to_owned(),
        party,
        totals,
        at,
    };
    if let Err(crate::usage_writer::Record::Flush {
        run,
        party,
        totals,
        at,
    }) = crate::usage_writer::submit(pool, record).await
    {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        flush_in(&mut tx, &run, party.as_ref(), totals, at).await?;
        tx.commit().await?;
    }
    Ok(())
}

/// Flush one model's share of `run`, queued behind the run's own flush or written
/// here when there is no writer.
async fn submit_share_flush(
    pool: &SqlitePool,
    run: &str,
    share: ModelShare,
    at: i64,
) -> Result<()> {
    let record = crate::usage_writer::Record::ShareFlush {
        run: run.to_owned(),
        share,
        at,
    };
    if let Err(crate::usage_writer::Record::ShareFlush { run, share, at }) =
        crate::usage_writer::submit(pool, record).await
    {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        flush_share_in(&mut tx, &run, &share, at).await?;
        tx.commit().await?;
    }
    Ok(())
}

/// [`flush_in`] for one model's share of `run`: charged to the owner, agent and
/// requester of the run's own flushes, under the model that served the calls, with their own
/// mark. A run never flushed adds nothing.
pub(crate) async fn flush_share_in(
    tx: &mut Transaction<'_, Sqlite>,
    run: &str,
    share: &ModelShare,
    now: i64,
) -> Result<bool> {
    let Some((owner, agent, requester)) = sqlx::query_as::<_, (String, String, String)>(
        "SELECT owner_id,agent_id,requester_id FROM usage_marks WHERE run_id=?",
    )
    .bind(run)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(false);
    };
    let party = RunParty {
        catalog: catalog_model(Some(&share.connection_owner_id), &owner),
        owner,
        agent,
        requester,
        model: share.model.clone(),
    };
    let mark = format!("{run}:{}", share.key);
    flush_in(tx, &mark, Some(&party), share.totals, now).await
}

/// Whether a saved run in this state flushes its usage: it finished, stopped, paused or parked.
#[must_use]
pub fn flushes_when_saved(run: &Value) -> bool {
    run["parked"] == true
        || matches!(
            run["status"].as_str(),
            Some("completed" | "cancelled" | "failed" | "stopped" | "paused" | "parked")
        )
}

/// Flush `run`'s usage feed after its record was saved in a finished, stopped, paused or
/// parked state. A run with no model call flushed yet has nothing to add. In a loop process
/// the flush is queued behind the run's turns ([`crate::usage_writer`]).
pub async fn flush_saved(pool: &SqlitePool, run: &Value) -> Result<()> {
    let Some(id) = run["id"].as_str() else {
        return Ok(());
    };
    submit_flush(pool, id, None, RunTotals::of(run), now()).await?;
    for share in ModelShare::all(run) {
        submit_share_flush(pool, id, share, now()).await?;
    }
    flushed(id, 0, true);
    LAST_SEEN
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remove(id);
    Ok(())
}

/// One model's numbers on one agent in one period, as the owner's Dashboard page shows them.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct ModelUsage {
    pub model: String,
    pub calls: i64,
    pub input_tokens: i64,
    pub cached_input_tokens: i64,
    pub output_tokens: i64,
    pub compute_ms: i64,
    /// Provider-reported cost in millionths of a US dollar; `None` when none was reported.
    pub cost_micros: Option<i64>,
}

/// `agent`'s usage per model on UTC day `day` and in that day's month (one indexed read). Only
/// an administrator is shown what catalog models cost (`all_costs`).
pub async fn agent_usage(
    pool: &SqlitePool,
    agent: &str,
    day: i64,
    all_costs: bool,
) -> Result<(Vec<ModelUsage>, Vec<ModelUsage>)> {
    let rows: Vec<(String, ModelUsage)> = sqlx::query_as::<_, (String, String, i64, i64, i64, i64, i64, Option<i64>)>(
        "SELECT period,model,calls,input_tokens,cached_input_tokens,output_tokens,compute_ms,CASE WHEN ? THEN cost_micros ELSE own_cost_micros END FROM usage_agent WHERE agent_id=? AND ((period='day' AND number=?) OR (period='month' AND number=?)) ORDER BY period,model",
    )
    .bind(all_costs)
    .bind(agent)
    .bind(day)
    .bind(month_of_day(day))
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|row| {
        (
            row.0,
            ModelUsage {
                model: row.1,
                calls: row.2,
                input_tokens: row.3,
                cached_input_tokens: row.4,
                output_tokens: row.5,
                compute_ms: row.6,
                cost_micros: row.7,
            },
        )
    })
    .collect();
    let (today, month): (Vec<_>, Vec<_>) =
        rows.into_iter().partition(|(period, _)| period == "day");
    Ok((
        today.into_iter().map(|(_, usage)| usage).collect(),
        month.into_iter().map(|(_, usage)| usage).collect(),
    ))
}

/// What one requester used on an agent.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct PersonUsage {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub compute_ms: i64,
    /// Provider-reported cost in millionths of a US dollar; `None` when none was reported.
    pub cost_micros: Option<i64>,
}

/// Each requester's usage on `agent` since `since` (Unix seconds), from the feed, which keeps
/// 35 days. Only an administrator is shown what catalog models cost (`all_costs`).
pub async fn people_usage(
    pool: &SqlitePool,
    agent: &str,
    since: i64,
    all_costs: bool,
) -> Result<std::collections::HashMap<String, PersonUsage>> {
    let rows: Vec<(String, i64, i64, i64, Option<i64>)> = sqlx::query_as(
        "SELECT requester_id,SUM(input_tokens),SUM(output_tokens),SUM(compute_ms),SUM(CASE WHEN ? OR catalog=0 THEN cost_micros END) FROM usage_turns WHERE agent_id=? AND finished_at>=? GROUP BY requester_id",
    )
    .bind(all_costs)
    .bind(agent)
    .bind(since)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(user, input_tokens, output_tokens, compute_ms, cost_micros)| {
                (
                    user,
                    PersonUsage {
                        input_tokens,
                        output_tokens,
                        compute_ms,
                        cost_micros,
                    },
                )
            },
        )
        .collect())
}

/// The UTC month number (year × 12 + month − 1) of a UTC day number.
#[must_use]
pub fn month_of_day(day: i64) -> i64 {
    // Days to civil date (H. Hinnant's algorithm), proleptic Gregorian.
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    year * 12 + month - 1
}

/// The last day this process pruned the usage feed.
static FEED_PRUNED: AtomicI64 = AtomicI64::new(i64::MIN);

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Add what `run` used since its last flush to the feed and its owner's day and month totals,
/// inside `tx`. `party` names whose usage it is (from the current call); without it the
/// party of the run's last flush is used, and a run never flushed adds nothing.
pub(crate) async fn flush_in(
    tx: &mut Transaction<'_, Sqlite>,
    run: &str,
    party: Option<&RunParty>,
    totals: RunTotals,
    now: i64,
) -> Result<bool> {
    let mark = sqlx::query_as::<_, (String, String, String, String, bool, i64, i64, i64, i64, i64, i64)>(
        "SELECT owner_id,agent_id,requester_id,model,catalog,input_tokens,cached_input_tokens,output_tokens,cost_micros,compute_ms,calls FROM usage_marks WHERE run_id=?",
    )
    .bind(run)
    .fetch_optional(&mut **tx)
    .await?;
    let party = match (party, &mark) {
        (Some(party), _) => party.clone(),
        (None, Some(mark)) => RunParty {
            owner: mark.0.clone(),
            agent: mark.1.clone(),
            requester: mark.2.clone(),
            model: mark.3.clone(),
            catalog: mark.4,
        },
        (None, None) => return Ok(false),
    };
    let before = mark.as_ref().map_or([0; 6], |mark| {
        [mark.5, mark.6, mark.7, mark.8, mark.9, mark.10]
    });
    let compute: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(cpu_ms),0) FROM usage_daily WHERE scope=? AND id=?",
    )
    .bind(RUN)
    .bind(run)
    .fetch_one(&mut **tx)
    .await?;
    let after = [
        signed(totals.input_tokens),
        signed(totals.cached_input_tokens),
        signed(totals.output_tokens),
        signed(totals.cost_micros),
        compute,
        signed(totals.calls),
    ];
    // Never negative: totals only grow, and a lower reading (a stale copy) adds nothing.
    let added: Vec<i64> = after
        .iter()
        .zip(before)
        .map(|(after, before)| (after - before).max(0))
        .collect();
    let wrote = added.iter().any(|value| *value > 0);
    if wrote {
        sqlx::query("INSERT INTO usage_turns(owner_id,agent_id,requester_id,model,catalog,input_tokens,cached_input_tokens,output_tokens,compute_ms,cost_micros,finished_at) VALUES(?,?,?,?,?,?,?,?,?,?,?)")
            .bind(&party.owner)
            .bind(&party.agent)
            .bind(&party.requester)
            .bind(&party.model)
            .bind(party.catalog)
            .bind(added[0])
            .bind(added[1])
            .bind(added[2])
            .bind(added[4])
            .bind((totals.known_cost_calls > 0).then_some(added[3]))
            .bind(now)
            .execute(&mut **tx)
            .await?;
        let day_number = day(u64::try_from(now).unwrap_or(0));
        for (period, number) in [("day", day_number), ("month", month_of_day(day_number))] {
            sqlx::query("INSERT INTO usage_owner(owner_id,period,number,input_tokens,cached_input_tokens,output_tokens,compute_ms,cost_micros) VALUES(?,?,?,?,?,?,?,?) ON CONFLICT(owner_id,period,number) DO UPDATE SET input_tokens=input_tokens+excluded.input_tokens,cached_input_tokens=cached_input_tokens+excluded.cached_input_tokens,output_tokens=output_tokens+excluded.output_tokens,compute_ms=compute_ms+excluded.compute_ms,cost_micros=cost_micros+excluded.cost_micros")
                .bind(&party.owner)
                .bind(period)
                .bind(number)
                .bind(added[0])
                .bind(added[1])
                .bind(added[2])
                .bind(added[4])
                .bind(added[3])
                .execute(&mut **tx)
                .await?;
            sqlx::query("INSERT INTO usage_agent(agent_id,period,number,model,calls,input_tokens,cached_input_tokens,output_tokens,compute_ms,cost_micros,own_cost_micros) VALUES(?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(agent_id,period,number,model) DO UPDATE SET calls=calls+excluded.calls,input_tokens=input_tokens+excluded.input_tokens,cached_input_tokens=cached_input_tokens+excluded.cached_input_tokens,output_tokens=output_tokens+excluded.output_tokens,compute_ms=compute_ms+excluded.compute_ms,cost_micros=CASE WHEN excluded.cost_micros IS NULL THEN cost_micros ELSE COALESCE(cost_micros,0)+excluded.cost_micros END,own_cost_micros=CASE WHEN excluded.own_cost_micros IS NULL THEN own_cost_micros ELSE COALESCE(own_cost_micros,0)+excluded.own_cost_micros END")
                .bind(&party.agent)
                .bind(period)
                .bind(number)
                .bind(&party.model)
                .bind(added[5])
                .bind(added[0])
                .bind(added[1])
                .bind(added[2])
                .bind(added[4])
                .bind((totals.known_cost_calls > 0).then_some(added[3]))
                .bind((totals.known_cost_calls > 0 && !party.catalog).then_some(added[3]))
                .execute(&mut **tx)
                .await?;
        }
    }
    let kept = |index: usize| after[index].max(before[index]);
    sqlx::query("INSERT INTO usage_marks(run_id,owner_id,agent_id,requester_id,model,catalog,input_tokens,cached_input_tokens,output_tokens,cost_micros,compute_ms,flushed_at,calls) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(run_id) DO UPDATE SET owner_id=excluded.owner_id,agent_id=excluded.agent_id,requester_id=excluded.requester_id,model=excluded.model,catalog=excluded.catalog,input_tokens=excluded.input_tokens,cached_input_tokens=excluded.cached_input_tokens,output_tokens=excluded.output_tokens,cost_micros=excluded.cost_micros,compute_ms=excluded.compute_ms,flushed_at=excluded.flushed_at,calls=excluded.calls")
        .bind(run)
        .bind(&party.owner)
        .bind(&party.agent)
        .bind(&party.requester)
        .bind(&party.model)
        .bind(party.catalog)
        .bind(kept(0))
        .bind(kept(1))
        .bind(kept(2))
        .bind(kept(3))
        .bind(kept(4))
        .bind(now)
        .bind(kept(5))
        .execute(&mut **tx)
        .await?;
    let today = day(u64::try_from(now).unwrap_or(0));
    if FEED_PRUNED.swap(today, Ordering::Relaxed) != today {
        prune_feed(tx, now).await?;
    }
    Ok(wrote)
}

/// Retention (spec 8.6): a feed row goes after 35 days (only the dashboards and an agent's people list read it); owner totals
/// and agents' month totals after 400 days, agents' day totals after 35 days; a run's flush
/// mark 35 days after its last flush.
async fn prune_feed(tx: &mut Transaction<'_, Sqlite>, now: i64) -> Result<()> {
    sqlx::query("DELETE FROM usage_turns WHERE finished_at<?")
        .bind(now - ROWS_KEPT)
        .execute(&mut **tx)
        .await?;
    let oldest_day = day(u64::try_from(now).unwrap_or(0)) - OWNER_TOTAL_DAYS;
    sqlx::query("DELETE FROM usage_owner WHERE (period='day' AND number<?) OR (period='month' AND number<?)")
        .bind(oldest_day)
        .bind(month_of_day(oldest_day))
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM usage_agent WHERE (period='day' AND number<?) OR (period='month' AND number<?)")
        .bind(day(u64::try_from(now).unwrap_or(0)) - RETENTION_DAYS)
        .bind(month_of_day(oldest_day))
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM usage_marks WHERE flushed_at<?")
        .bind(now - ROWS_KEPT)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn pool() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        schema(&pool).await.unwrap();
        schema(&pool).await.unwrap();
        webagent_access::billing_link::schema(&pool, &pool)
            .await
            .unwrap();
        pool
    }

    #[tokio::test]
    async fn turns_add_up_per_scope_and_day_and_old_days_are_pruned() {
        let pool = pool().await;
        let turn = Turn {
            input_tokens: 10,
            output_tokens: 2,
            cost_micros: 500,
            paid: false,
        };
        record_on(&pool, "u1", Some("a1"), 100, turn).await.unwrap();
        record_on(&pool, "u1", Some("a1"), 100, turn).await.unwrap();
        record_on(&pool, "admin", None, 100, turn).await.unwrap();
        assert_eq!(used(&pool, REQUESTER, "u1", 100).await.unwrap(), 2);
        // Cost is still recorded (and shown), never limited.
        let cost: i64 = sqlx::query_scalar(
            "SELECT cost_micros FROM usage_daily WHERE scope='requester' AND id='u1' AND day=100",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(cost, 1000);
        // An administrator's turn is counted for them, not for the agent.
        assert_eq!(used(&pool, AGENT, "a1", 100).await.unwrap(), 2);
        assert_eq!(used(&pool, REQUESTER, "admin", 100).await.unwrap(), 1);
        // The next day starts from zero and its first write prunes days past retention.
        assert_eq!(used(&pool, REQUESTER, "u1", 101).await.unwrap(), 0);
        record_on(&pool, "u1", None, 100 + RETENTION_DAYS, turn)
            .await
            .unwrap();
        let left: i64 = sqlx::query_scalar("SELECT count(*) FROM usage_daily WHERE day=100")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(left, 0);
    }

    #[tokio::test]
    async fn command_time_adds_up_per_run_and_per_requester_day() {
        let pool = pool().await;
        record_command_on(&pool, "u1", "r1", Some("o1"), 100, 1500)
            .await
            .unwrap();
        record_command_on(&pool, "u1", "r1", None, 101, 500)
            .await
            .unwrap();
        let owner: i64 = sqlx::query_scalar(
            "SELECT SUM(cpu_ms) FROM usage_daily WHERE scope='owner' AND id='o1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(owner, 1500);
        assert_eq!(minutes(900), "15 minutes");
        assert_eq!(minutes(18_000), "5 hours");
        let run: i64 =
            sqlx::query_scalar("SELECT SUM(cpu_ms) FROM usage_daily WHERE scope='run' AND id='r1'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(run, 2000);
        let day: i64 = sqlx::query_scalar(
            "SELECT cpu_ms FROM usage_daily WHERE scope='requester' AND id='u1' AND day=100",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(day, 1500);
        // A command adds no model turn.
        assert_eq!(used(&pool, REQUESTER, "u1", 100).await.unwrap(), 0);
    }

    #[test]
    fn test_accounts_and_administrators_are_not_charged_to_the_agent() {
        let principal = |role, test_account| webagent_access::Principal {
            user_id: "u".into(),
            status: webagent_access::AccountStatus::Active,
            role,
            tier_id: "free".into(),
            access_revision: 1,
            test_account,
        };
        use webagent_access::Role;
        assert!(charges_agent(&principal(Role::User, false)));
        assert!(charges_agent(&principal(Role::Guest, false)));
        assert!(!charges_agent(&principal(Role::User, true)));
        assert!(!charges_agent(&principal(Role::Guest, true)));
        assert!(!charges_agent(&principal(Role::Administrator, false)));
    }

    #[test]
    fn latest_call_numbers_and_unknown_cost() {
        let run = serde_json::json!({"usage":{"latest":{"input_tokens":7,"output_tokens":3,"cost_usd":0.0125}}});
        assert_eq!(
            Turn::latest(&run, true),
            Turn {
                input_tokens: 7,
                output_tokens: 3,
                cost_micros: 12_500,
                paid: true
            }
        );
        assert_eq!(Turn::latest(&serde_json::json!({}), false), Turn::default());
    }

    /// 301 calls the payer is charged for leave the requester's day empty; their tokens and cost
    /// and the agent's own count stay.
    #[tokio::test]
    async fn paid_calls_do_not_count_toward_the_daily_calls() {
        let pool = pool().await;
        let turn = |paid| Turn {
            input_tokens: 10,
            output_tokens: 2,
            cost_micros: 500,
            paid,
        };
        for _ in 0..301 {
            record_on(&pool, "u1", Some("a1"), 100, turn(true))
                .await
                .unwrap();
        }
        assert_eq!(used(&pool, REQUESTER, "u1", 100).await.unwrap(), 0);
        assert_eq!(used(&pool, AGENT, "a1", 100).await.unwrap(), 301);
        record_on(&pool, "u1", Some("a1"), 100, turn(false))
            .await
            .unwrap();
        assert_eq!(used(&pool, REQUESTER, "u1", 100).await.unwrap(), 1);
        let tokens: i64 = sqlx::query_scalar(
            "SELECT input_tokens FROM usage_daily WHERE scope='requester' AND id='u1' AND day=100",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(tokens, 3_020);
    }

    #[tokio::test]
    async fn probe_usage_counts_for_the_owner_or_on_the_platform_scope() {
        let pool = pool().await;
        let response = serde_json::json!({
            "usage": {"input_tokens": 12, "output_tokens": 3, "cost_usd": 0.0005}
        });
        record_probe(&pool, Some("u1"), false, &response)
            .await
            .unwrap();
        record_probe(&pool, Some("u1"), true, &response)
            .await
            .unwrap();
        record_probe(&pool, None, false, &response).await.unwrap();
        let day = today();
        assert_eq!(used(&pool, REQUESTER, "u1", day).await.unwrap(), 1);
        let mine: (i64, i64, i64) = sqlx::query_as(
            "SELECT input_tokens, output_tokens, cost_micros FROM usage_daily WHERE scope='requester' AND id='u1' AND day=?",
        )
        .bind(day)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(mine, (12, 3, 500));
        let platform: (i64, i64, i64) = sqlx::query_as(
            "SELECT input_tokens, output_tokens, cost_micros FROM usage_daily WHERE scope='platform' AND id='platform' AND day=?",
        )
        .bind(day)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(platform, (12, 3, 500));
        assert_eq!(used(&pool, REQUESTER, PLATFORM, day).await.unwrap(), 0);
        assert_eq!(used(&pool, PLATFORM, PLATFORM, day).await.unwrap(), 0);
    }

    fn party(model: &str, catalog: bool) -> RunParty {
        RunParty {
            owner: "owner".into(),
            agent: "agent".into(),
            requester: "visitor".into(),
            model: model.into(),
            catalog,
        }
    }

    fn totals(input: u64, output: u64, cost_micros: u64) -> RunTotals {
        RunTotals {
            input_tokens: input,
            cached_input_tokens: input / 2,
            output_tokens: output,
            cost_micros,
            known_cost_calls: 1,
            calls: input / 10,
        }
    }

    async fn flush(
        pool: &SqlitePool,
        run: &str,
        party: Option<&RunParty>,
        t: RunTotals,
        now: i64,
    ) -> bool {
        let mut tx = pool.begin().await.unwrap();
        let wrote = flush_in(&mut tx, run, party, t, now).await.unwrap();
        tx.commit().await.unwrap();
        wrote
    }

    async fn rows(
        pool: &SqlitePool,
    ) -> Vec<(String, String, bool, i64, i64, i64, i64, Option<i64>)> {
        sqlx::query_as("SELECT requester_id,model,catalog,input_tokens,cached_input_tokens,output_tokens,compute_ms,cost_micros FROM usage_turns ORDER BY seq")
            .fetch_all(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_run_flushes_only_what_it_added_and_its_owner_totals_follow() {
        let pool = pool().await;
        let now = 20_000 * 86_400 + 100;
        // Nothing flushed yet and no party: a run without a model call adds nothing.
        assert!(!flush(&pool, "r1", None, totals(5, 1, 0), now).await);
        assert!(rows(&pool).await.is_empty());
        // First flush during a model call, then a command's processor time, then the final
        // flush at the save without a party (taken from the run's mark).
        assert!(
            flush(
                &pool,
                "r1",
                Some(&party("m1", true)),
                totals(100, 10, 400),
                now
            )
            .await
        );
        record_command_on(&pool, "visitor", "r1", None, 20_000, 2_500)
            .await
            .unwrap();
        assert!(flush(&pool, "r1", None, totals(160, 30, 900), now + 70).await);
        // Saving the finished run again adds nothing; a stale, lower copy adds nothing either.
        assert!(!flush(&pool, "r1", None, totals(160, 30, 900), now + 80).await);
        assert!(!flush(&pool, "r1", None, totals(150, 20, 800), now + 90).await);
        assert_eq!(
            rows(&pool).await,
            vec![
                (
                    "visitor".into(),
                    "m1".into(),
                    true,
                    100,
                    50,
                    10,
                    0,
                    Some(400)
                ),
                (
                    "visitor".into(),
                    "m1".into(),
                    true,
                    60,
                    30,
                    20,
                    2_500,
                    Some(500)
                ),
            ]
        );
        let owner: Vec<(String, i64, i64, i64, i64)> = sqlx::query_as(
            "SELECT period,number,input_tokens,compute_ms,cost_micros FROM usage_owner WHERE owner_id='owner' ORDER BY period",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            owner,
            vec![
                ("day".into(), 20_000, 160, 2_500, 900),
                ("month".into(), month_of_day(20_000), 160, 2_500, 900),
            ]
        );
        // A run whose provider reports no cost carries none (null), never a made-up zero.
        let mut unreported = totals(10, 1, 0);
        unreported.known_cost_calls = 0;
        assert!(flush(&pool, "r2", Some(&party("own", false)), unreported, now).await);
        assert_eq!(rows(&pool).await[2].7, None);
        assert!(!rows(&pool).await[2].2);
    }

    #[test]
    fn the_party_names_the_owner_and_whether_the_model_is_the_owners_own() {
        let run = |connection_owner: Option<&str>| {
            let mut candidate = serde_json::json!({"upstream_model":"deepseek-flash"});
            if let Some(owner) = connection_owner {
                candidate["connection_owner_id"] = serde_json::json!(owner);
            }
            serde_json::json!({"failover_state":{"candidate_index":0},
                "selection_plan":{"candidates":[candidate]}})
        };
        let own = RunParty::for_run("owner", "agent", "visitor", &run(Some("owner")));
        assert_eq!((own.model.as_str(), own.catalog), ("deepseek-flash", false));
        for other in [Some("admin"), Some(""), None] {
            assert!(RunParty::for_run("owner", "agent", "visitor", &run(other)).catalog);
        }
        let totals = RunTotals::of(&serde_json::json!({"usage":{"input_tokens":9,
            "cached_input_tokens":4,"output_tokens":2,"known_cost_usd":0.0125,
            "reported_calls":2,"unreported_calls":0,"unknown_cost_calls":1}}));
        assert_eq!(
            totals,
            RunTotals {
                input_tokens: 9,
                cached_input_tokens: 4,
                output_tokens: 2,
                cost_micros: 12_500,
                known_cost_calls: 1,
                calls: 2
            }
        );
        assert_eq!(
            RunTotals::of(
                &serde_json::json!({"usage":{"reported_calls":1,"unknown_cost_calls":1}})
            )
            .known_cost_calls,
            0
        );
    }

    /// A run's Run status calls are charged to the model that served them, once, however often the
    /// run is flushed; the rest stays with the run's model.
    #[tokio::test]
    async fn run_status_calls_are_charged_to_the_model_that_served_them() {
        let pool = pool().await;
        let now = now();
        let call = |run: &mut Value, input: u64, cost: Option<f64>| {
            let usage = &mut run["usage"];
            usage["latest"] = json!({"input_tokens":input,"output_tokens":5,"cost_usd":cost});
            for (field, add) in [
                ("input_tokens", input),
                ("output_tokens", 5),
                ("reported_calls", 1),
                ("unknown_cost_calls", u64::from(cost.is_none())),
            ] {
                usage[field] = json!(usage[field].as_u64().unwrap_or(0) + add);
            }
            if let Some(cost) = cost {
                usage["known_cost_usd"] =
                    json!(usage["known_cost_usd"].as_f64().unwrap_or(0.0) + cost);
            }
        };
        let mut run = json!({"id":"s1"});
        call(&mut run, 1000, Some(0.01));
        let main = party("main", true);
        assert!(flush(&pool, "s1", Some(&main), RunTotals::of(&run), now).await);
        for _ in 0..2 {
            call(&mut run, 70, None);
            record_status_share(&mut run, "small", "status-model", "owner");
        }
        assert_eq!(RunTotals::of(&run).calls, 1);
        assert_eq!(RunTotals::of(&run).known_cost_calls, 1);
        // Saved (and so flushed) twice: the second adds nothing.
        flush_saved(&pool, &run).await.unwrap();
        flush_saved(&pool, &run).await.unwrap();
        let named: Vec<(String, String, bool, i64, i64, Option<i64>)> = sqlx::query_as(
            "SELECT requester_id,model,catalog,input_tokens,output_tokens,cost_micros FROM usage_turns ORDER BY seq",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            named,
            vec![
                ("visitor".into(), "main".into(), true, 1000, 5, Some(10_000)),
                // The owner's own model is not a catalog model, whatever the run's model is, and
                // an unreported cost stays unknown.
                (
                    "visitor".into(),
                    "status-model".into(),
                    false,
                    140,
                    10,
                    None
                ),
            ]
        );
        let calls: Vec<(String, i64)> =
            sqlx::query_as("SELECT model,SUM(calls) FROM usage_agent WHERE period='day' GROUP BY model ORDER BY model")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(calls, vec![("main".into(), 1), ("status-model".into(), 2)]);
    }

    /// A run's compaction calls are charged to the model that served them, once; compaction calls
    /// recorded before the feed kept them apart stay with the run's model, as already flushed.
    #[tokio::test]
    async fn compaction_calls_are_charged_to_the_model_that_served_them() {
        let pool = pool().await;
        let call = |run: &mut Value, input: u64| {
            let usage = &mut run["usage"];
            usage["latest"] = json!({"input_tokens":input,"output_tokens":5,"cost_usd":0.01});
            for (field, add) in [
                ("input_tokens", input),
                ("output_tokens", 5),
                ("reported_calls", 1),
            ] {
                usage[field] = json!(usage[field].as_u64().unwrap_or(0) + add);
            }
            usage["known_cost_usd"] = json!(usage["known_cost_usd"].as_f64().unwrap_or(0.0) + 0.01);
        };
        let mut run = json!({"id":"c1"});
        // Two calls of the earlier release: the run's own and a compaction call.
        call(&mut run, 1000);
        call(&mut run, 300);
        record_share(&mut run, "compaction_usage", "small", "small-model");
        let main = party("main", true);
        assert!(flush(&pool, "c1", Some(&main), RunTotals::of(&run), now()).await);
        // Compaction by its own model, then by the run's (a fork).
        call(&mut run, 400);
        record_compaction_share(&mut run, "small", "small-model", "owner");
        call(&mut run, 500);
        record_compaction_share(&mut run, "big", "main", "admin");
        // The same model's Run status call keeps its own mark.
        call(&mut run, 7);
        record_status_share(&mut run, "small", "small-model", "owner");
        flush_saved(&pool, &run).await.unwrap();
        flush_saved(&pool, &run).await.unwrap();
        let fed: Vec<(String, bool, i64, Option<i64>)> = sqlx::query_as(
            "SELECT model,catalog,input_tokens,cost_micros FROM usage_turns ORDER BY input_tokens",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            fed,
            vec![
                ("small-model".into(), false, 7, Some(10_000)),
                ("small-model".into(), false, 400, Some(10_000)),
                ("main".into(), true, 500, Some(10_000)),
                ("main".into(), true, 1300, Some(20_000)),
            ]
        );
        // An unknown owner (an old plan, a record with no model entry): the calls stay under the
        // run's own model and its class, whether compaction or Run status.
        let view = json!({"selection_plan":{"candidates":[
            {"entry_id":"old"},{"entry_id":"new","connection_owner_id":"owner"}]}});
        assert_eq!(connection_owner(&view, "new"), "owner");
        for entry in ["old", ""] {
            let id = format!("unknown-{entry}");
            let mut run = json!({"id":id});
            call(&mut run, 60);
            record_compaction_share(&mut run, entry, "x", &connection_owner(&view, entry));
            call(&mut run, 1);
            record_status_share(&mut run, entry, "x", "");
            let own = party("own", false);
            assert!(flush(&pool, &id, Some(&own), RunTotals::of(&run), now()).await);
            flush_saved(&pool, &run).await.unwrap();
        }
        let kept: Vec<(String, bool, i64)> = sqlx::query_as(
            "SELECT model,catalog,input_tokens FROM usage_turns WHERE input_tokens IN (1,60,61)",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            kept,
            vec![("own".into(), false, 61), ("own".into(), false, 61)]
        );
        // The Models pages still get every compaction call.
        assert_eq!(run["compaction_usage"]["small"]["input_tokens"], 700);
        assert_eq!(run["compaction_usage"]["small"]["calls"], 2);
    }

    /// Whatever mix of known and unknown connection owners one model's calls have, and whichever
    /// release saved them, the feed's models together hold exactly the calls made.
    #[tokio::test]
    async fn every_split_call_is_charged_to_the_model_that_served_it_or_the_main_model_once() {
        #[derive(Clone, Copy)]
        enum Call {
            Known,
            Unknown,
            /// Saved by the release before owners were optional: an unknown owner was "", and
            /// compaction calls had no feed row.
            Earlier,
        }
        use Call::{Earlier, Known, Unknown};
        let cases: [(&str, &[Call], u64); 7] = [
            ("unknown then known", &[Unknown, Known], 1),
            ("known then unknown", &[Known, Unknown], 1),
            ("both known", &[Known, Known], 2),
            ("both unknown", &[Unknown, Unknown], 0),
            ("unknown, known, unknown", &[Unknown, Known, Unknown], 1),
            ("earlier then known", &[Earlier, Known], 1),
            ("earlier then unknown", &[Earlier, Unknown], 0),
        ];
        for compaction in [true, false] {
            for (case, calls, known) in cases {
                for flush_each in [true, false] {
                    let pool = pool().await;
                    let main = party("main", true);
                    let mut run = json!({"id":"r","usage":{"input_tokens":0,"reported_calls":0}});
                    for (step, kind) in calls.iter().enumerate() {
                        run["usage"]["latest"] = json!({"input_tokens":100});
                        run["usage"]["input_tokens"] = json!(100 * (step + 1));
                        run["usage"]["reported_calls"] = json!(step + 1);
                        match (kind, compaction) {
                            (Known, true) => record_compaction_share(&mut run, "e", "m", "owner"),
                            (Unknown, true) => record_compaction_share(&mut run, "e", "m", ""),
                            (Earlier, true) => {
                                record_share(&mut run, "compaction_usage", "e", "m");
                            }
                            (Known, false) => record_status_share(&mut run, "e", "m", "owner"),
                            (Unknown, false) => record_status_share(&mut run, "e", "m", ""),
                            (Earlier, false) => {
                                record_share(&mut run, "status_usage", "e", "m")
                                    ["connection_owner_id"] = json!("");
                            }
                        }
                        if flush_each || step + 1 == calls.len() || matches!(kind, Earlier) {
                            flush(&pool, "r", Some(&main), RunTotals::of(&run), now()).await;
                            flush_saved(&pool, &run).await.unwrap();
                            flush_saved(&pool, &run).await.unwrap();
                        }
                    }
                    let fed: Vec<(String, i64)> = sqlx::query_as(
                        "SELECT model,input_tokens FROM usage_turns WHERE input_tokens>0",
                    )
                    .fetch_all(&pool)
                    .await
                    .unwrap();
                    let total: i64 = fed.iter().map(|row| row.1).sum();
                    let label = format!("{case}, compaction {compaction}, each {flush_each}");
                    assert_eq!(total, 100 * calls.len() as i64, "{label}: {fed:?}");
                    let served: i64 = fed.iter().filter(|r| r.0 == "m").map(|r| r.1).sum();
                    // An earlier status row was already charged to its model.
                    let earlier = !compaction && matches!(calls[0], Earlier);
                    let expected = 100 * (known + u64::from(earlier)) as i64;
                    assert_eq!(served, expected, "{label}: {fed:?}");
                }
            }
        }
    }

    #[tokio::test]
    async fn the_feed_keeps_rows_for_35_days() {
        let pool = pool().await;
        let now = 20_000 * 86_400;
        let day = 86_400;
        for (run, at) in [
            ("old", now - 36 * day),
            ("last_week", now - 8 * day),
            ("last_month", now - 34 * day),
            ("recent", now - day),
        ] {
            flush(&pool, run, Some(&party("m", true)), totals(1, 1, 1), at).await;
        }
        sqlx::query("INSERT INTO usage_owner(owner_id,period,number) VALUES('owner','day',?),('owner','day',?)")
            .bind(20_000 - 401)
            .bind(20_000 - 399)
            .execute(&pool)
            .await
            .unwrap();
        let mut tx = pool.begin().await.unwrap();
        prune_feed(&mut tx, now).await.unwrap();
        tx.commit().await.unwrap();
        let left: Vec<i64> = sqlx::query_scalar("SELECT seq FROM usage_turns ORDER BY seq")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(left, vec![2, 3, 4]);
        // One agent's people over 30 days: a catalog model's cost is for administrators only.
        let who = party("m", true);
        for (all_costs, cost) in [(true, Some(2)), (false, None)] {
            let people = people_usage(&pool, &who.agent, now - 30 * day, all_costs)
                .await
                .unwrap();
            assert_eq!(people.len(), 1);
            assert_eq!(people[&who.requester].input_tokens, 2);
            assert_eq!(people[&who.requester].cost_micros, cost);
        }
        assert!(people_usage(&pool, "another", 0, true)
            .await
            .unwrap()
            .is_empty());
        let days: Vec<i64> =
            sqlx::query_scalar("SELECT number FROM usage_owner WHERE period='day' ORDER BY number")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert!(!days.contains(&(20_000 - 401)) && days.contains(&(20_000 - 399)));
        // The old run's mark went with it; a run flushed a day ago keeps its mark.
        let marks: Vec<String> =
            sqlx::query_scalar("SELECT run_id FROM usage_marks ORDER BY run_id")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(marks, vec!["last_month", "last_week", "recent"]);
    }

    #[test]
    fn alerts_fire_once_at_80_and_100_percent() {
        assert_eq!(crossed(0, 79, 100), Vec::<u32>::new());
        assert_eq!(crossed(79, 80, 100), vec![80]);
        assert_eq!(crossed(70, 120, 100), vec![80, 100]);
        assert_eq!(crossed(100, 150, 100), Vec::<u32>::new());
        assert_eq!(crossed(0, 5, 0), Vec::<u32>::new());
        assert_eq!(next_reset(86_400 * 3 + 5), 86_400 * 4);
    }

    #[tokio::test]
    async fn an_owner_alert_is_raised_once_and_taken_once() {
        let pool = pool().await;
        crate::due::schema(&pool).await.unwrap();
        for _ in 0..2 {
            raise_owner_alert(&pool, "o1", ALERT_RUNS, today(), 100, 2)
                .await
                .unwrap();
        }
        let due = crate::due::passed(&pool, crate::due::OWNER_ALERT, u64::MAX / 2)
            .await
            .unwrap();
        assert_eq!(due, vec!["o1".to_owned()]);
        assert_eq!(
            take_owner_alerts(&pool, "o1").await.unwrap(),
            vec![(ALERT_RUNS.to_owned(), 100, 2)]
        );
        assert!(take_owner_alerts(&pool, "o1").await.unwrap().is_empty());
        // The same alert the same day is not raised again.
        raise_owner_alert(&pool, "o1", ALERT_RUNS, today(), 100, 2)
            .await
            .unwrap();
        assert!(take_owner_alerts(&pool, "o1").await.unwrap().is_empty());
    }

    #[test]
    fn months_and_flush_timing() {
        assert_eq!(month_of_day(0), 1970 * 12);
        assert_eq!(month_of_day(31), 1970 * 12 + 1);
        // 2024-02-29 and 2024-03-01.
        assert_eq!(month_of_day(19_782), 2024 * 12 + 1);
        assert_eq!(month_of_day(19_783), 2024 * 12 + 2);
        assert!(flush_due("timing-run", 1_000));
        flushed("timing-run", 1_000, false);
        assert!(!flush_due("timing-run", 1_059));
        assert!(flush_due("timing-run", 1_060));
        flushed("timing-run", 0, true);
        assert!(flush_due("timing-run", 1_001));
        let paused = serde_json::json!({"status":"paused"});
        assert!(flushes_when_saved(&paused));
        assert!(flushes_when_saved(
            &serde_json::json!({"status":"waiting_approval","parked":true})
        ));
        assert!(!flushes_when_saved(
            &serde_json::json!({"status":"running"})
        ));
    }

    /// A run that asks models of both kinds: a reply, its summary and its status.
    #[test]
    fn only_calls_to_own_models_count_as_own_cost() {
        let mut run = json!({"failover_state":{"candidate_index":1},"selection_plan":{"candidates":[
            {"entry_id":"platform:a"},{"entry_id":"byo:b"}]}});
        let call = |run: &mut Value, cost: f64| {
            run["usage"]["latest"] = json!({"input_tokens":1,"output_tokens":1,"cost_usd":cost});
        };
        call(&mut run, 0.5);
        record_own_reply(&mut run);
        assert_eq!(run["usage"]["own_cost_usd"], 0.5);
        assert_eq!(run["usage"]["latest"]["own"], true);
        call(&mut run, 0.25);
        record_compaction_share(&mut run, "platform:a", "a", "admin");
        assert!(run["usage"]["latest"]["own"].is_null());
        call(&mut run, 0.125);
        record_status_share(&mut run, "byo:b", "b", "owner");
        assert_eq!(run["usage"]["own_cost_usd"], 0.625);
        run["failover_state"]["candidate_index"] = json!(0);
        call(&mut run, 2.0);
        record_own_reply(&mut run);
        // Neither a call nobody can name nor one without a report.
        record_own_cost(&mut run, "");
        run["usage"]["latest"] = Value::Null;
        record_own_cost(&mut run, "byo:b");
        assert_eq!(run["usage"]["own_cost_usd"], 0.625);
    }

    #[tokio::test]
    async fn an_agents_day_and_month_totals_per_model_follow_its_runs() {
        let pool = pool().await;
        let day = 20_000;
        let now = day * 86_400 + 100;
        assert!(
            flush(
                &pool,
                "r1",
                Some(&party("m1", true)),
                totals(100, 10, 400),
                now
            )
            .await
        );
        assert!(flush(&pool, "r1", None, totals(160, 30, 900), now + 70).await);
        // A second model that reports no cost keeps a null cost, never a made-up zero.
        let mut unreported = totals(20, 2, 0);
        unreported.known_cost_calls = 0;
        assert!(flush(&pool, "r2", Some(&party("m2", false)), unreported, now).await);
        // Another agent's run is not counted here.
        let mut elsewhere = party("m1", true);
        elsewhere.agent = "other".into();
        assert!(flush(&pool, "r3", Some(&elsewhere), totals(50, 5, 5), now).await);
        let (today, month) = agent_usage(&pool, "agent", day, true).await.unwrap();
        let m1 = ModelUsage {
            model: "m1".into(),
            calls: 16,
            input_tokens: 160,
            cached_input_tokens: 80,
            output_tokens: 30,
            compute_ms: 0,
            cost_micros: Some(900),
        };
        let m2 = ModelUsage {
            model: "m2".into(),
            calls: 2,
            input_tokens: 20,
            cached_input_tokens: 10,
            output_tokens: 2,
            compute_ms: 0,
            cost_micros: None,
        };
        assert_eq!(today, vec![m1.clone(), m2.clone()]);
        assert_eq!(month, vec![m1.clone(), m2.clone()]);
        // The same model name from the owner's own connection: only that part of the cost is for
        // the owner. An old row holds no such part.
        assert!(
            flush(
                &pool,
                "r4",
                Some(&party("m1", false)),
                totals(10, 1, 50),
                now
            )
            .await
        );
        let cost = |rows: &[ModelUsage]| rows[0].cost_micros;
        let (all, _) = agent_usage(&pool, "agent", day, true).await.unwrap();
        let (own, own_month) = agent_usage(&pool, "agent", day, false).await.unwrap();
        assert_eq!((cost(&all), cost(&own)), (Some(950), Some(50)));
        assert_eq!((cost(&own_month), own[1].cost_micros), (Some(50), None));
        assert_eq!(own[0].input_tokens, 170);
        // The next day has no day rows yet; the month still holds them.
        let (tomorrow, month) = agent_usage(&pool, "agent", day + 1, true).await.unwrap();
        assert!(tomorrow.is_empty());
        assert_eq!(
            month.len(),
            usize::from(month_of_day(day + 1) == month_of_day(day)) * 2
        );
        // Day rows go after 35 days, month rows stay.
        let mut tx = pool.begin().await.unwrap();
        prune_feed(&mut tx, now + 36 * 86_400).await.unwrap();
        tx.commit().await.unwrap();
        let periods: Vec<String> =
            sqlx::query_scalar("SELECT DISTINCT period FROM usage_agent WHERE agent_id='agent'")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(periods, vec!["month".to_owned()]);
    }

    /// One model call of run `id` by `party` with run totals `t` at `now`, flushed as
    /// [`record`] does (switch flush first, then the call's own flush when due or switched).
    async fn call(pool: &SqlitePool, id: &str, party: &RunParty, t: RunTotals, now: i64) {
        let switched = model_switch(id, party, t);
        if let Some((old, old_totals)) = &switched {
            submit_flush(pool, id, Some(old.clone()), *old_totals, now)
                .await
                .unwrap();
        }
        if switched.is_some() || flush_due(id, now) {
            flush(pool, id, Some(party), t, now).await;
            flushed(id, now, false);
        }
    }

    async fn per_model(pool: &SqlitePool) -> Vec<(String, i64, i64, i64)> {
        sqlx::query_as("SELECT model,SUM(input_tokens),SUM(output_tokens),SUM(calls) FROM usage_agent WHERE period='day' GROUP BY model ORDER BY model")
            .fetch_all(pool)
            .await
            .unwrap()
    }

    async fn owner_total(pool: &SqlitePool) -> (i64, i64) {
        sqlx::query_as("SELECT input_tokens,output_tokens FROM usage_owner WHERE period='day'")
            .fetch_one(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_model_switch_flushes_the_earlier_model_first() {
        let pool = pool().await;
        let now = 20_000 * 86_400 + 100;
        let run = "switch-first";
        // Calls on a: 500/50, then 300/30 in the same minute (not due); then b: 100/10.
        call(&pool, run, &party("a", true), totals(500, 50, 0), now).await;
        call(&pool, run, &party("a", true), totals(800, 80, 0), now + 5).await;
        call(&pool, run, &party("b", true), totals(900, 90, 0), now + 10).await;
        assert_eq!(
            per_model(&pool).await,
            vec![("a".into(), 800, 80, 80), ("b".into(), 100, 10, 10)]
        );
        // The sum over models is the run's total, and the owner's total matches it.
        assert_eq!(owner_total(&pool).await, (900, 90));
        // The end-of-run flush adds nothing more.
        assert!(!flush(&pool, run, None, totals(900, 90, 0), now + 20).await);
        assert_eq!(owner_total(&pool).await, (900, 90));
    }

    #[tokio::test]
    async fn run_end_after_a_switch_charges_the_last_model() {
        let pool = pool().await;
        let now = 20_000 * 86_400 + 100;
        let run = "switch-end";
        call(&pool, run, &party("a", true), totals(500, 50, 0), now).await;
        call(&pool, run, &party("b", false), totals(600, 60, 0), now + 5).await;
        call(&pool, run, &party("b", false), totals(700, 70, 0), now + 10).await;
        // Run ends with b's last call unflushed: it goes to b, not a.
        assert!(flush(&pool, run, None, totals(700, 70, 0), now + 20).await);
        assert_eq!(
            per_model(&pool).await,
            vec![("a".into(), 500, 50, 50), ("b".into(), 200, 20, 20)]
        );
        assert_eq!(owner_total(&pool).await, (700, 70));
        // b is an own model: its rows carry its own catalog flag.
        let flags: Vec<(String, bool)> =
            sqlx::query_as("SELECT DISTINCT model,catalog FROM usage_turns ORDER BY model")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(flags, vec![("a".into(), true), ("b".into(), false)]);
    }

    #[tokio::test]
    async fn a_switch_back_flushes_again() {
        let pool = pool().await;
        let now = 20_000 * 86_400 + 100;
        let run = "switch-back";
        call(&pool, run, &party("a", true), totals(100, 10, 0), now).await;
        call(&pool, run, &party("a", true), totals(200, 20, 0), now + 1).await;
        call(&pool, run, &party("b", true), totals(300, 30, 0), now + 2).await;
        call(&pool, run, &party("b", true), totals(400, 40, 0), now + 3).await;
        call(&pool, run, &party("a", true), totals(500, 50, 0), now + 4).await;
        call(&pool, run, &party("a", true), totals(600, 60, 0), now + 5).await;
        assert!(flush(&pool, run, None, totals(600, 60, 0), now + 6).await);
        assert_eq!(
            per_model(&pool).await,
            vec![("a".into(), 400, 40, 40), ("b".into(), 200, 20, 20)]
        );
        assert_eq!(owner_total(&pool).await, (600, 60));
    }

    #[tokio::test]
    async fn agent_alerts_name_the_agent_and_show_on_the_day_they_were_raised() {
        let pool = pool().await;
        crate::due::schema(&pool).await.unwrap();
        let kind = agent_alert(ALERT_AGENT_USERS, "agent-1");
        let day = today();
        raise_owner_alert(&pool, "o1", &kind, day, 80, 20)
            .await
            .unwrap();
        raise_owner_alert(&pool, "o1", ALERT_COMPUTE, day - 1, 100, 900)
            .await
            .unwrap();
        assert_eq!(
            current_owner_alerts(&pool, "o1", day).await.unwrap(),
            vec![(kind.clone(), 80, 20)]
        );
        assert!(current_owner_alerts(&pool, "o2", day)
            .await
            .unwrap()
            .is_empty());
        // Taking alerts for notices does not hide them from the Dashboard that day.
        take_owner_alerts(&pool, "o1").await.unwrap();
        assert_eq!(
            current_owner_alerts(&pool, "o1", day).await.unwrap().len(),
            1
        );
        assert_eq!(
            alert_text(&kind, 80, 20, Some("Helper")).unwrap(),
            "Your agent “Helper” has had 80% of its 20 people in the last 30 days."
        );
        assert!(alert_text(&kind, 100, 20, None)
            .unwrap()
            .starts_with("One of your agents has had its 20 people"));
        assert!(alert_text(
            &agent_alert(ALERT_LEVEL_LIMITS, "a"),
            100,
            0,
            Some("Helper")
        )
        .unwrap()
        .starts_with("People using your agent “Helper” reached"));
        assert!(alert_text(&agent_alert(ALERT_AGENT_AT_ONCE, "a"), 80, 3, None).is_some());
        assert!(alert_text(ALERT_LEVEL_LIMITS, 80, 0, None).is_none());
        // Owner-wide kinds read as before.
        assert!(alert_text(ALERT_RUNS, 100, 2, None)
            .unwrap()
            .contains("2 runs at once"));
    }
}
