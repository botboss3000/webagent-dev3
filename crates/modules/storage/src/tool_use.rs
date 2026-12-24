//! Per-tool use counters: the lifetime `tool_use` rows each user database keeps per agent and
//! tool, the per-day `tool_use_days` rows beside them, and the totals over every user an
//! administrator reads (`tool_use_people` in the application database).
//!
//! A run adds its counts once, as it ends, inside the run-end transaction ([`add_run`]). The
//! API's hourly pass copies the last [`DAYS_KEPT`] days of each account whose database changed
//! since its last pass into `tool_use_people` ([`copy_account`]) and records when it finished
//! ([`record_pass`]), so a page read ([`totals`]) sums one table and never opens an account's
//! database.
use anyhow::Result;
use serde_json::{json, Map, Value};
use sqlx::{Row, SqliteConnection, SqlitePool};
use std::collections::{BTreeMap, HashMap, HashSet};

/// How many counter columns `tool_use`, `tool_use_days` and `tool_use_people` have.
pub const TOOL_USE_COUNTER_COUNT: usize = 9;

/// The counter columns, in order: model-issued calls, approvals asked, saved approvals used,
/// then the repeat guard's events (held, low-risk repeat run, approval asked, approved,
/// declined, expired).
pub const TOOL_USE_COUNTERS: [&str; TOOL_USE_COUNTER_COUNT] = [
    "calls",
    "asked",
    "saved",
    "repeat_held",
    "repeat_low",
    "repeat_asked",
    "repeat_approved",
    "repeat_declined",
    "repeat_expired",
];

/// Whole days kept before today, in each user database and in the application database: the
/// longest window an administrator sees. Today's row is kept too.
pub const DAYS_KEPT: i64 = 30;

/// The windows an administrator sees: the 7 and the 30 whole UTC days before today. Today is
/// left out, so a refresh during the day never shows one person's new run as a change.
pub const WINDOWS: [i64; 2] = [7, DAYS_KEPT];

/// A total is shown only when the accounts in it other than the viewer's are none (the
/// viewer's own use) or at least this many, so no viewer can subtract their own counts and see
/// what one or two other people did.
pub const MIN_PEOPLE: i64 = 3;

/// Seconds between passes.
pub const PASS_EVERY: i64 = 3600;

/// The shortest wait before a pass after the API starts, so a release's start stays light.
pub const START_DELAY: i64 = 300;

/// One run's counts per tool, in [`TOOL_USE_COUNTERS`] order.
pub type Counts = BTreeMap<String, [i64; TOOL_USE_COUNTER_COUNT]>;

/// The UTC day number of `now` (seconds since the epoch).
#[must_use]
pub fn day(now: i64) -> i64 {
    now.div_euclid(86_400)
}

/// Seconds to wait before the next pass, given when the last one finished (`last`, from
/// [`last_pass`]): the rest of [`PASS_EVERY`] since then, and at least [`START_DELAY`]. Releases
/// restart the API several times an hour, so the wait counts from the last pass, not the start.
#[must_use]
pub fn next_wait(last: Option<i64>, now: i64) -> i64 {
    last.map_or(0, |last| {
        last.saturating_add(PASS_EVERY).saturating_sub(now)
    })
    .max(START_DELAY)
}

/// Whether a total may be shown, from `others`, the accounts in it other than the viewer's
/// ([`MIN_PEOPLE`]).
#[must_use]
pub fn shown(others: i64) -> bool {
    others == 0 || others >= MIN_PEOPLE
}

/// One `(?,?,?,…)` value row: `fixed` leading columns, then every counter.
fn value_row(fixed: usize) -> String {
    format!(
        "({}{})",
        vec!["?"; fixed].join(","),
        ",?".repeat(TOOL_USE_COUNTER_COUNT)
    )
}

fn counter_declarations() -> String {
    TOOL_USE_COUNTERS
        .iter()
        .map(|name| format!("{name} INTEGER NOT NULL DEFAULT 0"))
        .collect::<Vec<_>>()
        .join(",")
}

/// The user database's tables: the lifetime rows (the repeat columns came later, so older
/// databases get them added with zeros) and the per-day rows. The day leads the per-day key,
/// so the run end's delete of old days reads only those.
pub(crate) async fn user_schema(pool: &SqlitePool) -> Result<()> {
    sqlx::query("CREATE TABLE IF NOT EXISTS tool_use(agent_id TEXT NOT NULL,tool TEXT NOT NULL,calls INTEGER NOT NULL,asked INTEGER NOT NULL,saved INTEGER NOT NULL,last_used_at INTEGER NOT NULL,PRIMARY KEY(agent_id,tool))")
        .execute(pool)
        .await?;
    let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('tool_use')")
        .fetch_all(pool)
        .await?;
    for name in &TOOL_USE_COUNTERS[3..] {
        if !columns.iter().any(|column| column == name) {
            crate::pool::add_column(pool, "tool_use", name, "INTEGER NOT NULL DEFAULT 0").await?;
        }
    }
    sqlx::query(&format!(
        "CREATE TABLE IF NOT EXISTS tool_use_days(day INTEGER NOT NULL,agent_id TEXT NOT NULL,\
         tool TEXT NOT NULL,{},PRIMARY KEY(day,agent_id,tool))",
        counter_declarations()
    ))
    .execute(pool)
    .await?;
    Ok(())
}

/// The application database's copy of every account's per-day rows, and when the last pass
/// finished.
pub(crate) async fn app_schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(&format!(
        "CREATE TABLE IF NOT EXISTS tool_use_people(user_id TEXT NOT NULL,day INTEGER NOT NULL,\
         agent_id TEXT NOT NULL,tool TEXT NOT NULL,{},PRIMARY KEY(agent_id,day,user_id,tool));
         CREATE INDEX IF NOT EXISTS tool_use_people_user ON tool_use_people(user_id);
         CREATE TABLE IF NOT EXISTS tool_use_pass(singleton INTEGER PRIMARY KEY \
         CHECK(singleton=1),finished_at INTEGER NOT NULL,failed INTEGER NOT NULL DEFAULT 0);",
        counter_declarations()
    ))
    .execute(pool)
    .await?;
    Ok(())
}

/// Add one ended run's `counts` for `agent` to its lifetime rows and today's rows, and drop
/// per-day rows older than [`DAYS_KEPT`] whole days: three statements in the caller's run-end
/// transaction, none per call or per model call.
pub async fn add_run(
    conn: &mut SqliteConnection,
    agent: &str,
    counts: &Counts,
    now: i64,
) -> Result<()> {
    if counts.is_empty() {
        return Ok(());
    }
    let columns = TOOL_USE_COUNTERS.join(",");
    let added = TOOL_USE_COUNTERS
        .iter()
        .map(|field| format!("{field}={field}+excluded.{field}"))
        .collect::<Vec<_>>()
        .join(",");
    let row = value_row(3);
    let rows = vec![row.as_str(); counts.len()].join(",");
    let sql = format!(
        "INSERT INTO tool_use(agent_id,tool,last_used_at,{columns}) VALUES {rows} \
         ON CONFLICT(agent_id,tool) DO UPDATE SET {added},last_used_at=excluded.last_used_at"
    );
    let mut query = sqlx::query(&sql);
    for (tool, values) in counts {
        query = query.bind(agent).bind(tool).bind(now);
        for value in values {
            query = query.bind(value);
        }
    }
    query.execute(&mut *conn).await?;
    let today = day(now);
    let sql = format!(
        "INSERT INTO tool_use_days(day,agent_id,tool,{columns}) VALUES {rows} \
         ON CONFLICT(day,agent_id,tool) DO UPDATE SET {added}"
    );
    let mut query = sqlx::query(&sql);
    for (tool, values) in counts {
        query = query.bind(today).bind(agent).bind(tool);
        for value in values {
            query = query.bind(value);
        }
    }
    query.execute(&mut *conn).await?;
    sqlx::query("DELETE FROM tool_use_days WHERE day<?")
        .bind(today - DAYS_KEPT)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Replace `user`'s rows in the application database's `tool_use_people` with the account's own
/// per-day rows from [`DAYS_KEPT`] days before `today` on (`user_pool`), in one
/// application-database transaction. Returns the rows copied.
pub async fn copy_account(
    app: &SqlitePool,
    user_pool: &SqlitePool,
    user: &str,
    today: i64,
) -> Result<usize> {
    let columns = TOOL_USE_COUNTERS.join(",");
    let rows = sqlx::query(&format!(
        "SELECT day,agent_id,tool,{columns} FROM tool_use_days WHERE day>=?"
    ))
    .bind(today - DAYS_KEPT)
    .fetch_all(user_pool)
    .await?;
    let mut tx = app.begin().await?;
    sqlx::query("DELETE FROM tool_use_people WHERE user_id=?")
        .bind(user)
        .execute(&mut *tx)
        .await?;
    // 500 rows of 13 values stay far below SQLite's bound-value limit.
    for chunk in rows.chunks(500) {
        let row = value_row(4);
        let sql = format!(
            "INSERT INTO tool_use_people(user_id,day,agent_id,tool,{columns}) VALUES {}",
            vec![row.as_str(); chunk.len()].join(",")
        );
        let mut query = sqlx::query(&sql);
        for source in chunk {
            query = query
                .bind(user)
                .bind(source.get::<i64, _>("day"))
                .bind(source.get::<String, _>("agent_id"))
                .bind(source.get::<String, _>("tool"));
            for name in TOOL_USE_COUNTERS {
                query = query.bind(source.get::<i64, _>(name));
            }
        }
        query.execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(rows.len())
}

/// Drop the application database's rows older than [`DAYS_KEPT`] whole days.
pub async fn prune(app: &SqlitePool, today: i64) -> Result<()> {
    sqlx::query("DELETE FROM tool_use_people WHERE day<?")
        .bind(today - DAYS_KEPT)
        .execute(app)
        .await?;
    Ok(())
}

/// The last finished pass: when it finished, and how many changed accounts it could not read
/// (those stay due and are tried again at the next pass).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LastPass {
    pub finished_at: i64,
    pub failed: i64,
}

/// The last finished pass, if one ever has.
pub async fn last_pass(app: &SqlitePool) -> Result<Option<LastPass>> {
    let row = sqlx::query_as::<_, (i64, i64)>(
        "SELECT finished_at,failed FROM tool_use_pass WHERE singleton=1",
    )
    .fetch_optional(app)
    .await?;
    Ok(row.map(|(finished_at, failed)| LastPass {
        finished_at,
        failed,
    }))
}

/// Record that a pass finished at `at` with `failed` accounts it could not read. A pass records
/// its finish even when some account failed, so one damaged account never freezes every
/// user's totals.
pub async fn record_pass(app: &SqlitePool, at: i64, failed: i64) -> Result<()> {
    sqlx::query(
        "INSERT INTO tool_use_pass(singleton,finished_at,failed) VALUES(1,?,?) \
         ON CONFLICT(singleton) DO UPDATE SET finished_at=excluded.finished_at,\
         failed=excluded.failed",
    )
    .bind(at)
    .bind(failed)
    .execute(app)
    .await?;
    Ok(())
}

/// The totals over every user for `agent` that administrator `viewer` sees, from
/// `tool_use_people` only: per window in [`WINDOWS`] (keyed `"7"` and `"30"`, the whole UTC days
/// before `today`) and per tool, each counter summed plus `people`, the number of accounts; and
/// `updated_at`, when the last pass finished (`null` before the first), and `failed_accounts`,
/// how many accounts it could not read.
///
/// A total is `{"hidden":true}` unless [`shown`] for the accounts in it other than the
/// viewer's. The 7-day total is also hidden when one or two other accounts used the tool in the
/// 30-day window's earlier days, because the 30-day total minus the 7-day one would show them.
pub async fn totals(app: &SqlitePool, agent: &str, viewer: &str, today: i64) -> Result<Value> {
    let sums = TOOL_USE_COUNTERS
        .iter()
        .map(|name| format!("SUM({name}) AS {name}"))
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT tool,{sums},COUNT(DISTINCT user_id) AS people,\
         COUNT(DISTINCT CASE WHEN user_id<>? THEN user_id END) AS others \
         FROM tool_use_people WHERE agent_id=? AND day>=? AND day<? GROUP BY tool"
    );
    let [short, long] = WINDOWS;
    let read = |from: i64| {
        sqlx::query(&sql)
            .bind(viewer)
            .bind(agent)
            .bind(today - from)
            .bind(today)
            .fetch_all(app)
    };
    let short_rows = read(short).await?;
    let long_rows = read(long).await?;
    let earlier: HashMap<String, i64> = sqlx::query_as::<_, (String, i64)>(
        "SELECT tool,COUNT(DISTINCT user_id) FROM tool_use_people \
         WHERE agent_id=? AND user_id<>? AND day>=? AND day<? GROUP BY tool",
    )
    .bind(agent)
    .bind(viewer)
    .bind(today - long)
    .bind(today - short)
    .fetch_all(app)
    .await?
    .into_iter()
    .collect();
    let long_shown: HashSet<String> = long_rows
        .iter()
        .filter(|row| shown(row.get("others")))
        .map(|row| row.get("tool"))
        .collect();
    let entries = |rows: Vec<sqlx::sqlite::SqliteRow>, short_window: bool| {
        let mut tools = Map::new();
        for row in rows {
            let tool: String = row.get("tool");
            let mut visible = shown(row.get("others"));
            if short_window && long_shown.contains(&tool) {
                let others_earlier = earlier.get(&tool).copied().unwrap_or(0);
                visible &= !(1..MIN_PEOPLE).contains(&others_earlier);
            }
            let entry = if visible {
                let mut entry = Map::new();
                for name in TOOL_USE_COUNTERS {
                    entry.insert(name.to_owned(), json!(row.get::<i64, _>(name)));
                }
                entry.insert("people".to_owned(), json!(row.get::<i64, _>("people")));
                Value::Object(entry)
            } else {
                json!({"hidden":true})
            };
            tools.insert(tool, entry);
        }
        Value::Object(tools)
    };
    let mut out = Map::new();
    out.insert(short.to_string(), entries(short_rows, true));
    out.insert(long.to_string(), entries(long_rows, false));
    let last = last_pass(app).await?;
    out.insert(
        "updated_at".to_owned(),
        json!(last.map(|pass| pass.finished_at)),
    );
    out.insert(
        "failed_accounts".to_owned(),
        json!(last.map_or(0, |pass| pass.failed)),
    );
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    async fn user(root: &std::path::Path, id: &str) -> SqlitePool {
        crate::pool::open_pool(&root.join(format!("user_data/{id}/{id}.db")), true, true)
            .await
            .unwrap()
    }

    fn counts(rows: &[(&str, [i64; TOOL_USE_COUNTER_COUNT])]) -> Counts {
        rows.iter()
            .map(|(tool, values)| ((*tool).to_owned(), *values))
            .collect()
    }

    /// `held` repeats, plus one call and one saved approval.
    fn held(held: i64) -> [i64; TOOL_USE_COUNTER_COUNT] {
        [1, 0, 1, held, 0, 0, 0, 0, 0]
    }

    async fn run(pool: &SqlitePool, agent: &str, counts: &Counts, now: i64) {
        let mut tx = pool.begin().await.unwrap();
        add_run(&mut tx, agent, counts, now).await.unwrap();
        tx.commit().await.unwrap();
    }

    #[test]
    fn a_start_passes_soon_when_due_and_otherwise_waits_out_the_hour() {
        let now = 1_000_000;
        // Never passed, or the last pass is long past: a few minutes after the start.
        assert_eq!(next_wait(None, now), START_DELAY);
        assert_eq!(next_wait(Some(now - 2 * PASS_EVERY), now), START_DELAY);
        // A pass 10 minutes ago: the rest of its hour.
        assert_eq!(next_wait(Some(now - 600), now), PASS_EVERY - 600);
        // Just passed: a full hour; nearly due: still the start delay at least.
        assert_eq!(next_wait(Some(now), now), PASS_EVERY);
        assert_eq!(next_wait(Some(now - PASS_EVERY + 60), now), START_DELAY);
    }

    #[tokio::test]
    async fn a_two_tool_run_adds_to_lifetime_and_today_and_old_days_go() {
        let root = tempfile::tempdir().unwrap();
        let pool = user(root.path(), "u1").await;
        let now = 100 * 86_400 + 5;
        // Two rows in one statement: every value row's placeholders match its binds.
        let two = counts(&[
            ("file_write", [2, 1, 0, 1, 0, 1, 1, 0, 0]),
            ("shell", [1, 0, 0, 0, 0, 0, 0, 1, 1]),
        ]);
        run(&pool, "a", &two, now - 40 * 86_400).await;
        run(&pool, "a", &two, now).await;
        let lifetime: Vec<(String, i64, i64, i64)> = sqlx::query_as(
            "SELECT tool,calls,repeat_approved,repeat_expired FROM tool_use ORDER BY tool",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            lifetime,
            vec![("file_write".into(), 4, 2, 0), ("shell".into(), 2, 0, 2)]
        );
        // The 40-day-old day row was dropped by the later run; today's remains.
        let days: Vec<(i64, String, i64)> =
            sqlx::query_as("SELECT day,tool,repeat_held FROM tool_use_days ORDER BY tool")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(
            days,
            vec![(100, "file_write".into(), 1), (100, "shell".into(), 0)]
        );
        // Nothing to add is no statement at all.
        run(&pool, "a", &Counts::new(), now).await;
    }

    #[tokio::test]
    async fn totals_count_other_people_only_over_whole_days() {
        let root = tempfile::tempdir().unwrap();
        let app = crate::pool::open_pool(&root.path().join("db/app.db"), true, false)
            .await
            .unwrap();
        let today = 200;
        let yesterday = today - 1;
        // (tool, day, held repeats) per account, oldest day first.
        let used: [(&str, Vec<(&str, i64, i64)>); 4] = [
            (
                "admin",
                vec![
                    ("file_write", yesterday, 1),
                    ("shell", yesterday, 4),
                    ("browser", yesterday, 1),
                ],
            ),
            (
                "u1",
                vec![
                    ("git", today - 10, 5),
                    ("file_write", yesterday, 2),
                    ("browser", yesterday, 1),
                    ("git", yesterday, 1),
                    ("calendar", today, 1),
                ],
            ),
            (
                "u2",
                vec![
                    ("file_write", yesterday, 3),
                    ("browser", yesterday, 1),
                    ("git", yesterday, 1),
                    ("calendar", today, 1),
                ],
            ),
            (
                "u3",
                vec![
                    ("file_write", yesterday, 1),
                    ("git", yesterday, 1),
                    ("calendar", today, 1),
                ],
            ),
        ];
        assert_eq!(
            totals(&app, "a", "admin", today).await.unwrap()["updated_at"],
            Value::Null
        );
        for (id, rows) in used {
            let pool = user(root.path(), id).await;
            for (tool, day, repeats) in rows {
                run(&pool, "a", &counts(&[(tool, held(repeats))]), day * 86_400).await;
            }
            // Another agent's rows never show on agent "a".
            run(
                &pool,
                "b",
                &counts(&[("file_write", held(9))]),
                yesterday * 86_400,
            )
            .await;
            assert!(copy_account(&app, &pool, id, today).await.unwrap() > 0);
            // Copying again replaces the account's rows rather than adding them twice.
            copy_account(&app, &pool, id, today).await.unwrap();
        }
        record_pass(&app, today * 86_400 + 60, 1).await.unwrap();
        let seen = totals(&app, "a", "admin", today).await.unwrap();
        assert_eq!(seen["updated_at"], today * 86_400 + 60);
        assert_eq!(seen["failed_accounts"], 1);
        let week = &seen["7"];
        // Three others besides the viewer: shown, with every account counted.
        assert_eq!(week["file_write"]["repeat_held"], 7);
        assert_eq!(week["file_write"]["saved"], 4);
        assert_eq!(week["file_write"]["people"], 4);
        // The viewer's own use alone is shown.
        assert_eq!(week["shell"]["repeat_held"], 4);
        // Two others besides the viewer: hidden, although three people used it.
        assert_eq!(week["browser"], json!({"hidden":true}));
        // git: three others in both windows, but only u1 in the earlier 23 days, which the
        // 30-day total minus the 7-day one would show: the 7-day total is hidden.
        assert_eq!(week["git"], json!({"hidden":true}));
        assert_eq!(seen["30"]["git"]["repeat_held"], 8);
        // Today's runs are not counted yet.
        assert!(week.get("calendar").is_none() && seen["30"].get("calendar").is_none());
        // Another administrator sees shell as one other person's use.
        let other = totals(&app, "a", "u1", today).await.unwrap();
        assert_eq!(other["7"]["shell"], json!({"hidden":true}));
        // Thirty whole days later the rows are pruned.
        prune(&app, today + DAYS_KEPT + 1).await.unwrap();
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tool_use_people")
            .fetch_one(&app)
            .await
            .unwrap();
        assert_eq!(left, 0);
    }
}
