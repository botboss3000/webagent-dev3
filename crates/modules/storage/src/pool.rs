//! Scoped SQLite authorities: one WAL pool per application, user and agent
//! database, with profile permissions and the plane schema their owners need.
use crate::cache::ContextCache;
use anyhow::{anyhow, Result};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqliteSynchronous},
    Row, SqlitePool,
};
use std::{
    collections::HashMap,
    path::Path,
    str::FromStr,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
use tokio::sync::RwLock;
use webagent_platform::fs::PermissionsExt;

/// Bytes a database's write-ahead log is cut back to after a checkpoint (C6).
pub const WAL_SIZE_LIMIT: u64 = 16 * 1024 * 1024;
/// How often [`checkpoint_when_idle`] looks at the log.
const IDLE_CHECK: std::time::Duration = std::time::Duration::from_secs(60);

/// C6: checkpoint `pool`'s database (its log is `wal`) once it has gone idle, that is when the
/// log has not changed for a whole check interval. Account databases need none: SQLite
/// checkpoints a database when its last connection closes, and idle account pools close theirs
/// within seconds. The shared application database keeps a connection open, so without this
/// its log only shrinks when a write happens to complete a checkpoint. A passive checkpoint
/// never waits for readers or blocks writers; the next write then restarts the log and cuts it
/// to [`WAL_SIZE_LIMIT`]. Runs until the pool is closed.
pub async fn checkpoint_when_idle(pool: SqlitePool, wal: std::path::PathBuf) {
    let mut last: Option<(u64, std::time::SystemTime)> = None;
    loop {
        tokio::time::sleep(IDLE_CHECK).await;
        if pool.is_closed() {
            return;
        }
        let mark = std::fs::metadata(&wal)
            .ok()
            .and_then(|meta| Some((meta.len(), meta.modified().ok()?)));
        if mark.is_some_and(|(len, _)| len > 0) && mark == last {
            // A busy or failed checkpoint is tried again at the next idle check.
            let _ = sqlx::query("PRAGMA wal_checkpoint(PASSIVE)")
                .execute(&pool)
                .await;
        }
        last = mark;
    }
}

/// The file of the app's own accounts, once they have one, below the data root.
pub const APP_ACCOUNTS_DATABASE: &str = "user_accounts/app_accounts/app_accounts.db";

/// Open a durable WAL authority with bounded connections, profile permissions and the tables its owner needs.
/// `events` adds the event log (user and application planes); `runs` adds the user-plane run schema.
/// Notification staging tables are added by their owner after this returns.
pub fn open_pool(
    path: &Path,
    events: bool,
    runs: bool,
) -> impl std::future::Future<Output = Result<SqlitePool>> + Send + '_ {
    webagent_boundary::future(open_pool_body(path, events, runs))
}
async fn open_pool_body(path: &Path, events: bool, runs: bool) -> Result<SqlitePool> {
    set_up_schema(connect_pool(path, events, runs).await?, events, runs).await
}

/// C7: the identity of a database file whose schema set-up this process completed: its path,
/// device, inode and creation time. A replaced or restored file has another inode or creation
/// time, so it is set up again; a file whose creation time is unreadable is never remembered.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SetUpKey {
    path: std::path::PathBuf,
    device: u64,
    inode: u64,
    born: std::time::SystemTime,
}

/// Files set up in this process. Evicting an account's pool (the connected-account bound)
/// forgot that its set-up had run, so every reopen repeated about 30 schema statements and the
/// one-time migration checks; this is kept apart from the pool registry and only ever grows by
/// one small entry per database file.
static SET_UP: std::sync::LazyLock<Mutex<std::collections::HashSet<SetUpKey>>> =
    std::sync::LazyLock::new(Default::default);

/// The file's set-up identity now; `None` when it does not exist or cannot be identified.
pub fn set_up_key(path: &Path) -> Option<SetUpKey> {
    use webagent_platform::fs::MetadataExt;
    let meta = std::fs::metadata(path).ok()?;
    Some(SetUpKey {
        path: path.to_path_buf(),
        device: meta.dev(),
        inode: meta.ino(),
        born: meta.created().ok()?,
    })
}

/// Whether this process already completed the set-up of exactly this file.
pub fn is_set_up(key: &SetUpKey) -> bool {
    SET_UP.lock().is_ok_and(|set| set.contains(key))
}

/// Record that the set-up of this file (schema and every owner's one-time checks) completed.
pub fn mark_set_up(key: SetUpKey) {
    if let Ok(mut set) = SET_UP.lock() {
        set.insert(key);
    }
}

/// Connect to a database without its schema set-up: only for a file [`is_set_up`] says this
/// process already set up, or one whose owner sets it up (the accounts' own file). Same options, permissions and pool bounds as [`open_pool`].
pub fn connect_pool(
    path: &Path,
    events: bool,
    runs: bool,
) -> impl std::future::Future<Output = Result<SqlitePool>> + Send + '_ {
    webagent_boundary::future(async move {
        let gate = crate::agent_stop::Gate::of(path)?;
        connect_pool_body(path, events, runs, gate).await
    })
}
/// Open an existing agent database past its stop mark, for the full safety check alone. Never
/// creates the file: a missing database fails, so that a copy can be put back.
pub async fn open_stopped_agent_for_check(path: &Path) -> Result<SqlitePool> {
    let folder = path
        .parent()
        .ok_or_else(|| anyhow!("Database path has no parent"))?;
    let file = std::fs::symlink_metadata(path)?;
    if !std::fs::symlink_metadata(folder)?.is_dir() || !file.is_file() {
        return Err(anyhow!("Agent database is not a file in its own folder"));
    }
    // SQLite would take an empty file for a new database and fill it.
    if file.len() == 0 {
        return Err(anyhow!("The agent's database is missing or cannot be read"));
    }
    set_up_schema(
        connect_pool_body(path, false, false, None).await?,
        false,
        false,
    )
    .await
}

/// The state of a database file nobody has open: device, inode, length and the times of its
/// last changes. Only a checkpoint writes the file, so two equal ones mean that everything read
/// between them belongs together.
#[derive(Debug, Eq, PartialEq)]
pub struct Resting(u64, u64, u64, (i64, i64), (i64, i64));

/// The state of the database at `path`, or None while SQLite keeps a file next to it: a
/// connection of any process has it open, a crash left changes there, or its last connections
/// closed at the same moment (the next one that closes alone removes the file). Reads no more than the
/// folder; opening the file here would drop this process's SQLite locks on it.
pub fn resting(path: &Path) -> std::io::Result<Option<Resting>> {
    use webagent_platform::fs::MetadataExt;
    let state = || {
        std::fs::symlink_metadata(path).map(|file| {
            Resting(
                file.dev(),
                file.ino(),
                file.len(),
                (file.mtime(), file.mtime_nsec()),
                (file.ctime(), file.ctime_nsec()),
            )
        })
    };
    let before = state()?;
    for end in ["-wal", "-journal"] {
        let mut side = path.as_os_str().to_owned();
        side.push(end);
        if std::fs::exists(Path::new(&side))? {
            return Ok(None);
        }
    }
    // A checkpoint ends before the side file goes, so it shows in one of the two.
    Ok((before == state()?).then_some(before))
}

/// Open an existing agent database that is [`resting`] to look at it, changing nothing: no file
/// is created, not even one beside it. SQLite takes no lock for this, so the caller must compare
/// `resting` before and after and discard what it read when it differs.
pub async fn open_to_look(path: &Path) -> Result<SqlitePool> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(false)
        .read_only(true)
        .immutable(true)
        .pragma("temp_store", "MEMORY");
    Ok(sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?)
}

/// `gate`: the stop mark that closes this database (`agent_stop`), looked for before anything is
/// created and each time a connection is opened or taken from the pool.
async fn connect_pool_body(
    path: &Path,
    events: bool,
    runs: bool,
    gate: Option<crate::agent_stop::Gate>,
) -> Result<SqlitePool> {
    if gate.as_ref().is_some_and(crate::agent_stop::Gate::shut) {
        return Err(crate::agent_stop::Stopped.into());
    }
    let gated = gate.is_some();
    let gate = gate.map(Arc::new);
    let shut = move || gate.as_ref().is_some_and(|gate| gate.shut());
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("Database path has no parent"))?;
    std::fs::create_dir_all(parent)?;
    // Checkout data remains editable by the administrator worker. Only other
    // user/agent profiles keep private modes; fixed admin profiles are exceptions.
    let family = parent.parent().and_then(Path::file_name);
    let profile = parent.file_name();
    let accounts = family == Some(std::ffi::OsStr::new("user_accounts"));
    let private_profile = (family == Some(std::ffi::OsStr::new("user_data"))
        && profile != Some(std::ffi::OsStr::new("admin")))
        || (family == Some(std::ffi::OsStr::new("agent_data"))
            && profile != Some(std::ffi::OsStr::new("shared_default")))
        || accounts;
    std::fs::set_permissions(
        parent,
        std::fs::Permissions::from_mode(if private_profile { 0o700 } else { 0o770 }),
    )?;
    // An agent's own database has a gate; without one it is the full check, on an existing file.
    let agent = gated || (private_profile && family == Some(std::ffi::OsStr::new("agent_data")));
    // A group's accounts are never replaced by an empty file: only the move makes one.
    let create = gated || !(agent || accounts);
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))?
        .create_if_missing(create)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Full)
        .busy_timeout(std::time::Duration::from_secs(5))
        // C6: after a checkpoint the log file is cut back to this size instead of keeping
        // its largest size for good.
        .pragma("journal_size_limit", WAL_SIZE_LIMIT.to_string());
    // The application plane (events without runs: app.db) is shared by every account's
    // sign-in, directory, scan and relay access, so it gets twice the connections, keeps one
    // open and closes idle ones after 60 s. Per-account databases (`user_data/<id>/`, not the
    // administrator's) take `user_database_pools.max_connections` (2 by default) and close idle
    // connections after `user_database_pools.idle_seconds` (5): each connection is one thread,
    // and the account bound multiplies the two, so both are settings (API-TASK-BOUND). The
    // administrator's database and agent databases are shared by every account using them
    // (the shared default agent serves all of them), are few and outside the account bound, so
    // they keep the fixed 4 connections and 5 s they had before the account bound.
    let application = events && !runs;
    let account = family == Some(std::ffi::OsStr::new("user_data"))
        && profile != Some(std::ffi::OsStr::new("admin"));
    let idle = std::time::Duration::from_secs(if application {
        APPLICATION_IDLE_SECONDS
    } else if account {
        idle_seconds()
    } else {
        SHARED_IDLE_SECONDS
    });
    // Held-transaction watch (`held_writes`): logs name the database by its last three path
    // parts (for example `user_data/<id>/<id>.db`).
    let parts: Vec<_> = path.iter().collect();
    let database: Arc<str> = parts[parts.len().saturating_sub(3)..]
        .iter()
        .collect::<std::path::PathBuf>()
        .display()
        .to_string()
        .into();
    let mut pool = sqlx::sqlite::SqlitePoolOptions::new();
    let backtraces = crate::held_writes::backtraces();
    if backtraces || agent {
        let shut = shut.clone();
        pool = pool.before_acquire(move |connection, _| {
            let shut = shut();
            Box::pin(async move {
                if shut {
                    return Ok(false);
                }
                if backtraces {
                    return crate::held_writes::note_taken(connection).await;
                }
                Ok(true)
            })
        });
    }
    let connected_shut = shut.clone();
    // Set once a connection was refused below: such a connection never goes back to the pool,
    // even when the refusal came from a read error that has passed.
    let refused = Arc::new(AtomicBool::new(false));
    let refusing = Arc::clone(&refused);
    let pool = pool
        .after_connect(move |connection, _| {
            let database = Arc::clone(&database);
            let shut = connected_shut();
            if shut {
                refusing.store(true, Ordering::Release);
            }
            Box::pin(async move {
                if shut {
                    // An error here would make sqlx connect again until the acquire timeout, with
                    // a log line each time. A handler that always interrupts fails every
                    // statement at once instead.
                    connection
                        .lock_handle()
                        .await?
                        .set_progress_handler(1, || false);
                    return Ok(());
                }
                crate::held_writes::attach(connection, &database).await;
                Ok(())
            })
        })
        .after_release(move |connection, _| {
            let shut = refused.load(Ordering::Acquire) || shut();
            Box::pin(async move { Ok(crate::held_writes::may_keep(connection).await? && !shut) })
        })
        // IDLE-POOL-BOUND: release idle connections without closing pools that
        // active Store clones still use. Each connection holds an OS thread, and scans visit
        // every account every 30 s, so user and agent connections must close within 5 s: at
        // 60 s the loop held one thread per account and passed the container's 1024-task limit.
        .min_connections(u32::from(application))
        .idle_timeout(idle)
        .max_connections(if application {
            APPLICATION_CONNECTIONS
        } else if account {
            pool_connections()
        } else {
            SHARED_CONNECTIONS
        });
    let pool = connect_when_free(pool, &options).await?;
    if agent {
        // A connection opened later never creates the file: it may have been set aside.
        pool.set_connect_options(options.create_if_missing(false));
    }
    std::fs::set_permissions(
        path,
        std::fs::Permissions::from_mode(if private_profile { 0o600 } else { 0o660 }),
    )?;
    Ok(pool)
}

/// Connects `pool`, again for up to 5 seconds while another first opening holds the file. SQLite
/// refuses at once, without its busy timeout, when two connections turn a new file to WAL together
/// (#765: two starts that both made the same agent).
async fn connect_when_free(
    pool: sqlx::sqlite::SqlitePoolOptions,
    options: &SqliteConnectOptions,
) -> Result<SqlitePool> {
    let until = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match pool.clone().connect_with(options.clone()).await {
            Err(sqlx::Error::Database(error))
                if error.code().as_deref() == Some("5") && tokio::time::Instant::now() < until =>
            {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            connected => return Ok(connected?),
        }
    }
}

/// Closes every connection of `pool`. `Pool::close` alone can leave one open: one that is just
/// being given back passes the pool's check, and reaches its idle queue after `close` looked there
/// for the last time. For callers that need the file closed, not only the pool.
pub async fn close_pool(pool: &SqlitePool) {
    loop {
        pool.close().await;
        if pool.size() == 0 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
}

/// The tables, indexes and column upgrades `open_pool` guarantees.
async fn set_up_schema(pool: SqlitePool, events: bool, runs: bool) -> Result<SqlitePool> {
    sqlx::query("CREATE TABLE IF NOT EXISTS docs (key TEXT PRIMARY KEY, value BLOB NOT NULL)")
        .execute(&pool)
        .await?;
    if events {
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS events(seq INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL, kind TEXT NOT NULL, payload BLOB NOT NULL);
            CREATE INDEX IF NOT EXISTS events_session ON events(session_id,seq);
            CREATE INDEX IF NOT EXISTS events_session_kind ON events(session_id,kind,seq);
            CREATE TABLE IF NOT EXISTS legacy_event_map(legacy_seq INTEGER PRIMARY KEY,new_seq INTEGER NOT NULL UNIQUE);")
            .execute(&pool).await?;
        let event_columns = sqlx::query("PRAGMA table_info(events)")
            .fetch_all(&pool)
            .await?;
        if !event_columns
            .iter()
            .any(|row| row.get::<String, _>("name") == "run_id")
        {
            add_column(&pool, "events", "run_id", "TEXT").await?;
        }
        // Each progress update is a full run snapshot, so a new one replaces the older ones.
        sqlx::raw_sql(
            "CREATE INDEX IF NOT EXISTS events_run ON events(run_id,seq) WHERE run_id IS NOT NULL;
            CREATE TRIGGER IF NOT EXISTS events_newest_run_status AFTER INSERT ON events
            WHEN NEW.kind='run_status' AND NEW.run_id IS NOT NULL BEGIN
            DELETE FROM events WHERE run_id=NEW.run_id AND kind='run_status' AND seq<NEW.seq; END;",
        )
        .execute(&pool)
        .await?;
    }
    // Plain revisions of the records access decisions read (`revisions`): the model catalog's
    // in the application database, the sessions' in each user database.
    if events && !runs {
        crate::revisions::install_app(&pool).await?;
    }
    if runs {
        crate::revisions::install_user(&pool).await?;
    }
    if events && !runs {
        // One liveness row per agent-loop process (index `idx` of `n` loops); the single-loop
        // heartbeat table it replaced is dropped.
        sqlx::raw_sql(
            "CREATE TABLE IF NOT EXISTS loop_members(
            idx INTEGER PRIMARY KEY,n INTEGER NOT NULL,owner TEXT NOT NULL,
            started_at INTEGER NOT NULL,updated_at INTEGER NOT NULL,serving INTEGER NOT NULL);
            DROP TABLE IF EXISTS loop_heartbeat;
            CREATE TABLE IF NOT EXISTS dispatch_work_totals(owner TEXT PRIMARY KEY,
            idx INTEGER NOT NULL,started_at INTEGER NOT NULL,updated_at INTEGER NOT NULL,
            totals TEXT NOT NULL)",
        )
        .execute(&pool)
        .await?;
        // Every account's per-day tool-use counts, copied in hourly (`crate::tool_use`).
        crate::tool_use::app_schema(&pool).await?;
        // The storage values the member process runs with ([`in_force`]), written once at its
        // start, and its slot counters ([`counters`]), written every few seconds; read only by
        // the administrator's Capacity answer.
        let member_columns = sqlx::query("PRAGMA table_info(loop_members)")
            .fetch_all(&pool)
            .await?;
        for column in ["settings", "counters"] {
            if !member_columns
                .iter()
                .any(|row| row.get::<String, _>("name") == column)
            {
                add_column(&pool, "loop_members", column, "TEXT").await?;
            }
        }
    }
    if runs {
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS action_lock(singleton INTEGER PRIMARY KEY CHECK(singleton=1),revision INTEGER NOT NULL); INSERT OR IGNORE INTO action_lock VALUES(1,0); CREATE TABLE IF NOT EXISTS action_index(id TEXT PRIMARY KEY,resource TEXT NOT NULL,intent_key TEXT NOT NULL,state TEXT NOT NULL); CREATE INDEX IF NOT EXISTS action_intent ON action_index(resource,intent_key);").execute(&pool).await?;
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS run_index(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,status TEXT NOT NULL,updated_at INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS runs_status ON run_index(status,updated_at);
            CREATE INDEX IF NOT EXISTS runs_session ON run_index(session_id,updated_at);
            CREATE TABLE IF NOT EXISTS interactions(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT NOT NULL,run_id TEXT NOT NULL,step TEXT NOT NULL,item BLOB NOT NULL,created_at INTEGER NOT NULL,UNIQUE(run_id,step));
            CREATE INDEX IF NOT EXISTS interactions_session ON interactions(session_id,seq);
            CREATE TABLE IF NOT EXISTS activity_boundaries(interaction_seq INTEGER PRIMARY KEY,boundary_item_id TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS activity_summaries(run_id TEXT NOT NULL,anchor TEXT NOT NULL,session_id TEXT NOT NULL,boundary_item_id TEXT,first_seq INTEGER NOT NULL,last_seq INTEGER NOT NULL,summary TEXT NOT NULL,PRIMARY KEY(run_id,anchor));
            CREATE INDEX IF NOT EXISTS activity_summaries_session ON activity_summaries(session_id,first_seq);
            CREATE TABLE IF NOT EXISTS activity_summary_marks(session_id TEXT PRIMARY KEY,through_seq INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS chat_context_boundaries(message_id TEXT PRIMARY KEY,through_seq INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS activity_boundary_item ON activity_boundaries(boundary_item_id);
            CREATE TABLE IF NOT EXISTS chat(seq INTEGER PRIMARY KEY AUTOINCREMENT,id TEXT NOT NULL UNIQUE,session_id TEXT NOT NULL,run_id TEXT NOT NULL,role TEXT NOT NULL CHECK(role IN ('user','assistant','notice')),content BLOB NOT NULL,created_at INTEGER NOT NULL,terminal_run_id TEXT UNIQUE);
            CREATE INDEX IF NOT EXISTS chat_session ON chat(session_id,seq);
            CREATE TABLE IF NOT EXISTS people_messages(seq INTEGER PRIMARY KEY AUTOINCREMENT,id TEXT NOT NULL UNIQUE,session_id TEXT NOT NULL,author_id TEXT NOT NULL,kind TEXT NOT NULL CHECK(kind IN ('message','line')),body BLOB NOT NULL,created_at INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS people_messages_session ON people_messages(session_id,seq);
            CREATE TABLE IF NOT EXISTS people_reads(session_id TEXT NOT NULL,user_id TEXT NOT NULL,read_seq INTEGER NOT NULL,PRIMARY KEY(session_id,user_id));
            CREATE TABLE IF NOT EXISTS loop_commands(seq INTEGER PRIMARY KEY AUTOINCREMENT,command_id TEXT NOT NULL UNIQUE,run_id TEXT NOT NULL,schema_version INTEGER NOT NULL CHECK(schema_version=1),kind TEXT NOT NULL,payload BLOB NOT NULL,created_at INTEGER NOT NULL,acknowledged_at INTEGER);
            CREATE INDEX IF NOT EXISTS loop_commands_run ON loop_commands(run_id,seq);
            CREATE INDEX IF NOT EXISTS loop_commands_open ON loop_commands(seq) WHERE acknowledged_at IS NULL;
            CREATE TABLE IF NOT EXISTS loop_events(seq INTEGER PRIMARY KEY AUTOINCREMENT,run_id TEXT NOT NULL,schema_version INTEGER NOT NULL CHECK(schema_version=1),kind TEXT NOT NULL,payload BLOB NOT NULL,created_at INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS loop_events_run ON loop_events(run_id,seq);
            CREATE TRIGGER IF NOT EXISTS loop_events_newest_run_status AFTER INSERT ON loop_events
            WHEN NEW.kind='run_status' BEGIN
            DELETE FROM loop_events WHERE run_id=NEW.run_id AND kind='run_status' AND seq<NEW.seq; END;
            CREATE TABLE IF NOT EXISTS publication_outbox(run_id TEXT PRIMARY KEY,schema_version INTEGER NOT NULL CHECK(schema_version=1),payload BLOB NOT NULL,created_at INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS session_artifacts(session_id TEXT NOT NULL,artifact_id TEXT NOT NULL,kind TEXT NOT NULL,revision INTEGER NOT NULL,run_id TEXT NOT NULL,bytes INTEGER NOT NULL,body BLOB NOT NULL,created_at INTEGER NOT NULL,updated_at INTEGER NOT NULL,PRIMARY KEY(session_id,artifact_id));")
            .execute(&pool).await?;
        // Recovery input is encrypted item-by-item, separate from small run
        // metadata. Both are committed atomically; interactions remain untouched.
        sqlx::query("CREATE TABLE IF NOT EXISTS recovery_input(run_id TEXT NOT NULL,ordinal INTEGER NOT NULL,item BLOB NOT NULL,PRIMARY KEY(run_id,ordinal))")
            .execute(&pool).await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS reasoning_cleanup(segment_id TEXT PRIMARY KEY,session_id TEXT NOT NULL,payload BLOB NOT NULL)")
            .execute(&pool).await?;
        // Background task index and delivery marks (`Repository::background_index`), here
        // once per open instead of before every background read.
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS background_task_index(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,revision INTEGER NOT NULL,status TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS background_task_delivery(id TEXT PRIMARY KEY,run_id TEXT NOT NULL);")
            .execute(&pool).await?;
        // Tool-use counters per agent and tool, lifetime and per day (`crate::tool_use`).
        crate::tool_use::user_schema(&pool).await?;
        // Per-account app notifications (storage warnings, automatic cleanups).
        sqlx::query("CREATE TABLE IF NOT EXISTS user_notices(id INTEGER PRIMARY KEY AUTOINCREMENT,kind TEXT NOT NULL,severity TEXT NOT NULL,body BLOB NOT NULL,created_at INTEGER NOT NULL,read_at INTEGER)")
            .execute(&pool).await?;
        // Names a notification whose sender may repeat itself (billing), so it is added once.
        let notice_columns = sqlx::query("PRAGMA table_info(user_notices)")
            .fetch_all(&pool)
            .await?;
        if !notice_columns
            .iter()
            .any(|row| row.get::<String, _>("name") == "reference")
        {
            add_column(&pool, "user_notices", "reference", "TEXT").await?;
        }
        // When one that was put away ("Remind me later") is unread again.
        if !notice_columns
            .iter()
            .any(|row| row.get::<String, _>("name") == "remind_at")
        {
            add_column(&pool, "user_notices", "remind_at", "INTEGER").await?;
        }
        sqlx::query("CREATE UNIQUE INDEX IF NOT EXISTS user_notices_reference ON user_notices(reference) WHERE reference IS NOT NULL")
            .execute(&pool).await?;
        // Which dictionary and row each idle session was last repacked with.
        sqlx::query("CREATE TABLE IF NOT EXISTS compress_marks(session_id TEXT PRIMARY KEY,dictionary TEXT NOT NULL,through INTEGER NOT NULL)")
            .execute(&pool).await?;
        // How far each session's tool calls are trimmed to their tools' retention.
        sqlx::query("CREATE TABLE IF NOT EXISTS retention_marks(session_id TEXT PRIMARY KEY,through INTEGER NOT NULL)")
            .execute(&pool).await?;
        // The owner's guest archive (`docs/guest-accounts.md`, "Guest archive"): one row per
        // archived guest chat; the sealed file is `guest-archives/<id>.bin` beside this database.
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS guest_archives(id TEXT PRIMARY KEY,agent_id TEXT NOT NULL,guest TEXT NOT NULL,summary BLOB NOT NULL,messages INTEGER NOT NULL,archived_at INTEGER NOT NULL,delete_after INTEGER NOT NULL,bytes INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS guest_archives_agent ON guest_archives(agent_id,archived_at);
            CREATE TABLE IF NOT EXISTS guest_archive_skipped(singleton INTEGER PRIMARY KEY CHECK(singleton=1),chats INTEGER NOT NULL,since INTEGER NOT NULL);")
            .execute(&pool).await?;
        // What outside agents' runs ask the person of a chat for, and which answer carried a
        // message the person typed in a direct chat (`docs/outside-agents.md`); written by
        // `webagent-person-requests`. Plain columns hold ids, kinds, states and times only.
        // `expires_at` is empty for approvals, whose run holds their expiry.
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS person_requests(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,run_id TEXT NOT NULL,call_id TEXT NOT NULL,connection_id TEXT NOT NULL,way TEXT NOT NULL,kind TEXT NOT NULL,state TEXT NOT NULL,created_at INTEGER NOT NULL,expires_at INTEGER,settled_at INTEGER,resume_run_id TEXT,hold_key TEXT,value BLOB NOT NULL);
            CREATE INDEX IF NOT EXISTS person_requests_chat ON person_requests(session_id,state,created_at);
            CREATE INDEX IF NOT EXISTS person_requests_hold ON person_requests(hold_key) WHERE state='waiting' AND hold_key IS NOT NULL;
            CREATE INDEX IF NOT EXISTS person_requests_run ON person_requests(run_id,state);
            CREATE INDEX IF NOT EXISTS person_requests_end ON person_requests(settled_at) WHERE settled_at IS NOT NULL;
            CREATE UNIQUE INDEX IF NOT EXISTS person_requests_one ON person_requests(run_id,call_id,kind) WHERE state='waiting' AND call_id<>'';
            CREATE TABLE IF NOT EXISTS outside_messages(message_id TEXT PRIMARY KEY,session_id TEXT NOT NULL,created_at INTEGER NOT NULL,delivered_to TEXT);
            CREATE INDEX IF NOT EXISTS outside_messages_open ON outside_messages(session_id,created_at) WHERE delivered_to IS NULL;")
            .execute(&pool).await?;
        let message_columns = sqlx::query("PRAGMA table_info(outside_messages)")
            .fetch_all(&pool)
            .await?;
        if !message_columns
            .iter()
            .any(|row| row.get::<String, _>("name") == "delivered_at")
        {
            add_column(&pool, "outside_messages", "delivered_at", "INTEGER").await?;
        }
        // The direct tool calls of outside agents, written by `webagent-outside-run`: which call
        // came when, and when its result was handed over. No arguments; the state is the run's.
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS outside_calls(run_id TEXT PRIMARY KEY,connection_id TEXT NOT NULL,session_id TEXT NOT NULL,call_key TEXT NOT NULL,burst_id TEXT NOT NULL,created_at INTEGER NOT NULL,handed_over_at INTEGER);
            CREATE INDEX IF NOT EXISTS outside_calls_key ON outside_calls(connection_id,call_key,created_at);
            CREATE INDEX IF NOT EXISTS outside_calls_time ON outside_calls(connection_id,created_at);
            CREATE INDEX IF NOT EXISTS outside_calls_chat ON outside_calls(session_id,created_at);")
            .execute(&pool).await?;
        let interaction_columns = sqlx::query("PRAGMA table_info(interactions)")
            .fetch_all(&pool)
            .await?;
        if !interaction_columns
            .iter()
            .any(|row| row.get::<String, _>("name") == "execution_metadata")
        {
            add_column(&pool, "interactions", "execution_metadata", "BLOB").await?;
        }
        let columns = sqlx::query("PRAGMA table_info(run_index)")
            .fetch_all(&pool)
            .await?;
        if !columns
            .iter()
            .any(|r| r.get::<String, _>("name") == "enqueue_seq")
        {
            add_column(&pool, "run_index", "enqueue_seq", "INTEGER").await?;
        }
        sqlx::query("UPDATE run_index SET enqueue_seq=rowid WHERE enqueue_seq IS NULL")
            .execute(&pool)
            .await?;
        // Unfinished runs only (covering for the scans' existence test), so scans skip the never-pruned
        // finished rows.
        // Queries must repeat this exact predicate for SQLite to use the index.
        sqlx::query("CREATE INDEX IF NOT EXISTS run_index_open ON run_index(enqueue_seq,status) WHERE status NOT IN ('completed','cancelled','failed')")
            .execute(&pool)
            .await?;
        // Every run save computes the next admission number as MAX(enqueue_seq)+1 (the
        // `run_index` upsert in the engine repository; SQLite evaluates it on the update
        // branch too). The partial index above cannot answer a MAX over all rows, so without
        // this one each save read the whole table.
        sqlx::query("CREATE INDEX IF NOT EXISTS run_index_enqueue ON run_index(enqueue_seq)")
            .execute(&pool)
            .await?;
        widen_chat_roles(&pool).await?;
        for (name, declaration) in [
            ("lease_epoch", "INTEGER NOT NULL DEFAULT 0"),
            ("lease_owner", "TEXT"),
            ("lease_expires_at", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            if !columns.iter().any(|r| r.get::<String, _>("name") == name) {
                add_column(&pool, "run_index", name, declaration).await?;
            }
        }
        // One row per piece of scheduler work, kept by triggers (docs/dispatch-work.md); the
        // table, its triggers and the fill from existing work go in one transaction. Release 1
        // only observes: a failure is logged and counted, and the account still opens.
        crate::dispatch_work::install_or_count(&pool).await;
    }
    Ok(pool)
}

/// Add a column to a table unless another process (the API or another loop setting up the same
/// database at the same moment) added it first.
pub async fn add_column(
    pool: &SqlitePool,
    table: &str,
    name: &str,
    declaration: &str,
) -> Result<()> {
    match sqlx::query(&format!(
        "ALTER TABLE {table} ADD COLUMN {name} {declaration}"
    ))
    .execute(pool)
    .await
    {
        Err(error) if error.to_string().contains("duplicate column name") => Ok(()),
        result => result.map(|_| ()).map_err(Into::into),
    }
}

/// Rebuilds a chat table created before run-status `notice` rows existed.
/// SQLite cannot change a CHECK constraint in place, so the rows move to a
/// copy with the same columns, ids and seq values, and the AUTOINCREMENT
/// counter keeps its high-water mark so seq values are never reused.
async fn widen_chat_roles(pool: &SqlitePool) -> Result<()> {
    let sql: Option<String> =
        sqlx::query_scalar("SELECT sql FROM sqlite_master WHERE type='table' AND name='chat'")
            .fetch_optional(pool)
            .await?;
    if sql.is_none_or(|sql| sql.contains("'notice'")) {
        return Ok(());
    }
    // One script on one connection; the temp table carries the counter across the drop.
    sqlx::raw_sql("BEGIN IMMEDIATE;
        CREATE TEMP TABLE chat_counter AS SELECT seq FROM sqlite_sequence WHERE name='chat';
        CREATE TABLE chat_rebuild(seq INTEGER PRIMARY KEY AUTOINCREMENT,id TEXT NOT NULL UNIQUE,session_id TEXT NOT NULL,run_id TEXT NOT NULL,role TEXT NOT NULL CHECK(role IN ('user','assistant','notice')),content BLOB NOT NULL,created_at INTEGER NOT NULL,terminal_run_id TEXT UNIQUE);
        INSERT INTO chat_rebuild(seq,id,session_id,run_id,role,content,created_at,terminal_run_id) SELECT seq,id,session_id,run_id,role,content,created_at,terminal_run_id FROM chat;
        DROP TABLE chat;
        ALTER TABLE chat_rebuild RENAME TO chat;
        CREATE INDEX IF NOT EXISTS chat_session ON chat(session_id,seq);
        INSERT INTO sqlite_sequence(name,seq) SELECT 'chat',0 WHERE EXISTS(SELECT 1 FROM temp.chat_counter) AND NOT EXISTS(SELECT 1 FROM sqlite_sequence WHERE name='chat');
        UPDATE sqlite_sequence SET seq=MAX(seq,(SELECT seq FROM temp.chat_counter)) WHERE name='chat' AND EXISTS(SELECT 1 FROM temp.chat_counter);
        DROP TABLE temp.chat_counter;
        COMMIT;")
        .execute(pool)
        .await?;
    Ok(())
}

/// One account database with its disposable caches and context invalidation
/// gate, shared by every Store clone bound to that account.
#[derive(Clone)]
pub struct UserPlane {
    pub pool: SqlitePool,
    pub context_cache: Arc<Mutex<ContextCache>>,
    pub context_gate: Arc<RwLock<()>>,
    /// Set once this process has verified the account's one-time migration markers.
    pub migrated: Arc<AtomicBool>,
    /// When this process last selected the account ([`UserPlane::touch`]); orders eviction.
    pub last_use: Arc<AtomicU64>,
    /// API-TASK-BOUND: the process-wide connected-account slot this plane holds
    /// ([`try_connected_slot`]). Dropping the plane (eviction) gives the slot back.
    pub slot: Option<Arc<tokio::sync::OwnedSemaphorePermit>>,
    /// The [`PlaneUse`] every live Store handle of this account shares; the registry keeps only
    /// this weak reference, so the use ends when the account's last handle drops.
    pub in_use: Arc<Mutex<std::sync::Weak<PlaneUse>>>,
}

impl UserPlane {
    /// Keep one user pool and its cache invalidation gate shared across Store clones.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            context_cache: Arc::new(Mutex::new(ContextCache::new(16 * 1024 * 1024))),
            context_gate: Arc::new(RwLock::new(())),
            migrated: Arc::new(AtomicBool::new(false)),
            last_use: Arc::new(AtomicU64::new(USE_SEQUENCE.fetch_add(1, Ordering::Relaxed))),
            slot: None,
            in_use: Arc::default(),
        }
    }

    /// Record that a Store handle was just made for this account.
    pub fn touch(&self) {
        self.last_use.store(
            USE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
            Ordering::Relaxed,
        );
    }

    /// The use a new Store handle of this account holds: the live one while any handle exists,
    /// otherwise a new one. Dropping the last handle drops it and wakes a slot waiter.
    pub fn handle_use(&self) -> Arc<PlaneUse> {
        let mut weak = self
            .in_use
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(live) = weak.upgrade() {
            return live;
        }
        let live = Arc::new(PlaneUse {
            queue: connected_slots(),
        });
        *weak = Arc::downgrade(&live);
        live
    }
}

/// API-SLOT-WAIT: held by every Store handle of one account plane and never by the registry,
/// so its drop is the moment the account's last handle went away and the plane became
/// evictable. It then wakes one request waiting for a slot, which evicts an idle plane once.
#[derive(Debug)]
pub struct PlaneUse {
    queue: Arc<SlotQueue>,
}

impl Drop for PlaneUse {
    fn drop(&mut self) {
        self.queue.plane_went_idle();
    }
}

static USE_SEQUENCE: AtomicU64 = AtomicU64::new(1);

/// Account databases that may hold open connections at once unless
/// `config/storage/storage-settings.json` `user_database_pools.max_connected` says otherwise.
pub const DEFAULT_MAX_CONNECTED_USERS: usize = 64;
/// The lowest accepted bound; below it ordinary concurrent work would evict itself.
pub const MIN_CONNECTED_USERS: usize = 8;
static MAX_CONNECTED_USERS: AtomicUsize = AtomicUsize::new(DEFAULT_MAX_CONNECTED_USERS);

/// Set the process-wide bound on connected account databases (read once at `Store::open`).
pub fn set_max_connected_users(limit: usize) {
    MAX_CONNECTED_USERS.store(limit.max(MIN_CONNECTED_USERS), Ordering::Relaxed);
}

/// The process-wide bound on connected account databases.
pub fn max_connected_users() -> usize {
    MAX_CONNECTED_USERS.load(Ordering::Relaxed)
}

/// Clients' groups of accounts that may be open at once unless
/// `config/storage/storage-settings.json` `account_database_pools.max_connected` says otherwise.
pub const DEFAULT_MAX_OPEN_GROUPS: usize = 16;
/// The accepted bounds. Each open group has up to [`SHARED_CONNECTIONS`] connections.
pub const OPEN_GROUPS: std::ops::RangeInclusive<usize> = 4..=64;
static MAX_OPEN_GROUPS: AtomicUsize = AtomicUsize::new(DEFAULT_MAX_OPEN_GROUPS);

/// Set how many clients' groups may be open at once (read once at `Store::open`).
pub fn set_max_open_groups(limit: usize) {
    MAX_OPEN_GROUPS.store(
        limit.clamp(*OPEN_GROUPS.start(), *OPEN_GROUPS.end()),
        Ordering::Relaxed,
    );
}

/// How many clients' groups of accounts may be open at once in this process.
pub fn max_open_groups() -> usize {
    MAX_OPEN_GROUPS.load(Ordering::Relaxed)
}

/// API-SLOT-WAIT: the account-database slots and the requests waiting for one. A request that
/// finds no free slot tries one eviction pass when it arrives, then waits in the semaphore's
/// first-come queue; another pass runs only when an account's last Store handle drops
/// ([`PlaneUse`]), the moment a plane can become evictable. Nothing polls the registry lock.
#[derive(Debug)]
pub struct SlotQueue {
    permits: Arc<tokio::sync::Semaphore>,
    waiters: AtomicUsize,
    idle: tokio::sync::Notify,
    /// Waits refused at their deadline (each answered 503), since the queue was made.
    timeouts: AtomicU64,
}

/// Counts one waiting request while it lives.
struct Waiting<'a>(&'a AtomicUsize);

impl<'a> Waiting<'a> {
    fn enter(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::AcqRel);
        Self(count)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl SlotQueue {
    /// A queue over `slots` slots.
    pub fn new(slots: usize) -> Arc<Self> {
        Arc::new(Self {
            permits: Arc::new(tokio::sync::Semaphore::new(slots)),
            waiters: AtomicUsize::new(0),
            idle: tokio::sync::Notify::new(),
            timeouts: AtomicU64::new(0),
        })
    }

    /// A free slot now, or `None`. While requests wait, released slots go to them first, so
    /// this never takes a slot ahead of the queue.
    pub fn try_take(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        self.permits.clone().try_acquire_owned().ok()
    }

    /// Free slots right now.
    pub fn available(&self) -> usize {
        self.permits.available_permits()
    }

    /// Requests waiting for a slot right now.
    pub fn waiting(&self) -> usize {
        self.waiters.load(Ordering::Acquire)
    }

    /// Waits refused at their deadline since the queue was made.
    pub fn timeouts(&self) -> u64 {
        self.timeouts.load(Ordering::Relaxed)
    }

    /// An account's last Store handle dropped: wake one waiter to run an eviction pass. Without
    /// waiters nothing happens; a wake with no waiter parked is kept for the next one.
    pub fn plane_went_idle(&self) {
        if self.waiting() > 0 {
            self.idle.notify_one();
        }
    }

    /// Take a slot: at once when one is free; otherwise run `free_one` (one eviction pass,
    /// true when it freed a slot) once, then wait in arrival order until a slot is released or
    /// `deadline` passes ([`Busy`]). `free_one` runs again only when a plane goes idle while
    /// this request waits; a pass that freed a slot passes the wake on, because several planes
    /// can go idle while one wake is pending.
    pub async fn take<F, Fut>(
        &self,
        deadline: tokio::time::Instant,
        mut free_one: F,
    ) -> std::result::Result<tokio::sync::OwnedSemaphorePermit, Busy>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = bool>,
    {
        if let Some(permit) = self.try_take() {
            return Ok(permit);
        }
        // Counted as waiting before the arrival pass: a plane that goes idle after this point
        // leaves a wake, and one that went idle before it is found by the pass.
        let _waiting = Waiting::enter(&self.waiters);
        free_one().await;
        let acquire = self.permits.clone().acquire_owned();
        tokio::pin!(acquire);
        let expiry = tokio::time::sleep_until(deadline);
        tokio::pin!(expiry);
        loop {
            tokio::select! {
                biased;
                permit = &mut acquire => return permit.map_err(|_| Busy),
                () = &mut expiry => {
                    self.timeouts.fetch_add(1, Ordering::Relaxed);
                    return Err(Busy);
                }
                () = self.idle.notified() => {
                    // Another waiter besides this one may need the next idle plane.
                    if free_one().await && self.waiting() > 1 {
                        self.idle.notify_one();
                    }
                }
            }
        }
    }
}

static CONNECTED_SLOTS: std::sync::OnceLock<Arc<SlotQueue>> = std::sync::OnceLock::new();

/// The process-wide account-database slots: `max_connected` of them, created on first use.
/// Settings are read before the first plane opens, so the size is the configured one.
pub fn connected_slots() -> Arc<SlotQueue> {
    CONNECTED_SLOTS
        .get_or_init(|| SlotQueue::new(max_connected_users()))
        .clone()
}

/// Take a free account-database slot without waiting, or `None` when all are held.
pub fn try_connected_slot() -> Option<tokio::sync::OwnedSemaphorePermit> {
    connected_slots().try_take()
}

/// How many account-database slots are free right now (diagnostics and tests).
pub fn free_connected_slots() -> usize {
    connected_slots().available()
}

/// Connections one per-account database may hold open; each connection is one OS thread, so
/// [`max_connected_users`] times this bounds the account threads in a process.
pub const DEFAULT_POOL_CONNECTIONS: u32 = 2;
/// The widest accepted account pool. The application database keeps its own fixed value.
pub const MAX_POOL_CONNECTIONS: u32 = 8;
static POOL_CONNECTIONS: AtomicU32 = AtomicU32::new(DEFAULT_POOL_CONNECTIONS);

/// Set connections per account database (read once at `Store::open`).
pub fn set_pool_connections(connections: u32) {
    POOL_CONNECTIONS.store(
        connections.clamp(1, MAX_POOL_CONNECTIONS),
        Ordering::Relaxed,
    );
}

/// Connections per account database.
pub fn pool_connections() -> u32 {
    POOL_CONNECTIONS.load(Ordering::Relaxed)
}

/// Seconds an idle account connection stays open before sqlx closes it.
pub const DEFAULT_IDLE_SECONDS: u64 = 5;
/// The longest accepted idle lifetime.
pub const MAX_IDLE_SECONDS: u64 = 60;
static IDLE_SECONDS: AtomicU64 = AtomicU64::new(DEFAULT_IDLE_SECONDS);

/// Set the idle lifetime of account connections (read once at `Store::open`).
pub fn set_idle_seconds(seconds: u64) {
    IDLE_SECONDS.store(seconds.clamp(1, MAX_IDLE_SECONDS), Ordering::Relaxed);
}

/// The idle lifetime of account connections in seconds.
pub fn idle_seconds() -> u64 {
    IDLE_SECONDS.load(Ordering::Relaxed)
}

/// Milliseconds a request may wait for a free account-database slot before it is refused.
pub const DEFAULT_CONNECT_WAIT_MS: u64 = 2_000;
/// The longest accepted wait.
pub const MAX_CONNECT_WAIT_MS: u64 = 10_000;
static CONNECT_WAIT_MS: AtomicU64 = AtomicU64::new(DEFAULT_CONNECT_WAIT_MS);

/// Set how long a request waits for a free account-database slot (read live).
pub fn set_connect_wait_ms(millis: u64) {
    CONNECT_WAIT_MS.store(millis.min(MAX_CONNECT_WAIT_MS), Ordering::Relaxed);
}

/// How long a request waits for a free account-database slot.
pub fn connect_wait_ms() -> u64 {
    CONNECT_WAIT_MS.load(Ordering::Relaxed)
}

/// Threads in the runtime's blocking pool (`process.max_blocking_threads`), recorded by `main`
/// when it builds the runtime; 0 until then. Reported only ([`in_force`]).
static MAX_BLOCKING_THREADS: AtomicUsize = AtomicUsize::new(0);

/// Record the blocking-pool size the runtime was built with.
pub fn set_max_blocking_threads(threads: usize) {
    MAX_BLOCKING_THREADS.store(threads, Ordering::Relaxed);
}

/// The storage bounds this process runs with (each read once at its start) and its container's
/// task limit (`null` when unlimited or unreadable): what the settings file said when the
/// process started, not what it says now. Read-only report for the administrator.
pub fn in_force() -> serde_json::Value {
    let tasks_max = std::fs::read_to_string("/sys/fs/cgroup/pids.max")
        .ok()
        .and_then(|text| text.trim().parse::<u64>().ok());
    let blocking = MAX_BLOCKING_THREADS.load(Ordering::Relaxed);
    serde_json::json!({
        "max_connected": max_connected_users(),
        "max_connections": pool_connections(),
        "idle_seconds": idle_seconds(),
        "connect_wait_ms": connect_wait_ms(),
        "max_blocking_threads": (blocking > 0).then_some(blocking),
        "tasks_max": tasks_max,
    })
}

/// The shared application database is one plane, not one per account, so its pool stays fixed.
const APPLICATION_CONNECTIONS: u32 = 8;
const APPLICATION_IDLE_SECONDS: u64 = 60;
/// The administrator's and the agent databases: shared by every account that uses them and
/// outside the account bound, so they keep their own fixed pool.
pub const SHARED_CONNECTIONS: u32 = 4;
const SHARED_IDLE_SECONDS: u64 = 5;

/// No account-database slot was free within [`connect_wait_ms`]: the request must retry rather
/// than open another connection past the bound. Host adapters map this to a retryable response.
#[derive(Debug)]
pub struct Busy;

impl std::fmt::Display for Busy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("account database capacity is busy; retry shortly")
    }
}

impl std::error::Error for Busy {}

/// Registered account databases that hold at least one open connection.
pub fn connected_users(states: &HashMap<String, UserPlane>) -> usize {
    states
        .values()
        .filter(|state| state.pool.size() > 0)
        .count()
}

/// CONNECTED-USER-BOUND: every SQLite connection holds an OS thread and an idle one lives
/// 5-10 s, so a pass that opens every account quickly (start-up, storage limits, an
/// administrator page listing every account) used to hold a thread per account and reach the
/// container's 1,024-task limit ("Resource temporarily unavailable"). Past `limit` connected
/// entries, the idle ones used longest ago are removed down to three quarters of it. A removed
/// pool closes its connections when its last handle drops (the caller drops the returned
/// planes after releasing the registry lock); the next visit reopens it. Like
/// [`retain_active_users`], entries with a live Store clone and the administrator are kept.
#[must_use]
pub fn evict_idle_connected(
    states: &mut HashMap<String, UserPlane>,
    limit: usize,
) -> Vec<UserPlane> {
    let connected = connected_users(states);
    if connected <= limit {
        return Vec::new();
    }
    evict_idle_to(states, limit * 3 / 4)
}

/// API-TASK-BOUND: remove idle planes until at most `target` hold a connection. The hard bound
/// needs no slack: a request that finds every slot live waits for one to go idle instead of
/// opening past the bound.
#[must_use]
pub fn evict_idle_to(states: &mut HashMap<String, UserPlane>, target: usize) -> Vec<UserPlane> {
    let connected = connected_users(states);
    if connected <= target {
        return Vec::new();
    }
    let mut idle: Vec<(u64, String)> = states
        .iter()
        .filter(|(id, state)| {
            *id != "admin" && state.pool.size() > 0 && Arc::strong_count(&state.context_gate) == 1
        })
        .map(|(id, state)| (state.last_use.load(Ordering::Relaxed), id.clone()))
        .collect();
    idle.sort_unstable();
    idle.into_iter()
        .take(connected - target)
        .filter_map(|(_, id)| states.remove(&id))
        .collect()
}

/// Drop registered planes that hold no connection and no live Store: they keep no thread,
/// only their [`UserPlane::slot`], which a waiting request needs. The administrator's plane is
/// kept. The next visit reopens the database (cheaply: its set-up is already recorded).
#[must_use]
pub fn release_disconnected(states: &mut HashMap<String, UserPlane>) -> Vec<UserPlane> {
    let idle: Vec<String> = states
        .iter()
        .filter(|(id, plane)| {
            *id != "admin" && plane.pool.size() == 0 && Arc::strong_count(&plane.context_gate) == 1
        })
        .map(|(id, _)| id.clone())
        .collect();
    idle.into_iter()
        .filter_map(|id| states.remove(&id))
        .collect()
}

/// A plane no Store handle holds (only the registry owns its gate), other than the
/// administrator's: the only kind a slot waiter may evict.
fn evictable(id: &str, plane: &UserPlane) -> bool {
    id != "admin" && Arc::strong_count(&plane.context_gate) == 1
}

/// Remove one idle plane chosen at random by `rng`, freeing its connections and its
/// [`UserPlane::slot`]; `None` when every connected plane is in use. Random, not least recently
/// used: when more accounts than slots are active on a steady rhythm (each polls every few
/// seconds), LRU evicts exactly the account needed next, so nearly every request paid an
/// eviction and a reopen and 300 users on 256 slots collapsed (measured 9.6-22.4 runs a
/// minute; work/unified-plan/storage-bound-cliff.md). A random victim keeps most requests on an
/// open database. Two passes under the registry write lock, no allocation and no sort.
#[must_use]
pub fn evict_random_idle(
    states: &mut HashMap<String, UserPlane>,
    rng: &mut impl rand::Rng,
) -> Option<UserPlane> {
    let count = states.iter().filter(|(id, p)| evictable(id, p)).count();
    if count == 0 {
        return None;
    }
    let pick = rng.gen_range(0..count);
    let id = states
        .iter()
        .filter(|(id, p)| evictable(id, p))
        .nth(pick)
        .map(|(id, _)| id.clone())?;
    states.remove(&id)
}

/// One eviction pass for a request waiting for a slot: give back the slots of planes that hold
/// no connection and no Store handle (they keep no thread), or, when there are none, evict one
/// idle plane chosen at random. The caller drops the returned planes after releasing the
/// registry lock; each one's slot is then free.
#[must_use]
pub fn free_one_slot(states: &mut HashMap<String, UserPlane>) -> Vec<UserPlane> {
    free_one_slot_with(states, &mut rand::thread_rng())
}

/// [`free_one_slot`] with the caller's random source (tests pass a seeded one).
#[must_use]
pub fn free_one_slot_with(
    states: &mut HashMap<String, UserPlane>,
    rng: &mut impl rand::Rng,
) -> Vec<UserPlane> {
    let mut freed = release_disconnected(states);
    RELEASED.fetch_add(freed.len() as u64, Ordering::Relaxed);
    if freed.is_empty() {
        if let Some(plane) = evict_random_idle(states, rng) {
            EVICTIONS.fetch_add(1, Ordering::Relaxed);
            freed.push(plane);
        }
    }
    freed
}

/// SLOT-COUNTERS: since this process started, planes evicted with connections by a slot
/// waiter, planes without connections released for one, and account databases opened again
/// after either (`note_reopen`). Read only by the administrator's Capacity answer.
static EVICTIONS: AtomicU64 = AtomicU64::new(0);
static RELEASED: AtomicU64 = AtomicU64::new(0);
static REOPENS: AtomicU64 = AtomicU64::new(0);

/// Count one account database opened again after its plane was evicted or released.
pub fn note_reopen() {
    REOPENS.fetch_add(1, Ordering::Relaxed);
}

/// This process's slot counters (SLOT-COUNTERS) and the slot queue now: slots open, requests
/// waiting, and waits refused with 503 at `connect_wait_ms` since start; the kept-copy cache's
/// counters (`kept_copies`, [`crate::cache::kept_counters`]); `at` is when read.
pub fn counters() -> serde_json::Value {
    let queue = connected_slots();
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    serde_json::json!({
        "evictions": EVICTIONS.load(Ordering::Relaxed),
        "released": RELEASED.load(Ordering::Relaxed),
        "reopens": REOPENS.load(Ordering::Relaxed),
        "open": max_connected_users().saturating_sub(queue.available()),
        "waiting": queue.waiting(),
        "wait_timeouts": queue.timeouts(),
        // KEPT-COPIES: the counter-checked document cache, beside the slot counters.
        "kept_copies": crate::cache::kept_counters(),
        // DICTIONARY-BOUND: loaded compression dictionaries against their budget.
        "dictionaries": crate::dictionary::counters(),
        // LONG-CHATS stage 0: run-input save and read costs.
        "run_input": crate::recovery::run_input_counters(),
        "at": at,
    })
}

/// Registered user databases kept before idle ones are dropped. An idle entry holds no
/// connection (pools keep none idle), so keeping many is cheap; dropping one makes the next
/// visit reopen it, rerun its schema statements and recheck its migration markers.
pub const MAX_USER_PLANES: usize = 4096;

/// INACTIVE-USER-HANDLES: past [`MAX_USER_PLANES`] entries, drop idle ones until three
/// quarters remain, not every idle one at once (that made every scheduler pass reopen the
/// databases of accounts it had just visited). The gate's sole owner is the registry only
/// when no Store clone can still use this user. Never evict active gates or close their
/// pools; that would split context invalidation synchronization.
pub fn retain_active_users(states: &mut HashMap<String, UserPlane>) {
    if states.len() < MAX_USER_PLANES {
        return;
    }
    let excess = states.len() - MAX_USER_PLANES * 3 / 4;
    let idle: Vec<String> = states
        .iter()
        .filter(|(id, state)| *id != "admin" && Arc::strong_count(&state.context_gate) == 1)
        .map(|(id, _)| id.clone())
        .take(excess)
        .collect();
    for id in idle {
        states.remove(&id);
    }
}

#[cfg(test)]
mod registry_tests {
    use super::*;

    fn planes(count: usize) -> HashMap<String, UserPlane> {
        (0..count)
            .map(|i| {
                let pool = SqlitePool::connect_lazy("sqlite::memory:").unwrap();
                (format!("user-{i}"), UserPlane::new(pool))
            })
            .collect()
    }

    #[tokio::test]
    async fn connected_accounts_stay_under_the_bound_oldest_idle_first() {
        let root = tempfile::tempdir().unwrap();
        let mut states = HashMap::new();
        // One acquired connection per pool, held for the whole test: an idle connection closes
        // after a few seconds, and on a loaded test machine that made the count below depend on
        // timing. Holding one keeps every pool connected; whether a plane counts as idle for
        // eviction is decided by its context gate, not by these connections.
        let mut held = Vec::new();
        for i in 0..12 {
            let pool = open_pool(
                &root.path().join(format!("user_data/u{i}/u{i}.db")),
                true,
                true,
            )
            .await
            .unwrap();
            held.push(pool.acquire().await.unwrap());
            states.insert(format!("u{i}"), UserPlane::new(pool));
        }
        let admin = open_pool(&root.path().join("user_data/admin/admin.db"), true, true)
            .await
            .unwrap();
        held.push(admin.acquire().await.unwrap());
        states.insert("admin".to_owned(), UserPlane::new(admin));
        // u0 is in use by a Store clone; u1 was selected most recently.
        let in_use = states["u0"].clone();
        states["u1"].touch();
        assert_eq!(connected_users(&states), 13);
        // At or under the bound nothing goes.
        assert!(evict_idle_connected(&mut states, 13).is_empty());
        let removed = evict_idle_connected(&mut states, 8);
        // Down to three quarters of the bound: 13 - 6 = 7 removed.
        assert_eq!(removed.len(), 7);
        assert_eq!(connected_users(&states), 6);
        for kept in ["admin", "u0", "u1"] {
            assert!(states.contains_key(kept), "{kept} must stay");
        }
        // The oldest idle entries went first.
        for gone in ["u2", "u3", "u4", "u5", "u6", "u7", "u8"] {
            assert!(!states.contains_key(gone), "{gone} should be evicted first");
        }
        drop(in_use);
        drop(removed);
        drop(held);
    }

    #[tokio::test]
    async fn a_set_up_file_is_remembered_and_a_replaced_one_is_set_up_again() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("user_data/u1/u1.db");
        let pool = open_pool(&path, true, true).await.unwrap();
        // A file system without creation times is never remembered: every open sets up.
        let Some(key) = set_up_key(&path) else {
            return;
        };
        assert!(!is_set_up(&key));
        mark_set_up(key.clone());
        assert!(is_set_up(&key));
        pool.close().await;
        // Reconnecting a remembered file keeps its schema without running the set-up.
        let again = connect_pool(&path, true, true).await.unwrap();
        let open: i64 = sqlx::query_scalar("SELECT count(*) FROM run_index")
            .fetch_one(&again)
            .await
            .unwrap();
        assert_eq!(open, 0);
        again.close().await;
        // A replaced or restored file is another file: it is set up again.
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        let fresh = open_pool(&path, true, true).await.unwrap();
        let replaced = set_up_key(&path).unwrap();
        assert_ne!(replaced, key);
        assert!(!is_set_up(&replaced));
        fresh.close().await;
    }

    /// #765: both first openings of a new database succeed, whichever turns it to WAL.
    #[tokio::test]
    async fn two_first_openings_of_one_file_both_succeed() {
        let root = tempfile::tempdir().unwrap();
        for n in 0..100 {
            let path = root.path().join(format!("new-{n}/new.db"));
            let (one, two) = tokio::join!(
                connect_pool_body(&path, false, false, None),
                connect_pool_body(&path, false, false, None)
            );
            close_pool(&one.unwrap()).await;
            close_pool(&two.unwrap()).await;
        }
    }

    #[tokio::test]
    async fn a_connection_on_its_way_back_is_closed_too() {
        let mut tested = 0;
        for _ in 0..20 {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("db/app.db");
            let pool = connect_pool(&path, true, false).await.unwrap();
            let mut connection = pool.acquire().await.unwrap();
            // Past the pool's check, before it is idle again: `Pool::close` alone leaves it open.
            let mut back = Box::pin(connection.return_to_pool());
            tokio::select! { biased; () = &mut back => continue, () = std::future::ready(()) => {} }
            let back = tokio::spawn(back);
            close_pool(&pool).await;
            back.await.unwrap();
            assert_eq!(pool.size(), 0);
            tested += 1;
        }
        assert!(tested > 0, "every connection was back at once");
    }

    #[test]
    fn the_bound_never_goes_below_its_floor() {
        set_max_connected_users(1);
        assert_eq!(max_connected_users(), MIN_CONNECTED_USERS);
        set_max_connected_users(DEFAULT_MAX_CONNECTED_USERS);
        assert_eq!(max_connected_users(), DEFAULT_MAX_CONNECTED_USERS);
    }

    #[tokio::test]
    async fn only_per_account_pools_take_the_account_width() {
        let root = tempfile::tempdir().unwrap();
        let width = |path: &str| {
            let path = root.path().join(path);
            // Account and administrator databases carry events and runs; agent ones neither.
            let user = path.starts_with(root.path().join("user_data"));
            async move {
                let pool = open_pool(&path, user, user).await.unwrap();
                let width = pool.options().get_max_connections();
                pool.close().await;
                width
            }
        };
        // Only Store::open (root crate) sets the account width, so this binary keeps the default.
        assert_eq!(width("user_data/u1/u1.db").await, DEFAULT_POOL_CONNECTIONS);
        // The administrator's and the agent databases are shared and keep their fixed 4.
        assert_eq!(width("user_data/admin/admin.db").await, SHARED_CONNECTIONS);
        assert_eq!(width("agent_data/a1/a1.db").await, SHARED_CONNECTIONS);
        assert_eq!(
            width("agent_data/shared_default/shared_default.db").await,
            SHARED_CONNECTIONS
        );
    }

    /// Yields this test's single-thread runtime until `done`, at most [`YIELDS`] times. A
    /// spawned waiter runs at the first yield, so this counts scheduler turns, never time: a
    /// loaded machine cannot make it give up early.
    async fn until(mut done: impl FnMut() -> bool, what: &str) {
        for _ in 0..YIELDS {
            if done() {
                return;
            }
            tokio::task::yield_now().await;
        }
        assert!(done(), "{what}");
    }

    /// Scheduler turns [`until`] allows; one or two suffice.
    const YIELDS: usize = 1000;

    /// Wait until `queue` counts `n` waiters.
    async fn until_waiting(queue: &SlotQueue, n: usize) {
        until(|| queue.waiting() == n, &format!("expected {n} waiters")).await;
    }

    fn deadline(millis: u64) -> tokio::time::Instant {
        tokio::time::Instant::now() + std::time::Duration::from_millis(millis)
    }

    /// A deadline no test reaches: these tests decide by wakes, not by the clock.
    const NEVER_MS: u64 = 3_600_000;

    #[tokio::test]
    async fn slot_waiters_are_served_first_come_without_polling() {
        let queue = SlotQueue::new(1);
        let held = queue.try_take().unwrap();
        let passes = Arc::new(AtomicUsize::new(0));
        let waiter = |queue: Arc<SlotQueue>, passes: Arc<AtomicUsize>| {
            tokio::spawn(async move {
                queue
                    .take(deadline(NEVER_MS), || {
                        passes.fetch_add(1, Ordering::SeqCst);
                        async { false }
                    })
                    .await
            })
        };
        let first = waiter(queue.clone(), passes.clone());
        until_waiting(&queue, 1).await;
        let second = waiter(queue.clone(), passes.clone());
        until_waiting(&queue, 2).await;
        // Each waiter ran one eviction pass on arrival and none while it waits.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert_eq!(passes.load(Ordering::SeqCst), 2);
        // A new arrival cannot take a released slot ahead of the queue.
        drop(held);
        assert!(queue.try_take().is_none());
        let first = first
            .await
            .unwrap()
            .expect("the first waiter gets the slot");
        assert!(!second.is_finished());
        drop(first);
        let _ = second.await.unwrap().expect("then the second");
        assert_eq!(queue.waiting(), 0);
        assert_eq!(queue.available(), 1);
    }

    #[tokio::test]
    async fn a_plane_going_idle_wakes_a_waiter_to_evict_it() {
        let queue = SlotQueue::new(1);
        // The slot held by an idle plane in a registry; evicting it frees the slot.
        let registry = Arc::new(Mutex::new(Some(queue.try_take().unwrap())));
        let idle = Arc::new(AtomicBool::new(false));
        let passes = Arc::new(AtomicUsize::new(0));
        let waiter = {
            let (queue, registry, idle, passes) = (
                queue.clone(),
                registry.clone(),
                idle.clone(),
                passes.clone(),
            );
            tokio::spawn(async move {
                queue
                    .take(deadline(NEVER_MS), || {
                        passes.fetch_add(1, Ordering::SeqCst);
                        let freed = idle.load(Ordering::SeqCst)
                            && registry.lock().unwrap().take().is_some();
                        async move { freed }
                    })
                    .await
            })
        };
        until_waiting(&queue, 1).await;
        // The arrival pass found the plane still in use.
        assert_eq!(passes.load(Ordering::SeqCst), 1);
        idle.store(true, Ordering::SeqCst);
        queue.plane_went_idle();
        until(|| waiter.is_finished(), "woken by the idle plane").await;
        let permit = waiter.await.unwrap().expect("a slot");
        assert!(passes.load(Ordering::SeqCst) >= 2);
        drop(permit);
        assert_eq!(queue.waiting(), 0);
        assert_eq!(queue.available(), 1);
    }

    #[tokio::test]
    async fn a_waiter_is_refused_busy_at_its_deadline() {
        let queue = SlotQueue::new(1);
        let _held = queue.try_take().unwrap();
        let refused = queue.take(deadline(50), || async { false }).await;
        assert!(matches!(refused, Err(Busy)));
        assert_eq!(queue.waiting(), 0);
        assert_eq!(queue.timeouts(), 1);
    }

    #[tokio::test]
    async fn handles_of_one_account_share_one_use() {
        let plane = UserPlane::new(SqlitePool::connect_lazy("sqlite::memory:").unwrap());
        let first = plane.handle_use();
        let second = plane.handle_use();
        assert!(Arc::ptr_eq(&first, &second));
        drop((first, second));
        // The registry's weak reference does not keep the use alive.
        assert!(plane.in_use.lock().unwrap().upgrade().is_none());
        let again = plane.handle_use();
        assert_eq!(Arc::strong_count(&again), 1);
    }

    /// Accounts reached in a fixed cycle, more accounts than slots, each miss evicting through
    /// [`evict_random_idle`] with every slot held by a plane: the bound is never passed and a
    /// steady share of visits finds its database open. Floor 50 %: with 20 accounts on 16
    /// slots a random victim keeps about 62 % (the lowest of 300 simulated seeds 60 %), while
    /// least-recently-used eviction keeps 0 % on this pattern, the cliff this replaces.
    #[tokio::test]
    async fn a_cyclic_pattern_over_more_accounts_than_slots_keeps_a_hit_floor() {
        use rand::SeedableRng;
        const SLOTS: usize = 16;
        const ACCOUNTS: usize = 20;
        const ROUNDS: usize = 200;
        let queue = SlotQueue::new(SLOTS);
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);
        let mut states = HashMap::new();
        let mut hits = 0;
        for _ in 0..ROUNDS {
            for account in 0..ACCOUNTS {
                let id = format!("user-{account}");
                if states.contains_key(&id) {
                    hits += 1;
                    continue;
                }
                let permit = match queue.try_take() {
                    Some(permit) => permit,
                    None => {
                        let evicted = evict_random_idle(&mut states, &mut rng);
                        assert!(
                            evicted.is_some(),
                            "a full registry of idle planes gives way"
                        );
                        drop(evicted);
                        queue.try_take().expect("the evicted plane's slot")
                    }
                };
                let mut plane =
                    UserPlane::new(SqlitePool::connect_lazy("sqlite::memory:").unwrap());
                plane.slot = Some(Arc::new(permit));
                states.insert(id, plane);
                assert!(states.len() <= SLOTS, "the bound is never passed");
                assert_eq!(states.len() + queue.available(), SLOTS);
            }
        }
        let rate = hits as f64 / (ROUNDS * ACCOUNTS) as f64;
        assert!(rate >= 0.5, "hit rate {rate}");
    }

    /// A plane some Store handle still holds is never chosen, whatever the random draw; the
    /// administrator's is never chosen either.
    #[tokio::test]
    async fn a_plane_with_a_live_handle_is_never_evicted() {
        use rand::SeedableRng;
        for seed in 0..50 {
            let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
            let mut states = planes(3);
            states.insert(
                "admin".to_owned(),
                UserPlane::new(SqlitePool::connect_lazy("sqlite::memory:").unwrap()),
            );
            let held = (states["user-0"].clone(), states["user-2"].clone());
            let evicted = evict_random_idle(&mut states, &mut rng).expect("user-1 is idle");
            assert!(states.contains_key("user-0") && states.contains_key("user-2"));
            assert!(!states.contains_key("user-1"));
            assert!(evict_random_idle(&mut states, &mut rng).is_none());
            assert!(states.contains_key("admin"));
            drop((held, evicted));
        }
    }

    #[tokio::test]
    async fn slot_passes_are_counted() {
        let before = counters();
        let mut states = planes(1);
        // A plane holding no connection is released, not evicted.
        let freed = free_one_slot(&mut states);
        assert_eq!(freed.len(), 1);
        let after = counters();
        // Other tests share the process counters: they only ever grow.
        assert!(after["released"].as_u64() >= Some(before["released"].as_u64().unwrap() + 1));
        drop(freed);
        note_reopen();
        assert!(counters()["reopens"].as_u64() > before["reopens"].as_u64());
    }

    #[tokio::test]
    async fn the_next_admission_number_is_read_from_an_index() {
        let root = tempfile::tempdir().unwrap();
        let pool = open_pool(&root.path().join("user_data/u1/u1.db"), true, true)
            .await
            .unwrap();
        // The subquery of the engine's run_index upsert, word for word.
        let plan: Vec<String> =
            sqlx::query("EXPLAIN QUERY PLAN SELECT COALESCE(MAX(enqueue_seq),0)+1 FROM run_index")
                .fetch_all(&pool)
                .await
                .unwrap()
                .iter()
                .map(|row| row.get::<String, _>("detail"))
                .collect();
        assert!(
            plan.iter().any(|step| step.contains("run_index_enqueue")),
            "{plan:?}"
        );
    }

    #[tokio::test]
    async fn registry_keeps_idle_users_below_the_limit() {
        let mut states = planes(1000);
        retain_active_users(&mut states);
        assert_eq!(states.len(), 1000);
    }
}

/// Open the Model Catalog's database: `docs`, its own audit `events` (catalog changes record
/// who changed what there, beside the records), the `plain_revisions` counters of the catalog
/// and the platform roster, and its data key.
pub async fn open_models_pool(
    path: &Path,
    codec: &crate::codec::Codec,
) -> Result<(SqlitePool, crate::codec::ModelCipher)> {
    let pool = open_pool(path, false, false).await?;
    sqlx::query("CREATE TABLE IF NOT EXISTS events(seq INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL, kind TEXT NOT NULL, payload BLOB NOT NULL)")
        .execute(&pool)
        .await?;
    crate::revisions::install_app(&pool).await?;
    let cipher = crate::codec::initialize_model_key(&pool, codec, "catalog").await?;
    Ok((pool, cipher))
}

/// Open one account's own model database (`user_data/<uid>/models.db`): `docs`, the same
/// `plain_revisions` counters as the Model Catalog (its `model_catalog` row moves with the
/// account's model partition), and its own data key bound to the scope `user:<uid>`, so a
/// record sealed for one account opens neither with another account's key nor the catalog's.
pub async fn open_user_models_pool(
    path: &Path,
    codec: &crate::codec::Codec,
    user: &str,
) -> Result<(SqlitePool, crate::codec::ModelCipher)> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let pool = open_pool(path, false, false).await?;
    crate::revisions::install_app(&pool).await?;
    let cipher = crate::codec::initialize_model_key(&pool, codec, &format!("user:{user}")).await?;
    Ok((pool, cipher))
}
