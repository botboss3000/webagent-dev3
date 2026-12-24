//! Finds database transactions held open too long (docs/improvements/notice-delivery-stall.md:
//! a write transaction left open on an account database blocked every other writer for hours).
//! Every connection [`crate::pool::connect_pool`] opens notes, through SQLite's statement trace,
//! when a transaction begins and the statements it runs. A check every 30 s logs each
//! transaction open for 60 s or more, once, with its database and those statements; a
//! connection returned to its pool while still inside a transaction (no code can end it any
//! more) is logged and closed, which rolls the transaction back. Statement texts are the SQL
//! with `?` placeholders as the code wrote it, never bound values.
//!
//! With `diagnostics.held_transaction_backtraces` on (storage-settings.json, off by default),
//! each connection also keeps the backtrace of the code that last took it from its pool, and
//! both log lines name that code (`taken_by`). Capturing costs a backtrace per pool acquire.
use std::backtrace::Backtrace;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
/// Application frames kept of a `taken_by` backtrace.
const FRAME_LIMIT: usize = 24;

/// Whether connections keep the backtrace of the code that took them (read once at start).
static BACKTRACES: AtomicBool = AtomicBool::new(false);

/// Turn the `taken_by` backtraces on or off; pools opened afterwards follow it.
pub fn set_backtraces(on: bool) {
    BACKTRACES.store(on, Ordering::Relaxed);
}

/// Whether connections keep the backtrace of the code that took them.
pub fn backtraces() -> bool {
    BACKTRACES.load(Ordering::Relaxed)
}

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
    /// Where the connection was last taken from its pool, while [`backtraces`] is on.
    taken_by: Mutex<Option<Arc<Backtrace>>>,
}

/// One transaction open at least the limit, as [`held`] reports it.
#[derive(Debug)]
pub struct Held {
    pub database: String,
    pub open_ms: u64,
    pub statements: u64,
    pub kept: Vec<String>,
    /// The application frames of the code that took the connection, innermost first; empty
    /// while [`backtraces`] is off.
    pub taken_by: String,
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
            // Two transactions can begin within one millisecond (#569).
            self.reported.store(0, Ordering::Release);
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
        let taken_by = lock(&self.taken_by).clone();
        Some(Held {
            database: self.database.clone(),
            open_ms: now.saturating_sub(since),
            statements,
            kept,
            taken_by: taken_by.map_or_else(String::new, |trace| frames(&trace.to_string())),
        })
    }
}

/// Bytes kept of each frame's function name (v0 symbols spell out every generic argument).
const NAME_LIMIT: usize = 160;

/// The application frames of a printed backtrace (`webagent_*` functions outside this watch),
/// innermost first, joined by ` <- `; one async function's nested closures count once. Release
/// binaries keep their symbol table (`strip = "none"`); a build without one prints no names.
fn frames(text: &str) -> String {
    let mut names: Vec<&str> = Vec::new();
    for line in text.lines() {
        let Some((number, mut name)) = line.trim_start().split_once(": ") else {
            continue;
        };
        if !number.bytes().all(|byte| byte.is_ascii_digit()) || !name.contains("webagent") {
            continue;
        }
        // A legacy symbol's hash suffix (`::h` and 16 hex digits) differs per build.
        if let Some((head, hash)) = name.rsplit_once("::h") {
            if hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                name = head;
            }
        }
        // Closures: `::{{closure}}` (legacy) or `::{closure#0}` (v0).
        while let Some(head) = name
            .strip_suffix("::{{closure}}")
            .or_else(|| name.rsplit_once("::{closure#").map(|(head, _)| head))
        {
            name = head;
        }
        if name.ends_with("held_writes::note_taken") || name.ends_with("held_writes::attach") {
            continue;
        }
        let mut end = name.len().min(NAME_LIMIT);
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        let name = &name[..end];
        if names.last() != Some(&name) {
            names.push(name);
        }
        if names.len() == FRAME_LIMIT {
            break;
        }
    }
    names.join(" <- ")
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
                        taken_by = %held.taken_by, "Database transaction held open too long");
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
        // A pool opens a connection inside the acquire of the code that needs it.
        taken_by: Mutex::new(backtraces().then(|| Arc::new(Backtrace::force_capture()))),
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
    let (database, open_ms, statements, kept, taken_by) = held.map_or_else(
        || (String::new(), 0, 0, String::new(), String::new()),
        |held| {
            (
                held.database,
                held.open_ms,
                held.statements,
                held.kept.join(" | "),
                held.taken_by,
            )
        },
    );
    tracing::error!(%database, open_ms, statements, %kept, %taken_by,
        "Database connection returned to its pool inside a transaction; closing it to roll back");
    Ok(false)
}

/// The pool's `before_acquire` hook while [`backtraces`] is on: keep where `connection` is
/// being taken (this runs in the taking code's task). Always keeps the connection.
pub(crate) async fn note_taken(connection: &mut sqlx::SqliteConnection) -> sqlx::Result<bool> {
    let trace = Arc::new(Backtrace::force_capture());
    let mut handle = connection.lock_handle().await?;
    let db = handle.as_raw_handle().as_ptr() as usize;
    if let Some(watch) = lock(&WATCHES).get(&db) {
        *lock(&watch.taken_by) = Some(trace);
    }
    Ok(true)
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

    /// #569: a transaction that begins in the same millisecond as the last one is a new one.
    #[test]
    fn a_new_transaction_is_never_taken_for_the_reported_one() {
        let watch = Watch {
            database: "same".into(),
            since: AtomicU64::new(0),
            reported: AtomicU64::new(5),
            statements: Mutex::default(),
            taken_by: Mutex::new(None),
        };
        watch.note(b"BEGIN");
        assert_eq!(watch.reported.load(Ordering::Acquire), 0);
    }

    /// The backtrace `database`'s one connection keeps.
    fn kept_trace(database: &str) -> Option<Arc<Backtrace>> {
        let watches: Vec<Arc<Watch>> = lock(&WATCHES).values().cloned().collect();
        let watch = watches
            .into_iter()
            .find(|watch| watch.database == database)?;
        let trace = lock(&watch.taken_by).clone();
        trace
    }

    #[tokio::test]
    async fn with_backtraces_on_each_take_keeps_a_new_backtrace() {
        // Process-wide: pools other tests open meanwhile only gain the capture hook.
        set_backtraces(true);
        let root = tempfile::tempdir().unwrap();
        let (pool, database) = pool(&root, "traced").await;
        settled(&pool).await;
        let opened = kept_trace(&database).expect("opening the connection keeps a backtrace");
        let tx = pool.begin().await.unwrap();
        let taken = kept_trace(&database).expect("taking it keeps one");
        assert!(!Arc::ptr_eq(&opened, &taken), "the take replaced it");
        tx.rollback().await.unwrap();
    }

    #[test]
    fn frames_keep_application_functions_once_in_both_symbol_forms() {
        let text = "   0: std::backtrace::Backtrace::force_capture
             at /rustc/library/std/src/backtrace.rs:312:9
   1: webagent_storage::held_writes::note_taken::{closure#0}
   2: <webagent_engine::repository::Repository<webagent_v3::store::Store>>::save_run_inner::{closure#0}::{closure#0}
   3: <webagent_engine::repository::Repository<webagent_v3::store::Store>>::save_run_inner::{closure#0}
   4: tokio::runtime::task::harness::poll
   5: webagent_chat::session::require_active_session::{{closure}}::h0123456789abcdef
   6: webagent_v3::agent_loop::run::{{closure}}";
        assert_eq!(
            frames(text),
            "<webagent_engine::repository::Repository<webagent_v3::store::Store>>::save_run_inner \
             <- webagent_chat::session::require_active_session <- webagent_v3::agent_loop::run"
        );
        assert_eq!(frames("   0: <unknown>\n   1: start_thread"), "");
    }
}
