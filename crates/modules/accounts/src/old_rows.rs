//! Deletes what the accounts left in the application database when they moved to a file of their
//! own: their old tables, events and triggers, and the first administrator's old record. Nothing
//! reads any of it.
use crate::account_database::{is_there, DOCS, EVENTS, EVENT_KINDS, TABLES};
use anyhow::{bail, ensure, Result};
use serde_json::{json, Value};
use sqlx::{Connection, SqliteConnection, SqlitePool};
use std::collections::HashSet;

/// The first administrator's record from before there were accounts.
const ADMIN_RECORD: &str = "admin";

/// The tables that only accounts had, each before the one it refers to.
fn tables() -> impl Iterator<Item = &'static str> {
    TABLES
        .into_iter()
        .rev()
        .filter(|table| ![DOCS, EVENTS].contains(table))
}
/// As a list for `IN`. Fixed names of this crate, never input.
fn quoted<'a>(names: impl Iterator<Item = &'a str>) -> String {
    names
        .map(|name| format!("'{name}'"))
        .collect::<Vec<_>>()
        .join(",")
}
fn account_events() -> String {
    format!(
        "session_id='' AND kind IN ({})",
        quoted(EVENT_KINDS.iter().copied())
    )
}

/// Deletes the old rows in `app`, all or none, once `accounts`, the opened and checked file of the
/// accounts, has what it needs. Returns how many rows went by table, or nothing when there was
/// nothing. The caller holds the start lock. An error means that `app` is unchanged: what fails
/// after the commit is only logged.
pub async fn delete(app: &SqlitePool, accounts: &SqlitePool) -> Result<Option<Value>> {
    let mut db = app.acquire().await?;
    let overwrites = overwrite_deleted(&mut db, None).await?;
    let gone = delete_in_app(&mut db, accounts).await;
    put_back(&mut db, overwrites).await;
    let gone = gone?;
    if gone.is_some() {
        // The log still has the old pages. Another reader may keep it (then the first column is
        // 1, not an error) and it is overwritten in time.
        let busy: sqlx::Result<i64> = sqlx::query_scalar("PRAGMA wal_checkpoint(TRUNCATE)")
            .fetch_one(&mut *db)
            .await;
        if !matches!(busy, Ok(0)) {
            tracing::info!(?busy, "The log of the application database was not emptied");
        }
    }
    Ok(gone)
}

/// Deletes the first administrator's old record in the accounts' own file. Comes after `delete`;
/// every start repeats it, so one that failed is made up for.
pub async fn delete_record(accounts: &SqlitePool) -> Result<()> {
    let mut file = accounts.acquire().await?;
    let overwrites = overwrite_deleted(&mut file, None).await?;
    let deleted = sqlx::query("DELETE FROM docs WHERE key=?")
        .bind(ADMIN_RECORD)
        .execute(&mut *file)
        .await;
    put_back(&mut file, overwrites).await;
    deleted?;
    Ok(())
}

/// A connection that goes on overwriting what it deletes is only slower.
async fn put_back(db: &mut SqliteConnection, overwrites: i64) {
    if let Err(error) = overwrite_deleted(db, Some(overwrites)).await {
        tracing::info!(%error, "This connection goes on overwriting what it deletes");
    }
}

/// Sets whether this connection overwrites what it deletes (on, or back to `before`) and returns
/// what was set before.
async fn overwrite_deleted(db: &mut SqliteConnection, before: Option<i64>) -> Result<i64> {
    let found = sqlx::query_scalar("PRAGMA secure_delete")
        .fetch_one(&mut *db)
        .await?;
    let wanted = match before {
        None | Some(1) => "ON",
        Some(0) => "OFF",
        Some(_) => "FAST",
    };
    sqlx::query(&format!("PRAGMA secure_delete={wanted}"))
        .execute(db)
        .await?;
    Ok(found)
}

async fn delete_in_app(db: &mut SqliteConnection, accounts: &SqlitePool) -> Result<Option<Value>> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let triggers: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type='trigger' AND name GLOB 'moved_*'
            AND instr(sql,'The accounts have a file of their own')>0",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut old = Vec::new();
    for table in tables() {
        if is_there(&mut tx, table).await? {
            old.push(table);
        }
    }
    let record: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key=?")
        .bind(ADMIN_RECORD)
        .fetch_one(&mut *tx)
        .await?;
    // Without one of these the accounts never were in this database, or the rows are gone.
    if triggers.is_empty() && old.is_empty() && record == 0 {
        return Ok(None);
    }
    nothing_refers_to_them(&mut tx).await?;
    let deleted_people = all_in_their_file(&mut tx, accounts, &old).await?;

    for name in triggers {
        sqlx::raw_sql(&format!("DROP TRIGGER \"{name}\""))
            .execute(&mut *tx)
            .await?;
    }
    let mut rows = serde_json::Map::new();
    let events = sqlx::query(&format!("DELETE FROM events WHERE {}", account_events()))
        .execute(&mut *tx)
        .await?
        .rows_affected();
    rows.insert(EVENTS.into(), json!(events));
    sqlx::query("DELETE FROM docs WHERE key=?")
        .bind(ADMIN_RECORD)
        .execute(&mut *tx)
        .await?;
    rows.insert(DOCS.into(), json!(record));
    for table in old {
        let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(&mut *tx)
            .await?;
        sqlx::raw_sql(&format!("DROP TABLE {table}"))
            .execute(&mut *tx)
            .await?;
        rows.insert(table.into(), json!(count));
    }
    tx.commit().await?;
    Ok(Some(
        json!({"rows": rows, "of_deleted_people": deleted_people}),
    ))
}

/// A table that stays and refers to one that goes could not be written any more; a trigger or a
/// view would fail in the same way.
async fn nothing_refers_to_them(db: &mut SqliteConnection) -> Result<()> {
    let names = quoted(tables());
    let mut referring: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT DISTINCT stays.name FROM sqlite_master stays,pragma_foreign_key_list(stays.name) refers
        WHERE stays.type='table' AND stays.name NOT IN ({names})
            AND lower(refers.\"table\") IN ({names})"
    ))
    .fetch_all(&mut *db)
    .await?;
    let others: Vec<(String, String)> = sqlx::query_as(&format!(
        "SELECT name,sql FROM sqlite_master WHERE type IN ('trigger','view') AND sql IS NOT NULL
        AND tbl_name NOT IN ({names})"
    ))
    .fetch_all(db)
    .await?;
    for (name, sql) in others {
        let mut words = sql.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        if words.any(|word| tables().any(|table| word.eq_ignore_ascii_case(table))) {
            referring.push(name);
        }
    }
    ensure!(
        referring.is_empty(),
        "Something that stays refers to them: {}",
        referring.join(", ")
    );
    Ok(())
}

/// Every old event has to be in the accounts' file, and the first administrator too if they had
/// an account here. Returns how many old accounts are not: people who deleted theirs since.
async fn all_in_their_file(
    db: &mut SqliteConnection,
    accounts: &SqlitePool,
    old: &[&str],
) -> Result<usize> {
    let select = format!("SELECT seq,kind FROM events WHERE {}", account_events());
    let here: Vec<(i64, String)> = sqlx::query_as(&select).fetch_all(&mut *db).await?;
    if !here.is_empty() {
        let there: HashSet<(i64, String)> = sqlx::query_as(&select)
            .fetch_all(accounts)
            .await?
            .into_iter()
            .collect();
        let missing = here.iter().filter(|event| !there.contains(event)).count();
        ensure!(
            missing == 0,
            "{missing} old events are not in the accounts' file"
        );
    }
    if !old.contains(&"user_accounts") {
        return Ok(0);
    }
    let people = "SELECT user_id FROM user_accounts";
    let here: Vec<String> = sqlx::query_scalar(people).fetch_all(db).await?;
    let there: HashSet<String> = sqlx::query_scalar(people)
        .fetch_all(accounts)
        .await?
        .into_iter()
        .collect();
    let is_admin = |id: &String| id == ADMIN_RECORD;
    if here.iter().any(is_admin) && !there.iter().any(is_admin) {
        bail!("The first administrator's account is not in the accounts' file");
    }
    Ok(here.iter().filter(|id| !there.contains(*id)).count())
}
