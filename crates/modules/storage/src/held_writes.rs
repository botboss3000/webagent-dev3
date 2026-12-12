//! Finds database transactions held open too long (docs/improvements/notice-delivery-stall.md:
//! a write transaction left open on an account database blocked every other writer for hours).
//! Every connection [`crate::pool::connect_pool`] opens notes, through SQLite's statement trace,
//! when a transaction begins and the statements it runs. A check every 30 s logs each
//! transaction open for 60 s or more, once, with its database and those statements; a
//! connection returned to its pool while still inside a transaction (no code can end it any
//! more) is logged and closed, which rolls the transaction back. Statement texts are the SQL
//! with `?` placeholders as the code wrote it, never bound values.
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, Once, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SQLITE_TRACE_STMT: c_uint = 0x01;
const SQLITE_TRACE_CLOSE: c_uint = 0x08;
/// A transaction open this long is logged.
const HELD_LIMIT: Duration = Duration::from_secs(60);
/// How often open transactions are checked.
const CHECK_EVERY: Duration = Duration::from_secs(30);
/// Statements kept per transaction: the first half and the latest half of this many.
const KEPT: usize = 8;
/// Bytes kept of each statement's text.
const TEXT_LIMIT: usize = 200;

type TraceCallback = unsafe extern "C" fn(c_uint, *mut c_void, *mut c_void, *mut c_void) -> c_int;

extern "C" {
    // The bundled SQLite that sqlx links (`libsqlite3-sys`), as in `statement_trace`.
    fn sqlite3_trace_v2(
        db: *mut c_void,
        mask: c_uint,
        callback: Option<TraceCallback>,
        context: *mut c_void,
    ) -> c_int;
    fn sqlite3_get_autocommit(db: *mut c_void) -> c_int;
}

/// One connection's open transaction, as its statement trace saw it.
struct Watch {
    database: String,
    /// When the open transaction began (Unix ms); 0 while none is open.
    since: AtomicU64,
    /// The `since` already logged, so each held transaction is logged once.
    reported: AtomicU64,
    /// Statements the open transaction ran, counted and kept (see [`KEPT`]).
    statements: Mutex<(u64, Vec<String>)>,
}

/// One transaction open at least the limit, as [`held`] reports it.
#[derive(Debug)]
pub struct Held {
    pub database: String,
    pub open_ms: u64,
    pub statements: u64,
    pub kept: Vec<String>,
}

/// The watches of this process's open connections, by SQLite handle address.
static WATCHES: LazyLock<Mutex<HashMap<usize, Arc<Watch>>>> = LazyLock::new(Default::default);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

fn starts_with_word(text: &[u8], word: &[u8]) -> bool {
    text.len() >= word.len() && text[..word.len()].eq_ignore_ascii_case(word)
}

impl Watch {
    fn note(&self, text: &[u8]) {
        let text = text.trim_ascii_start();
        // Statements a trigger runs are reported as `--` comments.
        if text.starts_with(b"--") {
            return;
        }
        if starts_with_word(text, b"BEGIN") {
            *lock(&self.statements) = (0, Vec::new());
            self.since.store(now_ms().max(1), Ordering::Release);
        } else if starts_with_word(text, b"COMMIT")
            || starts_with_word(text, b"END")
            || (starts_with_word(text, b"ROLLBACK") && !starts_with_word(text, b"ROLLBACK TO"))
        {
            self.since.store(0, Ordering::Release);
            *lock(&self.statements) = (0, Vec::new());
            return;
        }
        if self.since.load(Ordering::Acquire) == 0 {
            return;
        }
        let mut statements = lock(&self.statements);
        statements.0 += 1;
        if statements.1.len() == KEPT {
            statements.1.remove(KEPT / 2);
        }
        let cut = &text[..text.len().min(TEXT_LIMIT)];
        statements.1.push(String::from_utf8_lossy(cut).into_owned());
    }

    fn held(&self, limit: Duration, now: u64) -> Option<Held> {
        let since = self.since.load(Ordering::Acquire);
        if since == 0 || now.saturating_sub(since) < limit.as_millis() as u64 {
            return None;
        }
        let (statements, kept) = lock(&self.statements).clone();
        Some(Held {
            database: self.database.clone(),
            open_ms: now.saturating_sub(since),
            statements,
            kept,
        })
    }
}

unsafe extern "C" fn on_trace(
    kind: c_uint,
    context: *mut c_void,
    handle: *mut c_void,
    sql: *mut c_void,
) -> c_int {
    if kind == SQLITE_TRACE_CLOSE {
        lock(&WATCHES).remove(&(handle as usize));
        // SAFETY: `context` is the `Arc` that `attach` gave up for this connection; SQLite
        // reports the close once and calls this callback no more for the connection.
        drop(unsafe { Arc::from_raw(context.cast::<Watch>().cast_const()) });
        return 0;
    }
    if sql.is_null() {
        return 0;
    }
    // SAFETY: for `SQLITE_TRACE_STMT` SQLite passes the statement's text (or a `--` trigger
    // comment) as a NUL-terminated string valid for the duration of this call.
    let text = unsafe { CStr::from_ptr(sql.cast::<c_char>()) }.to_bytes();
    // SAFETY: `context` stays alive until the close reported above.
    unsafe { &*context.cast::<Watch>() }.note(text);
    0
}

/// Watch `connection` of `database` (a short name for logs) from now on. A failure is logged and
/// leaves the connection unwatched: it never stops a database opening.
pub(crate) async fn attach(connection: &mut sqlx::SqliteConnection, database: &str) {
    static CHECKS: Once = Once::new();
    CHECKS.call_once(|| {
        let started = std::thread::Builder::new()
            .name("held-writes".into())
            .spawn(|| loop {
                std::thread::sleep(CHECK_EVERY);
                for held in held(HELD_LIMIT) {
                    tracing::error!(database = %held.database, open_ms = held.open_ms,
                        statements = held.statements, kept = %held.kept.join(" | "),
                        "Database transaction held open too long");
                }
            });
        if let Err(error) = started {
            tracing::error!(%error, "Held transaction check could not start");
        }
    });
    let mut handle = match connection.lock_handle().await {
        Ok(handle) => handle,
        Err(error) => {
            tracing::error!(%error, database, "Database connection left unwatched");
            return;
        }
    };
    let db = handle.as_raw_handle().as_ptr().cast::<c_void>();
    let watch = Arc::new(Watch {
        database: database.to_owned(),
        since: AtomicU64::new(0),
        reported: AtomicU64::new(0),
        statements: Mutex::default(),
    });
    let context = Arc::into_raw(Arc::clone(&watch))
        .cast_mut()
        .cast::<c_void>();
    // SAFETY: `db` is this connection's open handle, locked for the call. The callback reads
    // `context`, an `Arc` kept alive until SQLite reports this connection's close.
    let code = unsafe {
        sqlite3_trace_v2(
            db,
            SQLITE_TRACE_STMT | SQLITE_TRACE_CLOSE,
            Some(on_trace),
            context,
        )
    };
    if code != 0 {
        // SAFETY: SQLite refused the callback, so `context` was never handed over.
        drop(unsafe { Arc::from_raw(context.cast::<Watch>().cast_const()) });
        tracing::error!(code, database, "Database connection left unwatched");
        return;
    }
    lock(&WATCHES).insert(db as usize, watch);
}

/// Whether `connection`, being returned to its pool, may be kept: one still inside a
/// transaction is logged and must be closed (closing rolls the transaction back). A transaction
/// the code dropped has its rollback queued before this check runs, so only a transaction no
/// code can end any more is caught.
pub(crate) async fn may_keep(connection: &mut sqlx::SqliteConnection) -> sqlx::Result<bool> {
    let mut handle = connection.lock_handle().await?;
    let db = handle.as_raw_handle().as_ptr().cast::<c_void>();
    // SAFETY: `db` is this connection's open handle, locked for the call.
    if unsafe { sqlite3_get_autocommit(db) } != 0 {
        return Ok(true);
    }
    let watch = lock(&WATCHES).get(&(db as usize)).cloned();
    let held = watch.and_then(|watch| watch.held(Duration::ZERO, now_ms()));
    let (database, open_ms, statements, kept) = held.map_or_else(
        || (String::new(), 0, 0, String::new()),
        |held| {
            (
                held.database,
                held.open_ms,
                held.statements,
                held.kept.join(" | "),
            )
        },
    );
    tracing::error!(%database, open_ms, statements, %kept,
        "Database connection returned to its pool inside a transaction; closing it to roll back");
    Ok(false)
}

/// The transactions of this process open at least `limit`, each reported once.
pub fn held(limit: Duration) -> Vec<Held> {
    let now = now_ms();
    let watches: Vec<Arc<Watch>> = lock(&WATCHES).values().cloned().collect();
    watches
        .into_iter()
        .filter_map(|watch| {
            let held = watch.held(limit, now)?;
            let since = watch.since.load(Ordering::Acquire);
            (watch.reported.swap(since, Ordering::AcqRel) != since).then_some(held)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pool of one account database named `profile`, with one table.
    async fn pool(root: &tempfile::TempDir, profile: &str) -> (sqlx::SqlitePool, String) {
        let path = root
            .path()
            .join(format!("user_data/{profile}/{profile}.db"));
        let pool = crate::pool::connect_pool(&path, false, false)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE t(x)")
            .execute(&pool)
            .await
            .unwrap();
        (pool, format!("user_data/{profile}/{profile}.db"))
    }

    /// The pool returns connections in a background task; wait until it holds none in use.
    async fn settled(pool: &sqlx::SqlitePool) {
        for _ in 0..200 {
            if pool.num_idle() as u32 == pool.size() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("connections were not returned to the pool");
    }

    #[tokio::test]
    async fn a_connection_returned_inside_a_transaction_is_closed_and_rolled_back() {
        let root = tempfile::tempdir().unwrap();
        let (pool, _) = pool(&root, "leak").await;
        let mut connection = pool.acquire().await.unwrap();
        // Begun outside sqlx's own transaction, so nothing would ever end it.
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await
            .unwrap();
        sqlx::query("INSERT INTO t VALUES(1)")
            .execute(&mut *connection)
            .await
            .unwrap();
        drop(connection);
        settled(&pool).await;
        // The write lock is free again and the unfinished insert was rolled back.
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        sqlx::query("INSERT INTO t VALUES(2)")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let rows: Vec<i64> = sqlx::query_scalar("SELECT x FROM t")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(rows, [2]);
    }

    #[tokio::test]
    async fn a_dropped_transaction_rolls_back_and_keeps_its_connection() {
        let root = tempfile::tempdir().unwrap();
        let (pool, _) = pool(&root, "dropped").await;
        settled(&pool).await;
        let before = pool.size();
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("INSERT INTO t VALUES(1)")
            .execute(&mut *tx)
            .await
            .unwrap();
        drop(tx);
        settled(&pool).await;
        assert_eq!(
            pool.size(),
            before,
            "an ordinary rollback keeps the connection"
        );
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM t")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn an_open_transaction_is_reported_once_with_its_statements() {
        let root = tempfile::tempdir().unwrap();
        let (pool, database) = pool(&root, "held").await;
        let mine = |held: Vec<Held>| held.into_iter().find(|held| held.database == database);
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        sqlx::query("INSERT INTO t VALUES(?)")
            .bind(7)
            .execute(&mut *tx)
            .await
            .unwrap();
        let report = mine(held(Duration::ZERO)).expect("the open transaction is reported");
        assert_eq!(report.statements, 2);
        assert_eq!(report.kept, ["BEGIN IMMEDIATE", "INSERT INTO t VALUES(?)"]);
        assert!(mine(held(Duration::ZERO)).is_none(), "reported once");
        assert!(mine(held(Duration::from_secs(3600))).is_none());
        tx.commit().await.unwrap();
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SELECT 1").execute(&mut *tx).await.unwrap();
        assert!(
            mine(held(Duration::ZERO)).is_some(),
            "a new transaction is reported again"
        );
        tx.commit().await.unwrap();
        assert!(mine(held(Duration::ZERO)).is_none());
    }
}
