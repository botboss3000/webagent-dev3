//! One record per call made with a model of the installation's Model catalog: who pays for it,
//! which model, how many tokens and how it ended. Never any text, chat or run. Owners' own models
//! and Local models are not recorded. Rows are handed over in memory and written in batches by
//! [`Recorder`]; [`page`] reads them in the form the billing contract asks for.
use anyhow::Result;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{Connection, Row as _, SqliteConnection, SqliteExecutor, SqlitePool};
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::Instant;

/// The largest count one row holds.
const MAX_TOKENS: u64 = 1_000_000_000;
/// The longest a finished call waits for its write while the database works.
const FLUSH_EVERY: Duration = Duration::from_millis(250);
/// The longest pause between two tries while the database fails.
const RETRY_AT_MOST: Duration = Duration::from_secs(5);
/// How long a stopping process waits for its last rows.
pub const DRAIN_LIMIT: Duration = Duration::from_secs(5);
/// Rows held in memory while the database fails; past that new rows are dropped.
const QUEUE_ROWS: usize = 100_000;
/// Rows written, and rows deleted, in one transaction.
const BATCH_ROWS: usize = 1_000;
const DAY_SECONDS: i64 = 24 * 60 * 60;
/// How long rows stay once their reader confirmed them.
const KEEP_READ_DAYS: i64 = 7;
/// How long rows stay when nobody reads them.
const KEEP_UNREAD_DAYS: i64 = 35;
/// The most one page holds.
const PAGE_ROWS: i64 = 500;
const PAGE_BYTES: usize = 48_000;

/// What a call was made for; anything else is recorded as `other`.
const KINDS: [&str; 9] = [
    "reply",
    "summary",
    "status",
    "naming",
    "safety_check",
    "decision",
    "helper",
    "image",
    "other",
];

/// Who pays for a call and what it was made for, as attached to the catalog's key. `owner` is the
/// payer (`LiveAccess::payer_id`): the agent's owner, and on the built-in Designer the person it
/// works for.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Facts {
    pub owner: String,
    pub agent: String,
    pub requester: String,
    pub entry_id: String,
    pub model: String,
    pub kind: String,
    pub billable: bool,
}

/// How a call ended. `Stopped` means a person pressed Stop or a newer message replaced the reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Stopped,
    Failed,
}
impl Outcome {
    fn name(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
        }
    }
}

/// What was seen of one call.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    /// The provider's report as [`crate::reported`] returns it.
    pub usage: Option<Value>,
    /// Text of the request, in bytes; four count as one token.
    pub request_bytes: u64,
    /// Text, tool arguments and thinking received, in bytes.
    pub received_bytes: u64,
}

/// The token counts of one row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub input: u64,
    pub cached_input: u64,
    pub cache_write: u64,
    pub output: u64,
    pub estimated: bool,
    pub cost_micros: Option<u64>,
}

/// The counts to record for a call that ended as `outcome`. The provider's report is taken as it
/// is; what it left out is estimated, but input is never estimated for a failed call.
#[must_use]
pub fn count(outcome: Outcome, seen: &Seen) -> Counts {
    let received = (seen.received_bytes / 4).min(MAX_TOKENS);
    if let Some(usage) = &seen.usage {
        let number = |name: &str| usage[name].as_u64().unwrap_or(0);
        let input = number("input_tokens").min(MAX_TOKENS);
        let cached_input = number("cached_input_tokens").min(input);
        let output = number("output_tokens").min(MAX_TOKENS);
        // A call that was cut off reported its output so far, or none yet.
        let estimated = outcome != Outcome::Completed && received > output;
        return Counts {
            input,
            cached_input,
            cache_write: number("cache_write_tokens").min(input - cached_input),
            output: if estimated { received } else { output },
            estimated,
            cost_micros: usage["cost_usd"].as_f64().map(micros),
        };
    }
    let sent = (seen.request_bytes / 4).min(MAX_TOKENS);
    let input = match outcome {
        Outcome::Completed => sent,
        // Stopped before the provider answered anything: nothing to count.
        Outcome::Stopped if seen.received_bytes == 0 => return Counts::default(),
        Outcome::Stopped => sent,
        Outcome::Failed if seen.received_bytes == 0 => return Counts::default(),
        Outcome::Failed => 0,
    };
    Counts {
        input,
        output: received,
        estimated: true,
        ..Counts::default()
    }
}

/// `dollars` in millionths, rounded up; the subtraction keeps 0.00041 at 410.
fn micros(dollars: f64) -> u64 {
    (dollars * 1_000_000.0 - 1e-6).ceil().max(0.0) as u64
}

/// `text` within the contract: at most `most` characters, each one `allowed`, never empty.
fn within(text: &str, most: usize, allowed: impl Fn(char) -> bool) -> String {
    let kept: String = text
        .chars()
        .take(most)
        .map(|c| if allowed(c) { c } else { '_' })
        .collect();
    if kept.is_empty() {
        "_".to_owned()
    } else {
        kept
    }
}

/// One finished call. [`Row::new`] keeps every value within the contract's limits.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub call_id: String,
    pub owner: String,
    pub agent: String,
    pub requester: String,
    pub entry_id: String,
    pub model: String,
    pub kind: &'static str,
    pub counts: Counts,
    pub outcome: Outcome,
    pub billable: bool,
    pub started_at: i64,
    pub finished_at: i64,
}
impl Row {
    /// The row of the call `call_id`; times are Unix seconds.
    #[must_use]
    pub fn new(
        facts: &Facts,
        call_id: String,
        outcome: Outcome,
        counts: Counts,
        started_at: i64,
        finished_at: i64,
    ) -> Self {
        let id = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
        Self {
            call_id,
            owner: within(&facts.owner, 64, id),
            agent: within(&facts.agent, 64, id),
            requester: within(&facts.requester, 128, |c| !c.is_control()),
            entry_id: within(&facts.entry_id, 64, id),
            model: within(&facts.model, 128, |c| {
                c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '/' | ':')
            }),
            kind: KINDS
                .into_iter()
                .find(|kind| *kind == facts.kind)
                .unwrap_or("other"),
            counts,
            outcome,
            billable: facts.billable,
            started_at,
            finished_at: finished_at.max(started_at),
        }
    }
}

/// Create the two tables of `app.db`: the calls, and the random name of this list of calls.
pub async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS catalog_calls(
           seq INTEGER PRIMARY KEY AUTOINCREMENT CHECK(seq >= 1),
           call_id TEXT NOT NULL UNIQUE CHECK(length(call_id) BETWEEN 1 AND 64
             AND call_id NOT GLOB '*[^A-Za-z0-9_-]*'),
           owner_id TEXT NOT NULL, agent_id TEXT NOT NULL, requester_id TEXT NOT NULL,
           entry_id TEXT NOT NULL, model TEXT NOT NULL, kind TEXT NOT NULL,
           input INTEGER NOT NULL, cached_input INTEGER NOT NULL,
           cache_write INTEGER NOT NULL, output INTEGER NOT NULL,
           outcome TEXT NOT NULL, estimated INTEGER NOT NULL, cost_micros INTEGER,
           billable INTEGER NOT NULL, started_at INTEGER NOT NULL, finished_at INTEGER NOT NULL);
         CREATE INDEX IF NOT EXISTS catalog_calls_finished ON catalog_calls(finished_at);
         CREATE INDEX IF NOT EXISTS catalog_calls_billable ON catalog_calls(seq) WHERE billable = 1;
         CREATE TABLE IF NOT EXISTS catalog_feed(
           id INTEGER PRIMARY KEY CHECK(id=1), feed_id TEXT NOT NULL);
         INSERT OR IGNORE INTO catalog_feed(id,feed_id) VALUES(1,lower(hex(randomblob(16))));",
    )
    .execute(pool)
    .await?;
    Ok(())
}

struct Queue {
    rows: Mutex<VecDeque<Row>>,
    limit: usize,
    changed: Notify,
    stopping: Notify,
    closed: AtomicBool,
    lost: AtomicU64,
    writer: Mutex<Option<tokio::task::JoinHandle<()>>>,
}
impl Queue {
    fn rows(&self) -> MutexGuard<'_, VecDeque<Row>> {
        self.rows.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn writer(&self) -> MutexGuard<'_, Option<tokio::task::JoinHandle<()>>> {
        self.writer.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Takes finished calls without ever waiting. [`Recorder::start`] also starts the task that
/// writes them to `app.db`, on a connection of its own, and deletes old ones; one per process.
/// Clones share it.
#[derive(Clone)]
pub struct Recorder(Arc<Queue>);
impl Recorder {
    fn holding(limit: usize) -> Self {
        Self(Arc::new(Queue {
            rows: Mutex::new(VecDeque::new()),
            limit,
            changed: Notify::new(),
            stopping: Notify::new(),
            closed: AtomicBool::new(false),
            lost: AtomicU64::new(0),
            writer: Mutex::new(None),
        }))
    }

    /// Start writing to the database of `pool`, whose [`schema`] must exist.
    #[must_use]
    pub fn start(pool: &SqlitePool, confirmed: Confirmed) -> Self {
        Self::holding(QUEUE_ROWS).writing(pool, confirmed)
    }

    fn writing(self, pool: &SqlitePool, confirmed: Confirmed) -> Self {
        let options = pool.connect_options().as_ref().clone();
        let task = tokio::spawn(write_all(self.clone(), options, confirmed));
        *self.0.writer() = Some(task);
        self
    }

    /// Write what is queued, for at most `limit`, then stop. Returns the rows that were left;
    /// they, and calls that finish later, are lost and counted.
    pub async fn drain(&self, limit: Duration) -> usize {
        let task = self.0.writer().take();
        let Some(mut task) = task else {
            return 0;
        };
        self.0.stopping.notify_one();
        if tokio::time::timeout(limit, &mut task).await.is_err() {
            task.abort();
            let _ = task.await;
        }
        // Under the lock, so that a call finishing now is either counted here or refused.
        let left = {
            let rows = self.0.rows();
            self.0.closed.store(true, Ordering::Release);
            rows.len()
        };
        if left > 0 {
            self.lose(left as u64, "Records of catalog model calls were not saved");
        }
        left
    }

    /// A recorder that only keeps its rows in memory, for tests.
    #[must_use]
    pub fn in_memory() -> Self {
        Self::holding(QUEUE_ROWS)
    }

    /// The rows not written yet, oldest first.
    #[must_use]
    pub fn rows(&self) -> Vec<Row> {
        self.0.rows().iter().cloned().collect()
    }

    /// How many rows were dropped so far.
    #[must_use]
    pub fn lost(&self) -> u64 {
        self.0.lost.load(Ordering::Relaxed)
    }

    /// Hand over one finished call. It is dropped, and counted, when the queue is full or the
    /// writer has already stopped.
    pub fn submit(&self, row: Row) {
        let mut rows = self.0.rows();
        if rows.len() >= self.0.limit || self.0.closed.load(Ordering::Acquire) {
            drop(rows);
            self.lose(1, "The record of a catalog model call was dropped");
            return;
        }
        rows.push_back(row);
        drop(rows);
        self.0.changed.notify_one();
    }

    fn lose(&self, rows: u64, why: &str) {
        let lost = self.0.lost.fetch_add(rows, Ordering::Relaxed) + rows;
        tracing::error!(rows, lost_so_far = lost, "{why}");
    }
}

/// The highest `seq` whose reader has saved everything up to it; `None` while nobody reads. An
/// error means unknown, and then nothing is deleted.
pub type Confirmed =
    Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Result<Option<i64>>> + Send>> + Send + Sync>;

/// For [`Recorder::start`] while nobody reads the calls.
#[must_use]
pub fn unread() -> Confirmed {
    Arc::new(|| Box::pin(async { Ok(None) }))
}

/// Now in Unix seconds.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// The writer's task: write what is queued at most every [`FLUSH_EVERY`], delete old rows at the
/// start and once a day, and end when asked to stop and nothing is queued.
async fn write_all(recorder: Recorder, options: SqliteConnectOptions, confirmed: Confirmed) {
    let queue = recorder.0.clone();
    let mut connection: Option<SqliteConnection> = None;
    let mut pause = FLUSH_EVERY;
    let mut prune_at = Instant::now();
    let mut stopping = false;
    loop {
        if !stopping
            && Instant::now() >= prune_at
            && !prune_some(&mut connection, &options, &confirmed).await
        {
            prune_at = Instant::now() + Duration::from_secs(DAY_SECONDS as u64);
        }
        if queue.rows().is_empty() {
            if stopping {
                break;
            }
            tokio::select! {
                biased;
                () = queue.stopping.notified() => stopping = true,
                () = queue.changed.notified() => {}
                () = tokio::time::sleep_until(prune_at) => {}
            }
            continue;
        }
        if !stopping || pause > FLUSH_EVERY {
            tokio::select! {
                biased;
                () = queue.stopping.notified() => stopping = true,
                () = tokio::time::sleep(pause) => {}
            }
        }
        match write_batch(&recorder, &mut connection, &options).await {
            Ok(()) => pause = FLUSH_EVERY,
            Err(error) => {
                // A broken connection is closed; closing it undoes what was not committed.
                connection = None;
                pause = (pause * 2).min(RETRY_AT_MOST);
                tracing::warn!(%error, waiting = queue.rows().len(),
                    "Records of catalog model calls could not be saved; trying again");
            }
        }
    }
}

/// The writer's connection, opened when it is first needed or after a failure.
async fn connected<'a>(
    connection: &'a mut Option<SqliteConnection>,
    options: &SqliteConnectOptions,
) -> Result<&'a mut SqliteConnection> {
    if connection.is_none() {
        *connection = Some(SqliteConnection::connect_with(options).await?);
    }
    connection
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("Database connection missing"))
}

/// Write the oldest queued rows in one transaction. They leave the queue only once they are
/// committed, so an error loses nothing.
async fn write_batch(
    recorder: &Recorder,
    connection: &mut Option<SqliteConnection>,
    options: &SqliteConnectOptions,
) -> Result<()> {
    let batch: Vec<Row> = recorder.0.rows().iter().take(BATCH_ROWS).cloned().collect();
    let db = connected(connection, options).await?;
    match insert(db, &batch).await {
        Ok(()) => {
            recorder.0.rows().drain(..batch.len());
        }
        Err(error) if refused(&error) => {
            for row in &batch {
                match insert(db, std::slice::from_ref(row)).await {
                    Ok(()) => {}
                    Err(error) if refused(&error) => {
                        recorder.lose(1, "The database refused the record of a catalog model call");
                    }
                    Err(error) => return Err(error.into()),
                }
                recorder.0.rows().pop_front();
            }
        }
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Whether the table itself refuses a row, so that trying again cannot help.
fn refused(error: &sqlx::Error) -> bool {
    use sqlx::error::ErrorKind;
    error.as_database_error().is_some_and(|error| {
        matches!(
            error.kind(),
            ErrorKind::CheckViolation
                | ErrorKind::NotNullViolation
                | ErrorKind::UniqueViolation
                | ErrorKind::ForeignKeyViolation
        )
    })
}

/// Insert `rows` in one transaction; a row already there, after an unclear commit, is skipped.
/// It is looked for first: `ON CONFLICT DO NOTHING` would use up a `seq`, and billing takes a
/// missing number for a deleted call.
async fn insert(db: &mut SqliteConnection, rows: &[Row]) -> Result<(), sqlx::Error> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    for row in rows {
        sqlx::query(
            "INSERT INTO catalog_calls(call_id,owner_id,agent_id,requester_id,entry_id,model,kind,
               input,cached_input,cache_write,output,outcome,estimated,cost_micros,billable,
               started_at,finished_at)
             SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17
             WHERE NOT EXISTS(SELECT 1 FROM catalog_calls WHERE call_id=?1)",
        )
        .bind(&row.call_id)
        .bind(&row.owner)
        .bind(&row.agent)
        .bind(&row.requester)
        .bind(&row.entry_id)
        .bind(&row.model)
        .bind(row.kind)
        .bind(row.counts.input as i64)
        .bind(row.counts.cached_input as i64)
        .bind(row.counts.cache_write as i64)
        .bind(row.counts.output as i64)
        .bind(row.outcome.name())
        .bind(row.counts.estimated)
        .bind(row.counts.cost_micros.map(|cost| cost as i64))
        .bind(row.billable)
        .bind(row.started_at)
        .bind(row.finished_at)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

/// One step of the daily cleaning; whether there may be more to delete. Any failure ends it for
/// the day.
async fn prune_some(
    connection: &mut Option<SqliteConnection>,
    options: &SqliteConnectOptions,
    confirmed: &Confirmed,
) -> bool {
    let step = async {
        let confirmed = confirmed().await?;
        prune(connected(connection, options).await?, now(), confirmed).await
    };
    match step.await {
        Ok(deleted) => deleted >= BATCH_ROWS as u64,
        Err(error) => {
            *connection = None;
            tracing::warn!(%error, "Old records of catalog model calls were not deleted");
            false
        }
    }
}

/// Delete up to 1,000 old rows and return how many. With a `confirmed` position: rows older than
/// 7 days below it. Without one: rows older than 35 days. The newest row always stays, so the
/// highest `seq` never goes back.
pub async fn prune(db: &mut SqliteConnection, now: i64, confirmed: Option<i64>) -> Result<u64> {
    let days = if confirmed.is_some() {
        KEEP_READ_DAYS
    } else {
        KEEP_UNREAD_DAYS
    };
    let deleted = sqlx::query(
        "DELETE FROM catalog_calls WHERE seq IN (
           SELECT seq FROM catalog_calls WHERE finished_at < ? AND seq < ?
             AND seq < (SELECT max(seq) FROM catalog_calls) LIMIT ?)",
    )
    .bind(now - days * DAY_SECONDS)
    .bind(confirmed.unwrap_or(i64::MAX))
    .bind(BATCH_ROWS as i64)
    .execute(db)
    .await?;
    Ok(deleted.rows_affected())
}

/// One answer to a reader of the calls.
#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    /// Calls in `seq` order, in the contract's form; `more` when others follow them.
    Rows {
        rows: Vec<Value>,
        more: bool,
        newest_seq: i64,
    },
    /// The call at the reader's position is gone or another one: a database was restored.
    PositionLost,
}

/// The calls after the position `after`, whose call was `after_call_id`; 0 reads from the oldest.
/// At most 500 rows and 48,000 bytes.
pub async fn page(pool: &SqlitePool, after: i64, after_call_id: Option<&str>) -> Result<Page> {
    let mut tx = pool.begin().await?;
    if after != 0 {
        let found: Option<String> =
            sqlx::query_scalar("SELECT call_id FROM catalog_calls WHERE seq=?")
                .bind(after)
                .fetch_optional(&mut *tx)
                .await?;
        if found.is_none() || found.as_deref() != after_call_id {
            return Ok(Page::PositionLost);
        }
    }
    let newest_seq: i64 = sqlx::query_scalar("SELECT coalesce(max(seq),0) FROM catalog_calls")
        .fetch_one(&mut *tx)
        .await?;
    let found = sqlx::query("SELECT * FROM catalog_calls WHERE seq>? ORDER BY seq LIMIT ?")
        .bind(after)
        .bind(PAGE_ROWS)
        .fetch_all(&mut *tx)
        .await?;
    let mut rows: Vec<Value> = Vec::with_capacity(found.len());
    let mut last = after;
    // The answer's other fields and the brackets, then each row with its comma.
    let mut bytes = 200;
    for row in &found {
        let seq: i64 = row.try_get("seq")?;
        let value = json!({
            "seq": seq,
            "call_id": row.try_get::<String, _>("call_id")?,
            "owner": row.try_get::<String, _>("owner_id")?,
            "agent": row.try_get::<String, _>("agent_id")?,
            "requester": row.try_get::<String, _>("requester_id")?,
            "entry_id": row.try_get::<String, _>("entry_id")?,
            "model": row.try_get::<String, _>("model")?,
            "kind": row.try_get::<String, _>("kind")?,
            "input": row.try_get::<i64, _>("input")?,
            "cached_input": row.try_get::<i64, _>("cached_input")?,
            "cache_write": row.try_get::<i64, _>("cache_write")?,
            "output": row.try_get::<i64, _>("output")?,
            "outcome": row.try_get::<String, _>("outcome")?,
            "estimated": row.try_get::<bool, _>("estimated")?,
            "cost_micros": row.try_get::<Option<i64>, _>("cost_micros")?,
            "billable": row.try_get::<bool, _>("billable")?,
            "started_at": row.try_get::<i64, _>("started_at")?,
            "finished_at": row.try_get::<i64, _>("finished_at")?,
        });
        bytes += value.to_string().len() + 1;
        if bytes > PAGE_BYTES {
            break;
        }
        rows.push(value);
        last = seq;
    }
    Ok(Page::Rows {
        rows,
        more: last < newest_seq,
        newest_seq,
    })
}

/// The random name of this list of calls, and its newest `seq` (0: no call yet).
pub async fn feed(pool: &SqlitePool) -> Result<(String, i64)> {
    Ok(sqlx::query_as(
        "SELECT feed_id,(SELECT coalesce(max(seq),0) FROM catalog_calls) FROM catalog_feed
        WHERE id=1",
    )
    .fetch_one(pool)
    .await?)
}

/// Whether the call at `seq` is still there and is `call_id`.
pub async fn is_at(db: impl SqliteExecutor<'_>, seq: i64, call_id: &str) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM catalog_calls WHERE seq=? AND call_id=?)")
            .bind(seq)
            .bind(call_id)
            .fetch_one(db)
            .await?,
    )
}

/// When the oldest billable call after `confirmed` finished: billing owes an answer since then.
pub async fn first_unconfirmed(db: impl SqliteExecutor<'_>, confirmed: i64) -> Result<Option<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT finished_at FROM catalog_calls WHERE billable=1 AND seq>? ORDER BY seq LIMIT 1",
    )
    .bind(confirmed)
    .fetch_optional(db)
    .await?)
}

/// How many calls follow `confirmed`, billable or not.
pub async fn unread_count(db: impl SqliteExecutor<'_>, confirmed: i64) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM catalog_calls WHERE seq>?")
            .bind(confirmed)
            .fetch_one(db)
            .await?,
    )
}

/// When the oldest call after `confirmed` finished, billable or not.
pub async fn first_unread(db: impl SqliteExecutor<'_>, confirmed: i64) -> Result<Option<i64>> {
    Ok(
        sqlx::query_scalar(
            "SELECT finished_at FROM catalog_calls WHERE seq>? ORDER BY seq LIMIT 1",
        )
        .bind(confirmed)
        .fetch_optional(db)
        .await?,
    )
}

#[cfg(test)]
#[path = "catalog_calls_tests.rs"]
mod tests;
