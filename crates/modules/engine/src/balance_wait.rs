//! Runs that wait until their payer's catalog models may run again (docs/model-assignment.md, "The
//! owner's catalog switch"): the mark on the run, the list of waiting runs in `app.db`, and the
//! rules of the pass that continues each of them once. The pass itself runs in the API process
//! (`src/access_jobs.rs`), which owns the ordinary Resume command.
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row as _, SqlitePool};
use std::collections::{HashMap, VecDeque};
use webagent_models::catalog_switch::{CatalogBlocked, Stage};

/// How long a run continues by itself, in seconds. After it only a person resumes the run.
pub const EXPIRY: u64 = 24 * 3600;
/// The most runs one pass continues, shared evenly between the payers who may go on.
pub const PER_PASS: usize = 100;
/// A row is written before its run is saved, and a run that continued keeps its old mark until a
/// model answers, so a row that does not match its run is kept this long, in seconds.
const UNMATCHED: u64 = 600;
/// The pause before a run that could not be continued is tried again, in seconds.
const RETRY: u64 = 300;
/// Start of the request id a pass resumes a run with; the wait's number follows.
const REQUEST: &str = "balance-resume-";

/// Creates the list of waiting runs; idempotent.
pub async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS balance_waits(run_id TEXT PRIMARY KEY,account TEXT NOT NULL,owner_id TEXT NOT NULL,agent_id TEXT NOT NULL,wait INTEGER NOT NULL,since INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS balance_waits_owner ON balance_waits(owner_id,since);",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// The open wait of a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    /// Its number among the run's waits; never used twice for one run.
    pub wait: u64,
    pub since: u64,
}

impl Mark {
    /// What the sentence about this wait says at `now`.
    #[must_use]
    pub fn stage(self, now: u64) -> Stage {
        if now.saturating_sub(self.since) < EXPIRY {
            Stage::Paused
        } else {
            Stage::Expired
        }
    }
}

/// Marks `run` as waiting from `now`. A run never waits for a usage limit as well.
pub(crate) fn begin(run: &mut Value, blocked: &CatalogBlocked, now: u64) {
    clear(run);
    let wait = run["limit_waits"].as_u64().unwrap_or(0) + 1;
    run["limit_waits"] = json!(wait);
    run["balance_wait"] =
        json!({"wait":wait,"since":now,"reason":blocked.reason,"owner":blocked.owner});
}

/// Removes what an earlier refusal or wait left on `run`; the numbers go on rising.
pub fn clear(run: &mut Value) {
    if let Some(fields) = run.as_object_mut() {
        for field in ["balance_wait", "limit_wait", "catalog_refusal"] {
            fields.remove(field);
        }
    }
}

/// Notes that a pass continued the waiting `run`. The mark stays until a model answers, which
/// tells its person that it went on; one that pauses for something else first is not waiting.
pub fn resumed(run: &mut Value) {
    run["balance_wait"]["resumed"] = json!(true);
}

/// The wait `run` is in now.
#[must_use]
pub fn waiting(run: &Value) -> Option<Mark> {
    if run["status"] != "paused" || run["balance_wait"]["resumed"] == true {
        return None;
    }
    Some(Mark {
        wait: run["balance_wait"]["wait"].as_u64()?,
        since: run["balance_wait"]["since"].as_u64()?,
    })
}

/// Whether `run`, or its stored view, waits and still continues by itself at `now`.
#[must_use]
pub fn continues(run: &Value, now: u64) -> bool {
    let since = waiting(run)
        .map(|mark| mark.since)
        .or_else(|| waiting_since(run));
    since.is_some_and(|since| now.saturating_sub(since) < EXPIRY)
}

/// When a stored run view began to wait for balance, if it does (`balance_since`).
#[must_use]
pub fn waiting_since(view: &Value) -> Option<u64> {
    view["balance_since"].as_u64()
}

/// The request id that resumes wait `wait` of a run.
#[must_use]
pub fn request_id(wait: u64) -> String {
    format!("{REQUEST}{wait}")
}

/// The wait a Resume with `request_id` is for; `None` for every other request.
#[must_use]
pub fn requested(request_id: &str) -> Option<Option<u64>> {
    let number = request_id.strip_prefix(REQUEST)?;
    Some(number.parse().ok())
}

/// One waiting run. `account` is the chat's owner, whose database holds the run; `owner_id` pays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub run_id: String,
    pub account: String,
    pub owner_id: String,
    pub agent_id: String,
    pub wait: i64,
    pub since: i64,
}

impl sqlx::FromRow<'_, SqliteRow> for Row {
    fn from_row(row: &SqliteRow) -> sqlx::Result<Self> {
        Ok(Self {
            run_id: row.try_get("run_id")?,
            account: row.try_get("account")?,
            owner_id: row.try_get("owner_id")?,
            agent_id: row.try_get("agent_id")?,
            wait: row.try_get("wait")?,
            since: row.try_get("since")?,
        })
    }
}

/// Lists `run`, refused by `blocked`, if it waits; called before the run is saved. A run's
/// earlier row is replaced.
pub(crate) async fn hold(
    pool: &SqlitePool,
    account: &str,
    run: &Value,
    blocked: &CatalogBlocked,
) -> Result<()> {
    let (Some(mark), Some(id)) = (waiting(run), run["id"].as_str()) else {
        return Ok(());
    };
    sqlx::query("INSERT OR REPLACE INTO balance_waits(run_id,account,owner_id,agent_id,wait,since) VALUES(?,?,?,?,?,?)")
        .bind(id)
        .bind(account)
        .bind(&blocked.payer)
        .bind(run["agent_id"].as_str().unwrap_or("shared_default"))
        .bind(i64::try_from(mark.wait)?)
        .bind(i64::try_from(mark.since)?)
        .execute(pool)
        .await?;
    Ok(())
}

/// Makes `run`, which `error` refused outside a model step, wait like a refused step does, and
/// lists it. False (nothing changed) for any other error. The caller saves the run.
pub async fn wait_for(
    pool: &SqlitePool,
    account: &str,
    run: &mut Value,
    error: &anyhow::Error,
) -> Result<bool> {
    let Some(blocked) = CatalogBlocked::in_error(error) else {
        return Ok(false);
    };
    crate::runtime::failure::end_refused(run, blocked, false);
    hold(pool, account, run, blocked).await?;
    Ok(true)
}

/// Removes the rows of an account that no longer exists.
pub async fn remove_account(pool: &SqlitePool, user: &str) -> Result<()> {
    sqlx::query("DELETE FROM balance_waits WHERE account=? OR owner_id=?")
        .bind(user)
        .bind(user)
        .execute(pool)
        .await?;
    Ok(())
}

/// Removes `row`, unless its run waits again under a new number.
pub async fn remove(pool: &SqlitePool, row: &Row) -> Result<()> {
    sqlx::query("DELETE FROM balance_waits WHERE run_id=? AND wait=?")
        .bind(&row.run_id)
        .bind(row.wait)
        .execute(pool)
        .await?;
    Ok(())
}

/// The payers with waiting runs at `now`, after removing the rows that expired.
pub async fn payers(pool: &SqlitePool, now: u64) -> Result<Vec<String>> {
    sqlx::query("DELETE FROM balance_waits WHERE since<=?")
        .bind(i64::try_from(now.saturating_sub(EXPIRY))?)
        .execute(pool)
        .await?;
    let payers = sqlx::query_scalar(
        "SELECT owner_id FROM balance_waits GROUP BY owner_id ORDER BY min(since),owner_id",
    )
    .fetch_all(pool)
    .await?;
    Ok(payers)
}

/// The runs that could not be continued a moment ago and when each is tried again, and those to
/// look at because the Model Catalog may have closed their models. Kept in memory: a restart only
/// tries them sooner.
#[derive(Default)]
pub struct Retries {
    later: HashMap<(String, i64), u64>,
    /// What decides which models are closed, as of the last look ([`Self::closed`]).
    seen: Option<(u64, bool)>,
    closed: VecDeque<Row>,
}

impl Retries {
    /// Tries `row` again after a pause.
    pub fn later(&mut self, row: &Row, now: u64) {
        self.later
            .insert((row.run_id.clone(), row.wait), now + RETRY);
    }

    /// The runs this pass continues: the oldest of each of `payers`, taken in turns.
    pub async fn next_rows(
        &mut self,
        pool: &SqlitePool,
        payers: &[String],
        now: u64,
    ) -> Result<Vec<Row>> {
        self.later.retain(|_, at| *at > now);
        let mut waiting = Vec::with_capacity(payers.len());
        for payer in payers {
            let mut rows: VecDeque<Row> = rows_of(pool, payer).await?.into();
            rows.retain(|row| !self.later.contains_key(&(row.run_id.clone(), row.wait)));
            waiting.push(rows);
        }
        let mut taken = Vec::new();
        while taken.len() < PER_PASS {
            let before = taken.len();
            for rows in &mut waiting {
                if taken.len() < PER_PASS {
                    taken.extend(rows.pop_front());
                }
            }
            if taken.len() == before {
                break;
            }
        }
        Ok(taken)
    }

    /// The waiting runs of `payers`, who are still refused, that this pass looks at because the
    /// models open to them changed: all of them once, over as many passes as they need, each time
    /// the published catalog's revision or whether bridge models are closed (`now_seen`) is
    /// another than before. A run that began to wait since then was judged by the new one.
    pub async fn closed_rows(
        &mut self,
        pool: &SqlitePool,
        payers: &[String],
        now_seen: (u64, bool),
    ) -> Result<Vec<Row>> {
        if self.seen != Some(now_seen) {
            let mut rows = VecDeque::new();
            for payer in payers {
                rows.extend(rows_of(pool, payer).await?);
            }
            self.closed = rows;
            self.seen = Some(now_seen);
        }
        let count = self.closed.len().min(PER_PASS);
        Ok(self.closed.drain(..count).collect())
    }

    /// Looks at a `row` of [`Self::closed_rows`] again in a later pass, because its run could not
    /// be read at `now`; not once its wait is over.
    pub fn closed_later(&mut self, row: Row, now: u64) {
        let since = u64::try_from(row.since).unwrap_or(0);
        if now.saturating_sub(since) < EXPIRY {
            self.closed.push_back(row);
        }
    }
}

async fn rows_of(pool: &SqlitePool, payer: &str) -> Result<Vec<Row>> {
    let rows = sqlx::query_as(
        "SELECT run_id,account,owner_id,agent_id,wait,since FROM balance_waits WHERE owner_id=? ORDER BY since,run_id",
    )
    .bind(payer)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// What a pass does with one row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Continue the run.
    Resume,
    /// The row has done its work.
    Remove,
    /// Look again in the next pass.
    Keep,
}

/// What to do with `row` whose run was read as `run` (`None`: there is none), at `now`.
#[must_use]
pub fn step(row: &Row, run: Option<&Value>, now: u64) -> Step {
    let Some(run) = run else {
        return Step::Remove;
    };
    if crate::runtime::failure::terminal(run["status"].as_str().unwrap_or("")) {
        return Step::Remove;
    }
    let listed = u64::try_from(row.wait).unwrap_or(0);
    if waiting(run).is_some_and(|mark| mark.wait == listed) {
        return Step::Resume;
    }
    let marked = run["balance_wait"]["wait"].as_u64();
    let since = u64::try_from(row.since).unwrap_or(0);
    if marked.is_some_and(|wait| wait > listed) || now.saturating_sub(since) >= UNMATCHED {
        Step::Remove
    } else {
        Step::Keep
    }
}

#[cfg(test)]
#[path = "balance_wait_tests.rs"]
mod tests;
