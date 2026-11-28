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

unsafe extern "C" fn on_statement(
    _kind: c_uint,
    context: *mut c_void,
    _statement: *mut c_void,
    sql: *mut c_void,
) -> c_int {
    let text = sql.cast::<c_char>();
    // SAFETY: for `SQLITE_TRACE_STMT` SQLite passes the statement's UTF-8 text (or a `--`
    // trigger comment) as a NUL-terminated string valid for this call; reading its first two
    // bytes stops at the terminator because a non-NUL first byte guarantees a second byte.
    let trigger =
        !text.is_null() && unsafe { *text == b'-' as c_char && *text.add(1) == b'-' as c_char };
    if !trigger {
        // SAFETY: `context` is the `&'static AtomicU64` given to `attach`, never freed.
        unsafe { &*context.cast::<AtomicU64>() }.fetch_add(1, Ordering::Relaxed);
    }
    0
}

/// Count every statement `connection` starts from now on into `counter`.
pub async fn attach(
    connection: &mut sqlx::SqliteConnection,
    counter: &'static AtomicU64,
) -> anyhow::Result<()> {
    let mut handle = connection.lock_handle().await?;
    let db = handle.as_raw_handle().as_ptr().cast::<c_void>();
    let context = std::ptr::from_ref(counter).cast_mut().cast::<c_void>();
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
    let mut held = Vec::new();
    for _ in 0..pool.options().get_max_connections() {
        let mut connection = pool.acquire().await?;
        attach(&mut connection, counter).await?;
        held.push(connection);
    }
    Ok(())
}
