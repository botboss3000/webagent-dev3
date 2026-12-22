//! `dispatch_work`: one plain row per piece of account work the scheduler's own-work steps act
//! on (docs/dispatch-work.md). A row says only *whether* there is something to look at and
//! from when (`due_at`, unix seconds; 0 = now): a kind and a key (a run id, a loop command's
//! sequence number, a document key). It holds no content and no permission, and decides
//! nothing a visit may do.
//!
//! Rows are kept in the same transaction as the work: SQLite triggers on `run_index`,
//! `loop_commands` and the `docs` key ranges, so every writer is covered, and one explicit
//! write for the follow-up ledger, whose state is encrypted ([`set_ledger`]).
//!
//! Every trigger statement is a `DELETE` followed by a plain `INSERT` of constant or
//! `COALESCE`d values, so no statement inside a trigger can raise a constraint error, whatever
//! conflict policy the writer's own statement uses: a trigger never fails the write.
//!
//! Release 1 (broker task dispatch-work-table-1): the table is written and compared with the
//! scheduler's plain read ([`compare`]). Release 2 (dispatch-work-table-2): [`due`] can decide
//! whether the scheduler visits an account, behind `scheduler.dispatch_work_source` (off by
//! default: the plain read still decides).
use anyhow::Result;
use sqlx::SqlitePool;

/// The `run_index` statuses the scheduler's pass acts on, as one SQL list: the engine's run
/// reads and this module's triggers use the same text, so they cannot drift apart.
#[macro_export]
macro_rules! scheduler_statuses {
    () => {
        "('queued','waiting_approval','parked','paused')"
    };
}

/// Key prefix of a session's queued-message marker (the chat storage writes it).
pub const MESSAGE_QUEUED: &str = "message_queued:";
/// Key prefix of a staged background notice (the chat storage writes it).
pub const NOTICE: &str = "background_notice:";
/// Key prefix of a session's follow-up ledger (the chat crate writes it).
pub const LEDGER: &str = "followup_queue:";

/// The kinds, in the order [`compare`] and the loop counters report them.
pub const KINDS: [&str; 5] = ["run", "command", "messages", "notice", "followup"];

/// Table, index and triggers; every statement is idempotent. Trigger names carry `v1`: a later
/// change adds new names and drops these.
const SCHEMA: [&str; 12] = [
    "CREATE TABLE IF NOT EXISTS dispatch_work(kind TEXT NOT NULL,key TEXT NOT NULL,due_at INTEGER NOT NULL,PRIMARY KEY(kind,key)) WITHOUT ROWID",
    "CREATE INDEX IF NOT EXISTS dispatch_work_due ON dispatch_work(due_at)",
    concat!("CREATE TRIGGER IF NOT EXISTS dispatch_work_v1_run_insert AFTER INSERT ON run_index
    WHEN NEW.status IN ", scheduler_statuses!(), " BEGIN
    DELETE FROM dispatch_work WHERE kind='run' AND key=COALESCE(NEW.id,'');
    INSERT INTO dispatch_work(kind,key,due_at) VALUES('run',COALESCE(NEW.id,''),0); END"),
    concat!("CREATE TRIGGER IF NOT EXISTS dispatch_work_v1_run_due AFTER UPDATE OF status ON run_index
    WHEN NEW.status IN ", scheduler_statuses!(), " AND OLD.status IS NOT NEW.status BEGIN
    DELETE FROM dispatch_work WHERE kind='run' AND key=COALESCE(NEW.id,'');
    INSERT INTO dispatch_work(kind,key,due_at) VALUES('run',COALESCE(NEW.id,''),0); END"),
    concat!("CREATE TRIGGER IF NOT EXISTS dispatch_work_v1_run_done AFTER UPDATE OF status ON run_index
    WHEN NEW.status NOT IN ", scheduler_statuses!(), " AND OLD.status IS NOT NEW.status BEGIN
    DELETE FROM dispatch_work WHERE kind='run' AND key=COALESCE(NEW.id,''); END"),
    "CREATE TRIGGER IF NOT EXISTS dispatch_work_v1_run_delete AFTER DELETE ON run_index BEGIN
    DELETE FROM dispatch_work WHERE kind='run' AND key=COALESCE(OLD.id,''); END",
    "CREATE TRIGGER IF NOT EXISTS dispatch_work_v1_command_insert AFTER INSERT ON loop_commands
    WHEN NEW.acknowledged_at IS NULL BEGIN
    DELETE FROM dispatch_work WHERE kind='command' AND key=CAST(NEW.seq AS TEXT);
    INSERT INTO dispatch_work(kind,key,due_at) VALUES('command',CAST(NEW.seq AS TEXT),0); END",
    "CREATE TRIGGER IF NOT EXISTS dispatch_work_v1_command_ack AFTER UPDATE OF acknowledged_at ON loop_commands
    WHEN NEW.acknowledged_at IS NOT NULL BEGIN
    DELETE FROM dispatch_work WHERE kind='command' AND key=CAST(NEW.seq AS TEXT); END",
    "CREATE TRIGGER IF NOT EXISTS dispatch_work_v1_command_delete AFTER DELETE ON loop_commands BEGIN
    DELETE FROM dispatch_work WHERE kind='command' AND key=CAST(OLD.seq AS TEXT); END",
    "CREATE TRIGGER IF NOT EXISTS dispatch_work_v1_messages_insert AFTER INSERT ON docs
    WHEN NEW.key >= 'message_queued:' AND NEW.key < 'message_queued;' BEGIN
    DELETE FROM dispatch_work WHERE kind='messages' AND key=NEW.key;
    INSERT INTO dispatch_work(kind,key,due_at) VALUES('messages',COALESCE(NEW.key,''),0); END",
    "CREATE TRIGGER IF NOT EXISTS dispatch_work_v1_notice_insert AFTER INSERT ON docs
    WHEN NEW.key >= 'background_notice:' AND NEW.key < 'background_notice;' BEGIN
    DELETE FROM dispatch_work WHERE kind='notice' AND key=NEW.key;
    INSERT INTO dispatch_work(kind,key,due_at) VALUES('notice',COALESCE(NEW.key,''),0); END",
    "CREATE TRIGGER IF NOT EXISTS dispatch_work_v1_docs_delete AFTER DELETE ON docs
    WHEN (OLD.key >= 'message_queued:' AND OLD.key < 'message_queued;')
    OR (OLD.key >= 'background_notice:' AND OLD.key < 'background_notice;')
    OR (OLD.key >= 'followup_queue:' AND OLD.key < 'followup_queue;') BEGIN
    DELETE FROM dispatch_work WHERE kind IN ('messages','notice','followup') AND key=OLD.key; END",
];

/// Names of the triggers [`SCHEMA`] creates (tests check they exist after open).
pub const TRIGGERS: [&str; 10] = [
    "dispatch_work_v1_run_insert",
    "dispatch_work_v1_run_due",
    "dispatch_work_v1_run_done",
    "dispatch_work_v1_run_delete",
    "dispatch_work_v1_command_insert",
    "dispatch_work_v1_command_ack",
    "dispatch_work_v1_command_delete",
    "dispatch_work_v1_messages_insert",
    "dispatch_work_v1_notice_insert",
    "dispatch_work_v1_docs_delete",
];

/// Rows for work that existed before the table: written only when the table is created.
/// Every existing follow-up ledger is taken as due (its state is encrypted); its next write
/// through [`set_ledger`] corrects the row.
const BACKFILL: [&str; 5] = [
    concat!("INSERT OR IGNORE INTO dispatch_work(kind,key,due_at) SELECT 'run',id,0 FROM run_index WHERE id IS NOT NULL AND status IN ", scheduler_statuses!(), ""),
    "INSERT OR IGNORE INTO dispatch_work(kind,key,due_at) SELECT 'command',CAST(seq AS TEXT),0 FROM loop_commands WHERE acknowledged_at IS NULL",
    "INSERT OR IGNORE INTO dispatch_work(kind,key,due_at) SELECT 'messages',key,0 FROM docs WHERE key >= 'message_queued:' AND key < 'message_queued;'",
    "INSERT OR IGNORE INTO dispatch_work(kind,key,due_at) SELECT 'notice',key,0 FROM docs WHERE key >= 'background_notice:' AND key < 'background_notice;'",
    "INSERT OR IGNORE INTO dispatch_work(kind,key,due_at) SELECT 'followup',key,0 FROM docs WHERE key >= 'followup_queue:' AND key < 'followup_queue;'",
];

/// Create the table, its index and triggers in one transaction, and fill it from existing work
/// when the table did not exist yet. Idempotent. Needs `run_index`, `loop_commands` and `docs`.
/// Returns whether the table was created (and backfilled) now.
pub async fn install(pool: &SqlitePool) -> Result<bool> {
    // The common case reads only: four loops and the API open the same account files at start,
    // and a write lock is taken only when something is missing.
    let present: i64 = sqlx::query_scalar(&present_sql()).fetch_one(pool).await?;
    if present == i64::try_from(TRIGGERS.len() + 2).unwrap_or(i64::MAX) {
        return Ok(false);
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let existed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='dispatch_work')",
    )
    .fetch_one(&mut *tx)
    .await?;
    // One `sqlx::query` per statement: `raw_sql` on a transaction is not provably `Send` in
    // the futures that open account databases.
    for statement in SCHEMA {
        sqlx::query(statement).execute(&mut *tx).await?;
    }
    if !existed {
        for statement in BACKFILL {
            sqlx::query(statement).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    Ok(!existed)
}

/// How many of the table, its index and its triggers exist (all: `TRIGGERS.len() + 2`).
fn present_sql() -> String {
    let names = TRIGGERS
        .iter()
        .map(|name| format!("'{name}'"))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "SELECT COUNT(*) FROM sqlite_master WHERE (type='table' AND name='dispatch_work') \
         OR (type='index' AND name='dispatch_work_due') OR (type='trigger' AND name IN ({names}))"
    )
}

static INSTALL_ERRORS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Failed [`install_or_count`] calls in this process (loop counters `dispatch_work.table`).
pub fn install_errors() -> u64 {
    INSTALL_ERRORS.load(std::sync::atomic::Ordering::Relaxed)
}

/// [`install`] at account open. Release 1 only observes, so a failure never stops the account
/// from opening: it logs one warning, is counted, and the comparison then counts read errors.
pub async fn install_or_count(pool: &SqlitePool) {
    if let Err(error) = install(pool).await {
        INSTALL_ERRORS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        tracing::warn!(%error, "dispatch_work table not installed; the account opens without it");
    }
}

/// The follow-up ledger `key`'s row, in the ledger writer's transaction: due now while the
/// ledger is not idle, removed when it is.
pub fn set_ledger<'t, 'c: 't>(
    tx: &'t mut sqlx::Transaction<'c, sqlx::Sqlite>,
    key: &'t str,
    busy: bool,
) -> impl std::future::Future<Output = Result<()>> + Send + use<'t, 'c> {
    async move {
        sqlx::query("DELETE FROM dispatch_work WHERE kind='followup' AND key=?")
            .bind(key)
            .execute(&mut **tx)
            .await?;
        if busy {
            sqlx::query("INSERT INTO dispatch_work(kind,key,due_at) VALUES('followup',?,0)")
                .bind(key)
                .execute(&mut **tx)
                .await?;
        }
        Ok(())
    }
}

/// Per kind ([`KINDS`] order): (the scheduler's plain read finds it, the table has a row due by
/// `now`). One statement. For `followup` the plain read counts any ledger, the table only a
/// ledger that is not idle, so (true, false) there is expected for an idle ledger.
pub fn compare(
    pool: &SqlitePool,
    now: i64,
) -> impl std::future::Future<Output = Result<[(bool, bool); 5]>> + Send + '_ {
    // An explicit `Send` future: the scheduler awaits it inside its spawned pass, and a leaked
    // async-fn type from another crate is not proved `Send` for every lifetime there.
    async move {
        let row: (bool, bool, bool, bool, bool, bool, bool, bool, bool, bool) =
            sqlx::query_as(COMPARE).bind(now).fetch_one(pool).await?;
        Ok([
            (row.0, row.5),
            (row.1, row.6),
            (row.2, row.7),
            (row.3, row.8),
            (row.4, row.9),
        ])
    }
}

/// Whether the account has a row due by `now` (`due_at <= now`), for the scheduler's visit
/// decision. `None` when the table, its index or a trigger is missing (an install that failed
/// or was undone): the caller then uses the plain read. One statement; a missing table is an
/// error, which the caller treats the same way. Never decides anything a visit may do.
pub fn due(
    pool: &SqlitePool,
    now: i64,
) -> impl std::future::Future<Output = Result<Option<bool>>> + Send + '_ {
    async move {
        let sql = format!(
            "SELECT ({})={}, EXISTS(SELECT 1 FROM dispatch_work WHERE due_at<=?1)",
            present_sql(),
            TRIGGERS.len() + 2
        );
        let (complete, due): (bool, bool) = sqlx::query_as(&sql).bind(now).fetch_one(pool).await?;
        Ok(complete.then_some(due))
    }
}

/// [`compare`]'s statement.
const COMPARE: &str = concat!(
    "SELECT EXISTS(SELECT 1 FROM run_index WHERE status IN ",
    scheduler_statuses!(),
    "),
        EXISTS(SELECT 1 FROM loop_commands WHERE acknowledged_at IS NULL),
        EXISTS(SELECT 1 FROM docs WHERE key >= 'message_queued:' AND key < 'message_queued;'),
        EXISTS(SELECT 1 FROM docs WHERE key >= 'background_notice:' AND key < 'background_notice;'),
        EXISTS(SELECT 1 FROM docs WHERE key >= 'followup_queue:' AND key < 'followup_queue;'),
        EXISTS(SELECT 1 FROM dispatch_work WHERE kind='run' AND due_at<=?1),
        EXISTS(SELECT 1 FROM dispatch_work WHERE kind='command' AND due_at<=?1),
        EXISTS(SELECT 1 FROM dispatch_work WHERE kind='messages' AND due_at<=?1),
        EXISTS(SELECT 1 FROM dispatch_work WHERE kind='notice' AND due_at<=?1),
        EXISTS(SELECT 1 FROM dispatch_work WHERE kind='followup' AND due_at<=?1)"
);

#[cfg(test)]
mod tests {
    use super::*;

    async fn account() -> (tempfile::TempDir, SqlitePool) {
        let root = tempfile::tempdir().unwrap();
        let pool = crate::pool::open_pool(&root.path().join("user_data/u1/u1.db"), true, true)
            .await
            .unwrap();
        (root, pool)
    }

    async fn rows(pool: &SqlitePool) -> Vec<(String, String, i64)> {
        sqlx::query_as("SELECT kind,key,due_at FROM dispatch_work ORDER BY kind,key")
            .fetch_all(pool)
            .await
            .unwrap()
    }

    fn row(kind: &str, key: &str) -> (String, String, i64) {
        (kind.to_owned(), key.to_owned(), 0)
    }

    /// Every statement names the key ranges with exactly these prefixes (and `;`, the
    /// character after `:`, as the range end), so the SQL cannot drift from the constants.
    #[test]
    fn the_sql_uses_the_prefix_constants() {
        let (schema, backfill) = (SCHEMA.join(";"), BACKFILL.join(";"));
        for prefix in [MESSAGE_QUEUED, NOTICE, LEDGER] {
            let start = format!("'{prefix}'");
            let end = format!("'{};'", prefix.trim_end_matches(':'));
            for (name, sql) in [
                ("schema", schema.as_str()),
                ("backfill", backfill.as_str()),
                ("compare", COMPARE),
            ] {
                if name == "schema" && prefix == LEDGER {
                    // Ledger rows are written explicitly; only their deletion is a trigger.
                    assert_eq!(sql.matches(&start).count(), 1, "{name} {prefix}");
                    continue;
                }
                assert!(
                    sql.contains(&start) && sql.contains(&end),
                    "{name} {prefix}"
                );
            }
        }
        let stems = ["message_queued", "background_notice", "followup_queue"];
        for sql in [schema.as_str(), backfill.as_str(), COMPARE] {
            for quoted in sql.split('\'').skip(1).step_by(2) {
                if let Some(stem) = stems.iter().find(|stem| quoted.starts_with(*stem)) {
                    assert!(
                        quoted == format!("{stem}:") || quoted == format!("{stem};"),
                        "{quoted}"
                    );
                }
            }
        }
    }

    /// The table and every trigger exist after an account database is opened, and installing
    /// again changes nothing.
    #[tokio::test]
    async fn the_table_and_its_triggers_exist_after_open() {
        let (_root, pool) = account().await;
        let names: Vec<String> =
            sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type='trigger' AND name LIKE 'dispatch_work_%' ORDER BY name")
                .fetch_all(&pool)
                .await
                .unwrap();
        let mut expected: Vec<String> = TRIGGERS.iter().map(|name| (*name).to_owned()).collect();
        expected.sort();
        assert_eq!(names, expected);
        assert!(!install(&pool).await.unwrap());
        assert!(rows(&pool).await.is_empty());
    }

    /// Installing over a complete set reads only (no write lock is taken), and a failed install
    /// is counted instead of failing: here a database without the tables the triggers need.
    #[tokio::test]
    async fn install_reads_only_when_complete_and_never_fails_an_open() {
        let (_root, pool) = account().await;
        let present: i64 = sqlx::query_scalar(&present_sql())
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(present, 12);
        // A writer holding the write lock does not block a complete install.
        let mut writer = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        sqlx::query("INSERT INTO docs(key,value) VALUES('held',x'00')")
            .execute(&mut *writer)
            .await
            .unwrap();
        assert!(!install(&pool).await.unwrap());
        writer.rollback().await.unwrap();
        let bare = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query("CREATE TABLE docs(key TEXT PRIMARY KEY, value BLOB NOT NULL)")
            .execute(&bare)
            .await
            .unwrap();
        let before = install_errors();
        install_or_count(&bare).await;
        assert!(install_errors() > before);
        let tables: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE name='dispatch_work'")
                .fetch_one(&bare)
                .await
                .unwrap();
        assert_eq!(tables, 0, "a failed install leaves nothing behind");
    }

    /// Run status writes keep the run's row: queued, paused, waiting or parked has one; any
    /// other status or a deleted run has none. Each original write succeeds.
    #[tokio::test]
    async fn run_status_writes_keep_the_run_row() {
        let (_root, pool) = account().await;
        let upsert = "INSERT INTO run_index(id,session_id,status,updated_at) VALUES('r','s',?,1) ON CONFLICT(id) DO UPDATE SET status=excluded.status";
        for (status, due) in [
            ("running", false),
            ("queued", true),
            ("running", false),
            ("paused", true),
            ("waiting_approval", true),
            ("parked", true),
            ("parked", true),
            ("completed", false),
            ("waiting_approval", true),
        ] {
            sqlx::query(upsert)
                .bind(status)
                .execute(&pool)
                .await
                .unwrap();
            let expected = if due { vec![row("run", "r")] } else { vec![] };
            assert_eq!(rows(&pool).await, expected, "{status}");
        }
        sqlx::query("DELETE FROM run_index WHERE id='r'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(rows(&pool).await.is_empty());
    }

    /// A writer whose own statement carries a strict conflict policy still succeeds: the
    /// trigger's statements cannot conflict.
    #[tokio::test]
    async fn a_trigger_never_fails_the_writers_statement() {
        let (_root, pool) = account().await;
        for policy in [
            "OR ROLLBACK",
            "OR ABORT",
            "OR FAIL",
            "OR IGNORE",
            "OR REPLACE",
        ] {
            sqlx::query(&format!("INSERT {policy} INTO run_index(id,session_id,status,updated_at) VALUES('p','s','queued',1)"))
                .execute(&pool)
                .await
                .map(|_| ())
                .or_else(|error| {
                    // Only the run's own primary key may refuse a repeat insert.
                    assert!(error.to_string().contains("run_index"), "{policy}: {error}");
                    Ok::<(), sqlx::Error>(())
                })
                .unwrap();
            sqlx::query(&format!(
                "UPDATE {policy} run_index SET status='paused' WHERE id='p'"
            ))
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(&format!(
                "UPDATE {policy} run_index SET status='queued' WHERE id='p'"
            ))
            .execute(&pool)
            .await
            .unwrap();
        }
        assert_eq!(rows(&pool).await, vec![row("run", "p")]);
    }

    /// A loop command has a row until it is acknowledged or deleted.
    #[tokio::test]
    async fn loop_command_writes_keep_the_command_row() {
        let (_root, pool) = account().await;
        let insert = "INSERT INTO loop_commands(command_id,run_id,schema_version,kind,payload,created_at) VALUES(?,'r',1,'message',x'00',0)";
        sqlx::query(insert).bind("a").execute(&pool).await.unwrap();
        sqlx::query(insert).bind("b").execute(&pool).await.unwrap();
        assert_eq!(
            rows(&pool).await,
            vec![row("command", "1"), row("command", "2")]
        );
        sqlx::query("UPDATE loop_commands SET acknowledged_at=5 WHERE seq=1")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(rows(&pool).await, vec![row("command", "2")]);
        sqlx::query("DELETE FROM loop_commands WHERE seq=2")
            .execute(&pool)
            .await
            .unwrap();
        assert!(rows(&pool).await.is_empty());
    }

    /// Queued-message markers and staged notices have a row while their key exists; other
    /// keys, including a delivered notice's receipt, have none.
    #[tokio::test]
    async fn marker_and_notice_keys_keep_their_rows() {
        let (_root, pool) = account().await;
        let put = "INSERT INTO docs(key,value) VALUES(?,x'00') ON CONFLICT(key) DO UPDATE SET value=excluded.value";
        for key in [
            "message_queued:s",
            "background_notice:p:e",
            "receipt:background_notice:e",
            "session:s",
            "followup_queue:s",
        ] {
            sqlx::query(put).bind(key).execute(&pool).await.unwrap();
        }
        // Rewriting an existing key keeps its row.
        sqlx::query(put)
            .bind("message_queued:s")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            rows(&pool).await,
            vec![
                row("messages", "message_queued:s"),
                row("notice", "background_notice:p:e")
            ]
        );
        sqlx::query("DELETE FROM docs")
            .execute(&pool)
            .await
            .unwrap();
        assert!(rows(&pool).await.is_empty());
    }

    /// The ledger writer's row: due while busy, gone when idle, gone when the ledger is deleted.
    #[tokio::test]
    async fn the_ledger_row_follows_its_writer_and_its_deletion() {
        let (_root, pool) = account().await;
        let mut tx = pool.begin().await.unwrap();
        set_ledger(&mut tx, "followup_queue:s", true).await.unwrap();
        set_ledger(&mut tx, "followup_queue:s", true).await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(rows(&pool).await, vec![row("followup", "followup_queue:s")]);
        let mut tx = pool.begin().await.unwrap();
        set_ledger(&mut tx, "followup_queue:s", false)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert!(rows(&pool).await.is_empty());
        let mut tx = pool.begin().await.unwrap();
        set_ledger(&mut tx, "followup_queue:s", true).await.unwrap();
        tx.commit().await.unwrap();
        sqlx::query("INSERT INTO docs(key,value) VALUES('followup_queue:s',x'00')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM docs WHERE key='followup_queue:s'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(rows(&pool).await.is_empty());
    }

    /// Work written before the table existed is filled in when the table is created, once.
    #[tokio::test]
    async fn existing_work_is_backfilled_when_the_table_is_created() {
        let (_root, pool) = account().await;
        let mut drop = String::from("DROP TABLE dispatch_work;");
        for name in TRIGGERS {
            drop.push_str(&format!("DROP TRIGGER {name};"));
        }
        sqlx::raw_sql(&drop).execute(&pool).await.unwrap();
        sqlx::raw_sql("INSERT INTO run_index(id,session_id,status,updated_at) VALUES('q','s','queued',1),('r','s','running',1);
            INSERT INTO loop_commands(command_id,run_id,schema_version,kind,payload,created_at,acknowledged_at) VALUES('a','q',1,'m',x'00',0,NULL),('b','q',1,'m',x'00',0,3);
            INSERT INTO docs(key,value) VALUES('message_queued:s',x'00'),('background_notice:p:e',x'00'),('followup_queue:s',x'00'),('session:s',x'00');")
            .execute(&pool)
            .await
            .unwrap();
        assert!(install(&pool).await.unwrap());
        let expected = vec![
            row("command", "1"),
            row("followup", "followup_queue:s"),
            row("messages", "message_queued:s"),
            row("notice", "background_notice:p:e"),
            row("run", "q"),
        ];
        assert_eq!(rows(&pool).await, expected);
        assert!(!install(&pool).await.unwrap());
        assert_eq!(rows(&pool).await, expected);
    }

    /// The visit read: a due row is work, no row or a row due later is not (until it falls
    /// due), and a missing trigger or table is no verdict (`None` / an error), never "no work".
    #[tokio::test]
    async fn due_reads_rows_due_by_now_and_gives_no_verdict_without_the_triggers() {
        let (_root, pool) = account().await;
        assert_eq!(due(&pool, 100).await.unwrap(), Some(false));
        sqlx::query("INSERT INTO dispatch_work(kind,key,due_at) VALUES('run','later',200)")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(due(&pool, 100).await.unwrap(), Some(false), "not due yet");
        assert_eq!(due(&pool, 200).await.unwrap(), Some(true), "due now");
        sqlx::query(&format!("DROP TRIGGER {}", TRIGGERS[0]))
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(due(&pool, 200).await.unwrap(), None, "a trigger is missing");
        sqlx::query("DROP TABLE dispatch_work")
            .execute(&pool)
            .await
            .unwrap();
        assert!(due(&pool, 200).await.is_err(), "the table is missing");
    }

    /// The comparison reads both sides per kind, in [`KINDS`] order.
    #[tokio::test]
    async fn compare_reports_the_plain_read_and_the_table_per_kind() {
        let (_root, pool) = account().await;
        assert_eq!(compare(&pool, 10).await.unwrap(), [(false, false); 5]);
        sqlx::raw_sql(
            "INSERT INTO run_index(id,session_id,status,updated_at) VALUES('q','s','queued',1);
            INSERT INTO docs(key,value) VALUES('followup_queue:s',x'00');",
        )
        .execute(&pool)
        .await
        .unwrap();
        let mut tx = pool.begin().await.unwrap();
        set_ledger(&mut tx, "followup_queue:t", true).await.unwrap();
        tx.commit().await.unwrap();
        sqlx::query("INSERT INTO dispatch_work(kind,key,due_at) VALUES('notice','later',20)")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            compare(&pool, 10).await.unwrap(),
            [
                (true, true),
                (false, false),
                (false, false),
                (false, false),
                (true, true)
            ]
        );
        assert_eq!(compare(&pool, 20).await.unwrap()[3], (false, true));
    }
}
