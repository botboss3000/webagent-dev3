//! Counts the SQL statements one SQLite connection starts, for tests that hold a read path to a
//! statement budget. SQLite reports every statement it begins running (`SQLITE_TRACE_STMT`);
//! statements a trigger runs report a `--` comment instead and are not counted, so the count is
//! the statements the code issued (BEGIN and COMMIT included). No production path attaches it.
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::sync::atomic::{AtomicU64, Ordering};

const SQLITE_TRACE_STMT: c_uint = 0x01;

type TraceCallback = unsafe extern "C" fn(c_uint, *mut c_void, *mut c_void, *mut c_void) -> c_int;

extern "C" {
    // The bundled SQLite that sqlx links (`libsqlite3-sys`).
    fn sqlite3_trace_v2(
        db: *mut c_void,
        mask: c_uint,
        callback: Option<TraceCallback>,
        context: *mut c_void,
    ) -> c_int;
}

/// What one attached connection counts into: every statement, or (`needle` not empty) only the
/// statements whose text contains `needle`.
struct Filter {
    counter: &'static AtomicU64,
    needle: &'static str,
}

unsafe extern "C" fn on_statement(
    _kind: c_uint,
    context: *mut c_void,
    _statement: *mut c_void,
    sql: *mut c_void,
) -> c_int {
    if sql.is_null() {
        return 0;
    }
    // SAFETY: for `SQLITE_TRACE_STMT` SQLite passes the statement's text (or a `--` trigger
    // comment) as a NUL-terminated string valid for the duration of this call.
    let text = unsafe { std::ffi::CStr::from_ptr(sql.cast::<c_char>()) }.to_bytes();
    // SAFETY: `context` is the leaked `&'static Filter` given by `attach_matching`, never freed.
    let filter = unsafe { &*context.cast::<Filter>() };
    let counted = !text.starts_with(b"--")
        && (filter.needle.is_empty()
            || text
                .windows(filter.needle.len())
                .any(|window| window == filter.needle.as_bytes()));
    if counted {
        filter.counter.fetch_add(1, Ordering::Relaxed);
    }
    0
}

/// Count every statement `connection` starts from now on into `counter`.
pub async fn attach(
    connection: &mut sqlx::SqliteConnection,
    counter: &'static AtomicU64,
) -> anyhow::Result<()> {
    attach_matching(connection, counter, "").await
}

/// Count into `counter` the statements `connection` starts from now on whose text contains
/// `needle` (every statement when `needle` is empty).
pub async fn attach_matching(
    connection: &mut sqlx::SqliteConnection,
    counter: &'static AtomicU64,
    needle: &'static str,
) -> anyhow::Result<()> {
    let filter: &'static Filter = Box::leak(Box::new(Filter { counter, needle }));
    let mut handle = connection.lock_handle().await?;
    let db = handle.as_raw_handle().as_ptr().cast::<c_void>();
    let context = std::ptr::from_ref(filter).cast_mut().cast::<c_void>();
    // SAFETY: `db` is this connection's open handle, locked for the call; the callback only
    // reads its `context`, which is `'static`, so it stays valid for the connection's life.
    let code = unsafe { sqlite3_trace_v2(db, SQLITE_TRACE_STMT, Some(on_statement), context) };
    anyhow::ensure!(code == 0, "sqlite3_trace_v2 failed with code {code}");
    Ok(())
}

/// A new counter that lives for the rest of the process (tests only).
pub fn counter() -> &'static AtomicU64 {
    Box::leak(Box::new(AtomicU64::new(0)))
}

/// A one-connection pool over `options` whose every statement is counted into `counter`.
pub async fn counted_pool(
    options: sqlx::sqlite::SqliteConnectOptions,
    counter: &'static AtomicU64,
) -> anyhow::Result<sqlx::SqlitePool> {
    Ok(sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .after_connect(move |connection, _| {
            Box::pin(async move {
                attach(connection, counter)
                    .await
                    .map_err(|error| sqlx::Error::Protocol(error.to_string()))
            })
        })
        .connect_with(options)
        .await?)
}

/// Count the statements of every connection `pool` has open now, by taking each one in turn
/// (for tests over a pool someone else opened). A connection the pool opens later is not
/// counted, so call this right before the statements to count.
pub async fn attach_pool(
    pool: &sqlx::SqlitePool,
    counter: &'static AtomicU64,
) -> anyhow::Result<()> {
    attach_pool_matching(pool, counter, "").await
}

/// [`attach_pool`] counting only the statements whose text contains `needle`.
pub async fn attach_pool_matching(
    pool: &sqlx::SqlitePool,
    counter: &'static AtomicU64,
    needle: &'static str,
) -> anyhow::Result<()> {
    let mut held = Vec::new();
    for _ in 0..pool.options().get_max_connections() {
        let mut connection = pool.acquire().await?;
        attach_matching(&mut connection, counter, needle).await?;
        held.push(connection);
    }
    Ok(())
}
