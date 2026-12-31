//! LOOP-WRITER (design `loop-gate-writes` R1): the shared-database writer of a loop process.
//!
//! A run step used to write the daily usage ledger and the usage feed to `app.db` itself,
//! inside the loop's process-wide lock; when another process held `app.db`'s single writer
//! place, the whole loop waited. Now a run step hands the writer a small record and goes on;
//! the writer commits everything queued in one transaction per drain, on its own single
//! connection.
//!
//! Rules (all bounds are the live `scheduler.writer_*` settings):
//! - The queue is bounded. When it is full the caller waits for room; a record is never
//!   dropped. Each such wait is counted ([`Stats::full_waits`]).
//! - A drain runs when anything is queued, at most every `writer_interval_ms`, with at most
//!   `writer_batch` records per transaction. A failed transaction is retried whole with
//!   backoff, in the same order, so a run's end-of-run flush is never written before its
//!   turns.
//! - The daily-limit check adds this process's queued, not yet committed turns
//!   ([`pending`]), so a queue never lets a run pass its limit. Other loop processes' turns
//!   are seen after their drain (up to one interval later): at most one model call per loop
//!   per account over the limit, which is already the case for calls in flight.
//! - Stop ([`Started::stop`]) closes the intake and drains what is queued until a deadline;
//!   records that arrive after it are written directly, as before.
//! - A crash loses at most the queued records: their turns are missing from the daily
//!   counts (an under-count), and the usage feed catches up at the run's next flush, which
//!   adds the difference from the run record's own totals.
//!
//! R2b: an action or a reconcile that fails `MAX_ATTEMPTS` times in a row is logged and
//! skipped, so it cannot hold every later drain; the batch's own statements are retried without
//! limit (see `MAX_ATTEMPTS` for why).
//!
//! R2: the writer also runs, outside the loop's lock, the requester-slot reconcile a finished
//! run's save asks for ([`Record::Reconcile`], one per drain, after the drain's statements) and
//! the approval-expiry due row of an account visit ([`Record::Action`]); both are idempotent.
//!
//! One writer per `app.db` file in a process ([`start`]); a process without one (the API,
//! tests) writes directly.
use crate::usage_ledger::{self, ModelShare, RunParty, RunTotals, Turn};
use anyhow::Result;
use sqlx::SqlitePool;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

/// Records the queue holds by default before callers wait for room.
pub const DEFAULT_QUEUE: usize = 4_096;
/// Default shortest time between two drains (milliseconds).
pub const DEFAULT_INTERVAL_MS: u64 = 50;
/// Default most records committed in one transaction.
pub const DEFAULT_BATCH: usize = 500;
/// How long a stopping loop keeps draining its queue.
pub const STOP_DEADLINE: Duration = Duration::from_secs(5);
/// Longest wait between two attempts of a failed transaction.
const MAX_BACKOFF: Duration = Duration::from_secs(2);

/// A deferred action on the shared database that is not one of the writer's own statements
/// (R2: an approval-expiry due row). Run after the batch's statements commit, in queue order,
/// retried like a transaction; it must be idempotent.
pub type Action = Arc<
    dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>>
        + Send
        + Sync,
>;

/// One deferred shared-database write.
#[derive(Clone)]
pub enum Record {
    /// One model call: the requester's and (when charged) the agent's daily counts on `day`,
    /// with the run's usage feed flush when one was due at `at`.
    Turn {
        requester: String,
        agent: Option<String>,
        day: i64,
        turn: Turn,
        flush: Option<(String, RunParty, RunTotals)>,
        at: i64,
    },
    /// A run's usage feed flush as of `at`: when it finished, stopped, paused or parked
    /// (`party` none: the mark's), or for the earlier model when its model changed.
    Flush {
        run: String,
        party: Option<RunParty>,
        totals: RunTotals,
        at: i64,
    },
    /// One model's share of a run (its Run status or compaction calls), flushed as of `at` under that model.
    ShareFlush {
        run: String,
        share: ModelShare,
        at: i64,
    },
    /// R2: a run finished: reconcile the requester run slots once its save has committed
    /// (the process's registered reconcile, [`Started::set_reconcile`]). Several in one drain
    /// run one reconcile, which covers every changed account.
    Reconcile,
    /// R2: an idempotent action, named for the logs.
    Action(&'static str, Action),
}

impl std::fmt::Debug for Record {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Turn { requester, day, .. } => write!(f, "Turn({requester}, {day})"),
            Self::Flush { run, .. } => write!(f, "Flush({run})"),
            Self::ShareFlush { run, .. } => write!(f, "ShareFlush({run})"),
            Self::Reconcile => f.write_str("Reconcile"),
            Self::Action(name, _) => write!(f, "Action({name})"),
        }
    }
}

impl Record {
    /// The (scope, id, day) daily counts this record adds one turn to: not the requester's for a
    /// call its agent's payer is charged for.
    fn counts(&self) -> Vec<(&'static str, String, i64)> {
        match self {
            Self::Turn {
                requester,
                agent,
                day,
                turn,
                ..
            } => (!turn.paid)
                .then(|| (usage_ledger::REQUESTER, requester.clone(), *day))
                .into_iter()
                .chain(
                    agent
                        .iter()
                        .map(|agent| (usage_ledger::AGENT, agent.clone(), *day)),
                )
                .collect(),
            Self::Flush { .. } | Self::ShareFlush { .. } | Self::Reconcile | Self::Action(..) => {
                Vec::new()
            }
        }
    }

    /// Whether this record is one of the writer's own statements (written in the batch's
    /// transaction).
    fn statement(&self) -> bool {
        matches!(
            self,
            Self::Turn { .. } | Self::Flush { .. } | Self::ShareFlush { .. }
        )
    }
}

/// An [`Action`] from an async closure.
pub fn action<F, Fut>(f: F) -> Action
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<()>> + Send + 'static,
{
    Arc::new(
        move || -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>> {
            Box::pin(f())
        },
    )
}

/// The process's requester-slot reconcile, registered by the loop that started the writer.
pub type Reconcile = Action;

/// Reconciles the writers of this process have completed; the scheduler retries claims a
/// full requester refused when this moves (a finished run's slot is free only after it).
static RECONCILED: AtomicU64 = AtomicU64::new(0);

/// How many queued reconciles have completed in this process.
#[must_use]
pub fn reconciled() -> u64 {
    RECONCILED.load(Ordering::Acquire)
}

/// The writer's live settings (`scheduler.writer_queue`, `writer_interval_ms`,
/// `writer_batch`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub queue: usize,
    pub interval_ms: u64,
    pub batch: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            queue: DEFAULT_QUEUE,
            interval_ms: DEFAULT_INTERVAL_MS,
            batch: DEFAULT_BATCH,
        }
    }
}

/// What the writer has done since it started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Records queued or being written now.
    pub depth: usize,
    /// Times a caller found the queue full and waited for room.
    pub full_waits: u64,
    /// Records committed.
    pub written: u64,
    /// Committed transactions (drains that wrote something).
    pub commits: u64,
    /// Transactions that failed and were retried.
    pub failed_attempts: u64,
    /// Actions and reconciles skipped after repeated failures (R2b).
    pub skipped: u64,
}

/// The writer of one `app.db` file.
pub struct Writer {
    queue: Mutex<Queue>,
    /// Turns queued or in flight per (scope, id, day), for the daily-limit check.
    pending: Mutex<HashMap<(&'static str, String, i64), u64>>,
    queued: Notify,
    room: Notify,
    queue_size: AtomicUsize,
    interval_ms: AtomicU64,
    batch: AtomicUsize,
    full_waits: AtomicU64,
    written: AtomicU64,
    commits: AtomicU64,
    failed_attempts: AtomicU64,
    /// Actions and reconciles skipped after `MAX_ATTEMPTS` failures.
    skipped: AtomicU64,
    stopping: AtomicBool,
    reconcile: Mutex<Option<Reconcile>>,
}

struct Queue {
    records: VecDeque<Record>,
    /// Records taken by the drain and not yet committed.
    in_flight: usize,
    /// False once stop began: new records are written directly.
    open: bool,
}

impl Writer {
    fn new(settings: Settings) -> Arc<Self> {
        let writer = Arc::new(Self {
            queue: Mutex::new(Queue {
                records: VecDeque::new(),
                in_flight: 0,
                open: true,
            }),
            pending: Mutex::new(HashMap::new()),
            queued: Notify::new(),
            room: Notify::new(),
            queue_size: AtomicUsize::new(DEFAULT_QUEUE),
            interval_ms: AtomicU64::new(DEFAULT_INTERVAL_MS),
            batch: AtomicUsize::new(DEFAULT_BATCH),
            full_waits: AtomicU64::new(0),
            written: AtomicU64::new(0),
            commits: AtomicU64::new(0),
            failed_attempts: AtomicU64::new(0),
            skipped: AtomicU64::new(0),
            stopping: AtomicBool::new(false),
            reconcile: Mutex::new(None),
        });
        writer.configure(settings);
        writer
    }

    /// Adopt live settings; out-of-range values are clamped (the runtime file validator
    /// refuses them before they get here).
    pub fn configure(&self, settings: Settings) {
        self.queue_size
            .store(settings.queue.clamp(16, 65_536), Ordering::Relaxed);
        self.interval_ms
            .store(settings.interval_ms.clamp(1, 1_000), Ordering::Relaxed);
        self.batch
            .store(settings.batch.clamp(1, 5_000), Ordering::Relaxed);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn pending_lock(&self) -> std::sync::MutexGuard<'_, HashMap<(&'static str, String, i64), u64>> {
        self.pending
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// Queue `record`, waiting for room while the queue is full. `Err` gives the record back
    /// when the writer is stopping, for the caller to write directly.
    pub async fn push(&self, record: Record) -> std::result::Result<(), Record> {
        let mut counted = false;
        loop {
            // Registered before the check, so a release of room in between is not missed.
            let room = self.room.notified();
            tokio::pin!(room);
            room.as_mut().enable();
            {
                let mut queue = self.lock();
                // Without a registered reconcile the caller reconciles itself.
                if !queue.open
                    || (matches!(record, Record::Reconcile) && self.reconcile_hook().is_none())
                {
                    return Err(record);
                }
                if queue.records.len() + queue.in_flight < self.queue_size.load(Ordering::Relaxed) {
                    let mut pending = self.pending_lock();
                    for key in record.counts() {
                        *pending.entry(key).or_insert(0) += 1;
                    }
                    drop(pending);
                    queue.records.push_back(record);
                    drop(queue);
                    self.queued.notify_one();
                    return Ok(());
                }
            }
            if !counted {
                counted = true;
                self.full_waits.fetch_add(1, Ordering::Relaxed);
                tracing::warn!("Shared-database writer queue full; the caller waits for room");
            }
            room.await;
        }
    }

    /// This writer's queued and in-flight turns for (scope, id, day).
    #[must_use]
    pub fn pending_turns(&self, scope: &str, id: &str, day: i64) -> u64 {
        self.pending_lock()
            .iter()
            .filter(|((s, i, d), _)| *s == scope && i == id && *d == day)
            .map(|(_, count)| *count)
            .sum()
    }

    /// The writer's counters now.
    #[must_use]
    pub fn stats(&self) -> Stats {
        let queue = self.lock();
        Stats {
            depth: queue.records.len() + queue.in_flight,
            full_waits: self.full_waits.load(Ordering::Relaxed),
            written: self.written.load(Ordering::Relaxed),
            commits: self.commits.load(Ordering::Relaxed),
            failed_attempts: self.failed_attempts.load(Ordering::Relaxed),
            skipped: self.skipped.load(Ordering::Relaxed),
        }
    }

    fn reconcile_hook(&self) -> Option<Reconcile> {
        self.reconcile
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// Apply `batch`: its statements in one transaction, then its actions in order, then one
    /// reconcile when any record asked for it. `done` keeps what already succeeded, so a retry
    /// repeats only the rest (actions and the reconcile are idempotent anyway).
    async fn apply(&self, pool: &SqlitePool, batch: &[Record], done: &mut Applied) -> Result<()> {
        if !done.statements {
            if batch.iter().any(Record::statement) {
                write(pool, batch).await?;
            }
            done.statements = true;
        }
        let actions: Vec<&Action> = batch
            .iter()
            .filter_map(|record| match record {
                Record::Action(_, action) => Some(action),
                _ => None,
            })
            .collect();
        while done.actions < actions.len() {
            match (actions[done.actions])().await {
                Ok(()) => {}
                // R2b: an action is not the writer's own statement and may fail for reasons of
                // its own; after `MAX_ATTEMPTS` failures in a row it is skipped (its caller
                // writes it again on a later visit), so later drains go on.
                Err(error) if done.failures + 1 < MAX_ATTEMPTS => {
                    done.failures += 1;
                    return Err(error);
                }
                Err(error) => {
                    let name = batch
                        .iter()
                        .filter_map(|record| match record {
                            Record::Action(name, _) => Some(*name),
                            _ => None,
                        })
                        .nth(done.actions)
                        .unwrap_or("action");
                    tracing::warn!(
                        action = name,
                        "Shared-database action skipped after {MAX_ATTEMPTS} failures: {error:#}"
                    );
                    self.skipped.fetch_add(1, Ordering::Relaxed);
                }
            }
            done.failures = 0;
            done.actions += 1;
        }
        if !done.reconciled
            && batch
                .iter()
                .any(|record| matches!(record, Record::Reconcile))
        {
            if let Some(reconcile) = self.reconcile_hook() {
                match reconcile().await {
                    Ok(()) => {
                        RECONCILED.fetch_add(1, Ordering::AcqRel);
                    }
                    // The reconcile opens account databases (slot waits, other files): not
                    // app.db's failure domain, so it is skipped like an action. The next
                    // finished run, admission or account visit reconciles again (it covers
                    // every changed account).
                    Err(error) if done.failures + 1 < MAX_ATTEMPTS => {
                        done.failures += 1;
                        return Err(error);
                    }
                    Err(error) => {
                        tracing::warn!("Shared-database reconcile skipped after {MAX_ATTEMPTS} failures: {error:#}");
                        self.skipped.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            done.failures = 0;
            done.reconciled = true;
        }
        Ok(())
    }

    /// Take the next batch (in queue order), or `None` when nothing is queued.
    fn take(&self) -> Option<Vec<Record>> {
        let mut queue = self.lock();
        if queue.records.is_empty() {
            return None;
        }
        let count = queue.records.len().min(self.batch.load(Ordering::Relaxed));
        let batch: Vec<Record> = queue.records.drain(..count).collect();
        queue.in_flight += batch.len();
        Some(batch)
    }

    /// A batch was committed (or given up at stop): its turns are no longer pending.
    fn settle(&self, batch: &[Record], committed: bool) {
        {
            let mut pending = self.pending_lock();
            for key in batch.iter().flat_map(Record::counts) {
                if let Some(count) = pending.get_mut(&key) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        pending.remove(&key);
                    }
                }
            }
        }
        self.lock().in_flight -= batch.len();
        if committed {
            self.written
                .fetch_add(u64::try_from(batch.len()).unwrap_or(0), Ordering::Relaxed);
            self.commits.fetch_add(1, Ordering::Relaxed);
        }
        self.room.notify_waiters();
    }

    /// The drain loop: one transaction per batch, at most one batch per interval; a failed
    /// transaction is retried whole. Ends once stopping and the queue is empty, or at
    /// `deadline` while stopping (what is left is lost, as in a crash, and logged).
    async fn run(
        self: Arc<Self>,
        pool: SqlitePool,
        stop: Arc<Notify>,
        deadline: Arc<Mutex<Option<tokio::time::Instant>>>,
    ) {
        let past_deadline = || {
            deadline
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .is_some_and(|at| tokio::time::Instant::now() >= at)
        };
        loop {
            let Some(batch) = self.take() else {
                if self.stopping.load(Ordering::Acquire) {
                    break;
                }
                tokio::select! {
                    () = self.queued.notified() => {}
                    () = stop.notified() => {}
                }
                continue;
            };
            let mut backoff = Duration::from_millis(self.interval_ms.load(Ordering::Relaxed));
            let mut done = Applied::default();
            loop {
                match self.apply(&pool, &batch, &mut done).await {
                    Ok(()) => {
                        self.settle(&batch, true);
                        break;
                    }
                    Err(error) => {
                        self.failed_attempts.fetch_add(1, Ordering::Relaxed);
                        if self.stopping.load(Ordering::Acquire) && past_deadline() {
                            tracing::error!(
                                lost = batch.len(),
                                "Shared-database writes lost at stop: {error:#}"
                            );
                            self.settle(&batch, false);
                            break;
                        }
                        tracing::warn!("Shared-database write retried: {error:#}");
                        tokio::time::sleep(backoff).await;
                        backoff = (backoff * 2).min(MAX_BACKOFF);
                    }
                }
            }
            if self.stopping.load(Ordering::Acquire) {
                if past_deadline() {
                    let left: Vec<Record> = {
                        let mut queue = self.lock();
                        let left: Vec<Record> = queue.records.drain(..).collect();
                        queue.in_flight += left.len();
                        left
                    };
                    if !left.is_empty() {
                        tracing::error!(lost = left.len(), "Shared-database writes lost at stop");
                        self.settle(&left, false);
                    }
                    break;
                }
                // Stopping: drain without the interval.
                continue;
            }
            tokio::select! {
                () = tokio::time::sleep(Duration::from_millis(self.interval_ms.load(Ordering::Relaxed))) => {}
                () = stop.notified() => {}
            }
        }
    }
}

/// What of a batch has been applied (see `Writer::apply`).
#[derive(Default)]
struct Applied {
    statements: bool,
    actions: usize,
    reconciled: bool,
    /// Failures in a row of the current action or of the reconcile.
    failures: u32,
}

/// R2b: attempts of one action or of a drain's reconcile before it is skipped. The batch's
/// statements are retried without limit instead: they are the writer's own upserts on tables
/// it created, with bound values clamped to their column types, so their only failures are
/// `app.db`'s own (locked, full, unreadable), the same failure domain as every other write the
/// loop makes; skipping them would lose usage counts while the database is the problem.
const MAX_ATTEMPTS: u32 = 5;

/// Write `batch`'s statements in one transaction, in order (other records are skipped).
async fn write(pool: &SqlitePool, batch: &[Record]) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    for record in batch {
        match record {
            Record::Turn {
                requester,
                agent,
                day,
                turn,
                flush,
                at,
            } => {
                usage_ledger::turn_in(&mut tx, requester, agent.as_deref(), *day, *turn).await?;
                if let Some((run, party, totals)) = flush {
                    usage_ledger::flush_in(&mut tx, run, Some(party), *totals, *at).await?;
                }
            }
            Record::Flush {
                run,
                party,
                totals,
                at,
            } => {
                usage_ledger::flush_in(&mut tx, run, party.as_ref(), *totals, *at).await?;
            }
            Record::ShareFlush { run, share, at } => {
                usage_ledger::flush_share_in(&mut tx, run, share, *at).await?;
            }
            Record::Reconcile | Record::Action(..) => {}
        }
    }
    tx.commit().await?;
    Ok(())
}

/// The writers of this process, by `app.db` file.
static WRITERS: std::sync::LazyLock<Mutex<HashMap<PathBuf, Arc<Writer>>>> =
    std::sync::LazyLock::new(Default::default);

/// The database file `pool` writes, or `None` for an in-memory database (never given a
/// writer: such pools are not shared between processes, and tests use many of them).
fn file_of(pool: &SqlitePool) -> Option<PathBuf> {
    let path = pool.connect_options().get_filename().to_path_buf();
    let text = path.to_string_lossy();
    (!text.is_empty() && !text.contains(":memory:") && !text.starts_with("file:")).then_some(path)
}

/// The running writer of `pool`'s file in this process, if any.
#[must_use]
pub fn of(pool: &SqlitePool) -> Option<Arc<Writer>> {
    let file = file_of(pool)?;
    WRITERS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&file)
        .cloned()
}

/// This process's queued, not yet committed turns for (scope, id, day) on `pool`'s file.
#[must_use]
pub fn pending(pool: &SqlitePool, scope: &str, id: &str, day: i64) -> u64 {
    of(pool).map_or(0, |writer| writer.pending_turns(scope, id, day))
}

/// Queue `record` for `pool`'s file, or give it back when no writer runs (or it is stopping)
/// so the caller writes it directly.
pub async fn submit(pool: &SqlitePool, record: Record) -> std::result::Result<(), Record> {
    match of(pool) {
        Some(writer) => writer.push(record).await,
        None => Err(record),
    }
}

/// A started writer; [`Started::stop`] drains it.
pub struct Started {
    file: PathBuf,
    writer: Arc<Writer>,
    stop: Arc<Notify>,
    deadline: Arc<Mutex<Option<tokio::time::Instant>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Started {
    /// Register the process's requester-slot reconcile; from then on [`Record::Reconcile`] is
    /// queued instead of being run by the caller.
    pub fn set_reconcile(&self, reconcile: Reconcile) {
        *self
            .writer
            .reconcile
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(reconcile);
    }

    /// The writer, for live settings and counters.
    #[must_use]
    pub fn writer(&self) -> &Arc<Writer> {
        &self.writer
    }

    /// Close the intake (later records are written directly), drain what is queued until
    /// `within` passes, and stop. Returns the counters at the end.
    pub async fn stop(self, within: Duration) -> Stats {
        {
            let mut queue = self.writer.lock();
            queue.open = false;
        }
        // Callers waiting for room write directly from now on.
        self.writer.room.notify_waiters();
        *self
            .deadline
            .lock()
            .unwrap_or_else(|error| error.into_inner()) =
            Some(tokio::time::Instant::now() + within);
        self.writer.stopping.store(true, Ordering::Release);
        self.stop.notify_one();
        // The drain gives up by itself at the deadline; the extra second covers a write that
        // is in progress when it passes.
        let mut task = self.task;
        if tokio::time::timeout(within + Duration::from_secs(1), &mut task)
            .await
            .is_err()
        {
            task.abort();
        }
        let mut writers = WRITERS.lock().unwrap_or_else(|error| error.into_inner());
        if writers
            .get(&self.file)
            .is_some_and(|current| Arc::ptr_eq(current, &self.writer))
        {
            writers.remove(&self.file);
        }
        drop(writers);
        self.writer.stats()
    }
}

/// Start the writer of `pool`'s file in this process, on its own single connection. `None`
/// for an in-memory database or when one already runs for that file.
#[must_use]
pub fn start(pool: &SqlitePool, settings: Settings) -> Option<Started> {
    let file = file_of(pool)?;
    let mut writers = WRITERS.lock().unwrap_or_else(|error| error.into_inner());
    if writers.contains_key(&file) {
        return None;
    }
    // The same file and pragmas (busy timeout, journal, synchronous) as the shared pool.
    let own = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .min_connections(0)
        .connect_lazy_with((*pool.connect_options()).clone());
    let writer = Writer::new(settings);
    let stop = Arc::new(Notify::new());
    let deadline = Arc::new(Mutex::new(None));
    let task = tokio::spawn(writer.clone().run(own, stop.clone(), deadline.clone()));
    writers.insert(file.clone(), writer.clone());
    Some(Started {
        file,
        writer,
        stop,
        deadline,
        task,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage_ledger::{used, REQUESTER};

    async fn pool(dir: &tempfile::TempDir) -> SqlitePool {
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(dir.path().join("app.db"))
            .create_if_missing(true)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_millis(100));
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await
            .unwrap();
        usage_ledger::schema(&pool).await.unwrap();
        webagent_access::billing_link::schema(&pool, &pool)
            .await
            .unwrap();
        pool
    }

    fn turn(requester: &str, agent: Option<&str>, day: i64) -> Record {
        Record::Turn {
            requester: requester.to_owned(),
            agent: agent.map(str::to_owned),
            day,
            turn: Turn {
                input_tokens: 10,
                output_tokens: 2,
                cost_micros: 0,
                paid: false,
            },
            flush: None,
            at: day * 86_400,
        }
    }

    async fn settled(writer: &Writer) {
        while writer.stats().depth > 0 {
            tokio::task::yield_now().await;
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    /// Queued turns are counted the moment they are queued, and stay counted until their
    /// transaction commits; afterwards the stored rows count them, once.
    #[tokio::test]
    async fn queued_turns_count_until_written_and_are_written_once() {
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(&dir).await;
        let started = start(&pool, Settings::default()).unwrap();
        assert!(
            start(&pool, Settings::default()).is_none(),
            "one writer per file"
        );
        for _ in 0..3 {
            submit(&pool, turn("u1", Some("a1"), 300)).await.unwrap();
        }
        let stored = used(&pool, REQUESTER, "u1", 300).await.unwrap();
        let queued = pending(&pool, REQUESTER, "u1", 300);
        assert_eq!(
            stored + queued,
            3,
            "every turn is counted, stored or queued"
        );
        settled(started.writer()).await;
        assert_eq!(used(&pool, REQUESTER, "u1", 300).await.unwrap(), 3);
        assert_eq!(
            used(&pool, usage_ledger::AGENT, "a1", 300).await.unwrap(),
            3
        );
        assert_eq!(pending(&pool, REQUESTER, "u1", 300), 0);
        let stats = started.stop(STOP_DEADLINE).await;
        assert_eq!(stats.written, 3);
        // Stopped: records go back to the caller to write directly.
        assert!(submit(&pool, turn("u1", None, 300)).await.is_err());
    }

    /// A queued call the payer is charged for never counts for the requester's day.
    #[tokio::test]
    async fn queued_paid_turns_leave_the_requesters_day_alone() {
        let mut record = turn("u1", Some("a1"), 300);
        if let Record::Turn { turn, .. } = &mut record {
            turn.paid = true;
        }
        let agent = (usage_ledger::AGENT, "a1".to_owned(), 300);
        assert_eq!(record.counts(), [agent]);
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(&dir).await;
        let started = start(&pool, Settings::default()).unwrap();
        for _ in 0..3 {
            submit(&pool, record.clone()).await.unwrap();
        }
        assert_eq!(pending(&pool, REQUESTER, "u1", 300), 0);
        settled(started.writer()).await;
        assert_eq!(used(&pool, REQUESTER, "u1", 300).await.unwrap(), 0);
        let agent = used(&pool, usage_ledger::AGENT, "a1", 300).await.unwrap();
        assert_eq!(agent, 3);
        started.stop(STOP_DEADLINE).await;
    }

    /// `app.db` locked by another writer for longer than the busy timeout: callers keep
    /// queuing without waiting, and everything is written once the lock goes, exactly once.
    #[tokio::test]
    async fn a_locked_database_delays_writes_without_stopping_callers() {
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(&dir).await;
        let started = start(&pool, Settings::default()).unwrap();
        // Another process's long write: holds the single writer place.
        let mut blocker = pool.acquire().await.unwrap();
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *blocker)
            .await
            .unwrap();
        for _ in 0..20 {
            // Each push returns at once: the queue has room.
            tokio::time::timeout(Duration::from_secs(5), submit(&pool, turn("u2", None, 7)))
                .await
                .expect("a queued write does not wait for the database")
                .unwrap();
        }
        // The writer has tried and failed at least once while the lock is held.
        while started.writer().stats().failed_attempts == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(used(&pool, REQUESTER, "u2", 7).await.unwrap(), 0);
        assert_eq!(pending(&pool, REQUESTER, "u2", 7), 20);
        sqlx::query("ROLLBACK")
            .execute(&mut *blocker)
            .await
            .unwrap();
        drop(blocker);
        settled(started.writer()).await;
        assert_eq!(used(&pool, REQUESTER, "u2", 7).await.unwrap(), 20);
        assert_eq!(pending(&pool, REQUESTER, "u2", 7), 0);
        started.stop(STOP_DEADLINE).await;
    }

    /// A full queue makes the caller wait for room (counted) and never drops a record.
    #[tokio::test]
    async fn a_full_queue_waits_and_drops_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(&dir).await;
        let started = start(
            &pool,
            Settings {
                queue: 16,
                interval_ms: 1,
                batch: 4,
            },
        )
        .unwrap();
        let mut blocker = pool.acquire().await.unwrap();
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *blocker)
            .await
            .unwrap();
        for _ in 0..16 {
            submit(&pool, turn("u3", None, 9)).await.unwrap();
        }
        let more = {
            let pool = pool.clone();
            tokio::spawn(async move { submit(&pool, turn("u3", None, 9)).await })
        };
        while started.writer().stats().full_waits == 0 {
            tokio::task::yield_now().await;
        }
        assert!(!more.is_finished(), "the seventeenth waits for room");
        sqlx::query("ROLLBACK")
            .execute(&mut *blocker)
            .await
            .unwrap();
        drop(blocker);
        more.await.unwrap().unwrap();
        settled(started.writer()).await;
        assert_eq!(used(&pool, REQUESTER, "u3", 9).await.unwrap(), 17);
        let stats = started.stop(STOP_DEADLINE).await;
        assert_eq!(stats.full_waits, 1);
    }

    /// A run's end-of-run flush is queued after its turns and written after them: the feed
    /// holds the final totals, never a later turn's smaller ones.
    #[tokio::test]
    async fn the_end_of_run_flush_follows_its_turns() {
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(&dir).await;
        let started = start(&pool, Settings::default()).unwrap();
        let party = RunParty {
            owner: "o".into(),
            agent: "a".into(),
            requester: "u".into(),
            model: "m".into(),
            catalog: true,
        };
        let totals = |input| RunTotals {
            input_tokens: input,
            calls: input / 10,
            ..RunTotals::default()
        };
        let day = 30_000;
        let mut first = turn("u", Some("a"), day);
        if let Record::Turn { flush, .. } = &mut first {
            *flush = Some(("r1".into(), party.clone(), totals(10)));
        }
        submit(&pool, first).await.unwrap();
        submit(&pool, turn("u", Some("a"), day)).await.unwrap();
        submit(
            &pool,
            Record::Flush {
                run: "r1".into(),
                party: None,
                totals: totals(20),
                at: day * 86_400,
            },
        )
        .await
        .unwrap();
        started.stop(STOP_DEADLINE).await;
        let (input, calls): (i64, i64) = sqlx::query_as(
            "SELECT SUM(input_tokens),SUM(calls) FROM usage_agent WHERE agent_id='a' AND period='day'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!((input, calls), (20, 2));
        let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM usage_turns")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(rows, 2, "one feed row per flush, in order");
    }

    /// Stop drains everything queued before it returns.
    #[tokio::test]
    async fn stop_drains_the_queue() {
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(&dir).await;
        let started = start(
            &pool,
            Settings {
                queue: 4_096,
                interval_ms: 1_000,
                batch: 7,
            },
        )
        .unwrap();
        for _ in 0..50 {
            submit(&pool, turn("u4", None, 3)).await.unwrap();
        }
        let stats = started.stop(STOP_DEADLINE).await;
        assert_eq!(stats.depth, 0);
        assert_eq!(stats.written, 50);
        assert_eq!(used(&pool, REQUESTER, "u4", 3).await.unwrap(), 50);
    }

    /// A crash with records queued: their turns are missing (an under-count), and the run's
    /// next flush writes the feed's whole difference from the run's own totals.
    #[tokio::test]
    async fn after_a_crash_the_next_flush_completes_the_feed() {
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(&dir).await;
        let party = RunParty {
            owner: "o".into(),
            agent: "a".into(),
            requester: "u".into(),
            model: "m".into(),
            catalog: true,
        };
        let day = 30_001;
        // First call flushed (written directly: no writer yet), mark at 10 tokens.
        let mut tx = pool.begin().await.unwrap();
        usage_ledger::flush_in(
            &mut tx,
            "r2",
            Some(&party),
            RunTotals {
                input_tokens: 10,
                calls: 1,
                ..RunTotals::default()
            },
            day * 86_400,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        // The process dies with a flush to 30 tokens queued: simulated by a writer that never
        // drains (its task is aborted before it runs).
        let crashed = start(&pool, Settings::default()).unwrap();
        crashed.task.abort();
        let mut queued = turn("u", Some("a"), day);
        if let Record::Turn { flush, .. } = &mut queued {
            *flush = Some((
                "r2".into(),
                party.clone(),
                RunTotals {
                    input_tokens: 30,
                    calls: 3,
                    ..RunTotals::default()
                },
            ));
        }
        crashed.writer.push(queued).await.unwrap();
        WRITERS.lock().unwrap().remove(&crashed.file);
        // After the restart the run ends at 40 tokens; its flush adds 30, the whole rest.
        let mut tx = pool.begin().await.unwrap();
        usage_ledger::flush_in(
            &mut tx,
            "r2",
            None,
            RunTotals {
                input_tokens: 40,
                calls: 4,
                ..RunTotals::default()
            },
            day * 86_400,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let input: i64 = sqlx::query_scalar(
            "SELECT SUM(input_tokens) FROM usage_agent WHERE agent_id='a' AND period='day'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(input, 40, "the feed holds the run's whole usage");
        assert_eq!(
            used(&pool, REQUESTER, "u", day).await.unwrap(),
            0,
            "the lost turn is an under-count"
        );
    }

    /// The daily limit counts queued, unwritten turns: with the database locked so nothing is
    /// written, a cap of 5 refuses after 5 queued turns and allows after 4.
    #[tokio::test]
    async fn queued_turns_count_against_the_daily_limit() {
        use webagent_access::run_limits::daily_refusal;
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(&dir).await;
        let started = start(&pool, Settings::default()).unwrap();
        let mut blocker = pool.acquire().await.unwrap();
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *blocker)
            .await
            .unwrap();
        for _ in 0..4 {
            submit(&pool, turn("u5", Some("a5"), 11)).await.unwrap();
        }
        let mine = usage_ledger::counted(&pool, REQUESTER, "u5", 11)
            .await
            .unwrap();
        assert_eq!(mine, 4);
        assert_eq!(
            used(&pool, REQUESTER, "u5", 11).await.unwrap(),
            0,
            "nothing written yet"
        );
        assert!(
            daily_refusal(mine, Some(5), "your account level").is_none(),
            "one below the cap is allowed"
        );
        submit(&pool, turn("u5", Some("a5"), 11)).await.unwrap();
        let mine = usage_ledger::counted(&pool, REQUESTER, "u5", 11)
            .await
            .unwrap();
        let agent = usage_ledger::counted(&pool, usage_ledger::AGENT, "a5", 11)
            .await
            .unwrap();
        assert!(
            daily_refusal(mine, Some(5), "your account level").is_some(),
            "at the cap is refused"
        );
        assert!(daily_refusal(agent, Some(5), "this agent").is_some());
        // Another day and another account are not affected.
        assert_eq!(
            usage_ledger::counted(&pool, REQUESTER, "u5", 12)
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            usage_ledger::counted(&pool, REQUESTER, "u6", 11)
                .await
                .unwrap(),
            0
        );
        sqlx::query("ROLLBACK")
            .execute(&mut *blocker)
            .await
            .unwrap();
        drop(blocker);
        settled(started.writer()).await;
        // Written: the same count, now from the stored rows only.
        assert_eq!(
            usage_ledger::counted(&pool, REQUESTER, "u5", 11)
                .await
                .unwrap(),
            5
        );
        assert_eq!(used(&pool, REQUESTER, "u5", 11).await.unwrap(), 5);
        started.stop(STOP_DEADLINE).await;
    }

    /// R2: a finished run's reconcile is refused without a registered reconcile (the caller
    /// runs it itself), queued with one; several in one drain run one reconcile, after the
    /// batch's statements have committed, and the process's reconcile count moves after it.
    #[tokio::test]
    async fn queued_reconciles_run_once_after_the_batch_statements() {
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(&dir).await;
        let started = start(
            &pool,
            Settings {
                queue: 4_096,
                interval_ms: 1_000,
                batch: 500,
            },
        )
        .unwrap();
        assert!(
            submit(&pool, Record::Reconcile).await.is_err(),
            "no registered reconcile: the caller reconciles"
        );
        let calls = Arc::new(AtomicU64::new(0));
        let seen = Arc::new(AtomicU64::new(u64::MAX));
        {
            let (calls, seen, pool) = (calls.clone(), seen.clone(), pool.clone());
            started.set_reconcile(action(move || {
                let (calls, seen, pool) = (calls.clone(), seen.clone(), pool.clone());
                async move {
                    calls.fetch_add(1, Ordering::AcqRel);
                    // The turns queued before the reconcile are already stored.
                    seen.store(used(&pool, REQUESTER, "u7", 40).await?, Ordering::Release);
                    Ok(())
                }
            }));
        }
        let before = reconciled();
        // The writer drains at most once a second here: all of these go in one batch.
        for _ in 0..3 {
            submit(&pool, turn("u7", None, 40)).await.unwrap();
            submit(&pool, Record::Reconcile).await.unwrap();
        }
        settled(started.writer()).await;
        assert_eq!(
            calls.load(Ordering::Acquire),
            1,
            "one reconcile for the drain"
        );
        assert_eq!(
            seen.load(Ordering::Acquire),
            3,
            "after the batch's statements"
        );
        assert!(
            reconciled() > before,
            "claims refused for a full requester try again"
        );
        started.stop(STOP_DEADLINE).await;
    }

    /// R2: a failing action is retried until it succeeds, in order after the batch's
    /// statements, which are not written twice.
    #[tokio::test]
    async fn a_failing_action_is_retried_without_writing_the_statements_twice() {
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(&dir).await;
        let started = start(
            &pool,
            Settings {
                queue: 4_096,
                interval_ms: 10,
                batch: 500,
            },
        )
        .unwrap();
        let attempts = Arc::new(AtomicU64::new(0));
        let failing = {
            let attempts = attempts.clone();
            action(move || {
                let attempts = attempts.clone();
                async move {
                    if attempts.fetch_add(1, Ordering::AcqRel) < 2 {
                        anyhow::bail!("due row write failed");
                    }
                    Ok(())
                }
            })
        };
        submit(&pool, turn("u8", None, 41)).await.unwrap();
        submit(&pool, Record::Action("approval_expiry", failing))
            .await
            .unwrap();
        settled(started.writer()).await;
        assert_eq!(
            attempts.load(Ordering::Acquire),
            3,
            "two failures, then done"
        );
        assert_eq!(
            used(&pool, REQUESTER, "u8", 41).await.unwrap(),
            1,
            "the turn is written once"
        );
        assert!(started.writer().stats().failed_attempts >= 2);
        started.stop(STOP_DEADLINE).await;
    }

    /// R2b: an action that always fails is skipped after `MAX_ATTEMPTS` attempts; the drain and
    /// the later ones go on (their turns are written, a later action runs).
    #[tokio::test]
    async fn a_permanently_failing_action_does_not_stop_later_drains() {
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(&dir).await;
        let started = start(
            &pool,
            Settings {
                queue: 4_096,
                interval_ms: 1,
                batch: 500,
            },
        )
        .unwrap();
        let attempts = Arc::new(AtomicU64::new(0));
        let broken = {
            let attempts = attempts.clone();
            action(move || {
                let attempts = attempts.clone();
                async move {
                    attempts.fetch_add(1, Ordering::AcqRel);
                    anyhow::bail!("this due row can never be written")
                }
            })
        };
        let later = Arc::new(AtomicU64::new(0));
        let fine = {
            let later = later.clone();
            action(move || {
                let later = later.clone();
                async move {
                    later.fetch_add(1, Ordering::AcqRel);
                    Ok(())
                }
            })
        };
        submit(&pool, Record::Action("approval_expiry", broken))
            .await
            .unwrap();
        submit(&pool, turn("u9", None, 42)).await.unwrap();
        settled(started.writer()).await;
        submit(&pool, turn("u9", None, 42)).await.unwrap();
        submit(&pool, Record::Action("approval_expiry", fine))
            .await
            .unwrap();
        settled(started.writer()).await;
        assert_eq!(attempts.load(Ordering::Acquire), u64::from(MAX_ATTEMPTS));
        assert_eq!(later.load(Ordering::Acquire), 1, "a later action ran");
        assert_eq!(
            used(&pool, REQUESTER, "u9", 42).await.unwrap(),
            2,
            "both drains wrote"
        );
        let stats = started.stop(STOP_DEADLINE).await;
        assert_eq!(stats.skipped, 1);
    }
}
