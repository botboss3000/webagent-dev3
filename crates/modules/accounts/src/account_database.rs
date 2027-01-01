//! The accounts' own database file: which tables it has, how it describes itself, and what the
//! application database keeps about it.
//!
//! The files, locks and keys are `webagent_accounts_host::place`; `docs/account-databases.md`
//! describes the whole.
use crate::{RecordCodec, Repository};
use anyhow::{ensure, Result};
use sqlx::{Connection, Row, SqliteConnection, SqlitePool};
use std::collections::HashSet;

/// The ID of the app's own accounts. Every account belongs to this group today.
pub const APP_ACCOUNTS: &str = "app_accounts";

const DOCS: &str = "docs";
const EVENTS: &str = "events";
/// Every kind of event about accounts; the writer refuses any other.
pub const EVENT_KINDS: &[&str] = &[
    "account_created",
    "account_access_changed",
    "tier_changed",
    "profile_updated",
    "password_changed",
    "password_reset",
    "email_verified",
    "email_removed",
    "email_shown",
    "account_upgraded",
    "guest_expired",
    "guest_chats_expired",
    "guest_archives_expired",
    "guest_archive_deleted",
    "guest_expiry_dry_run",
    "passkey_added",
    "passkey_removed",
    "authenticator_enabled",
    "authenticator_disabled",
    "recovery_codes_replaced",
    "second_factors_removed",
    "second_factors_removed_by_administrator",
    "second_factors_removed_by_reset",
];

/// Every table of the file.
const TABLES: [&str; 15] = [
    "user_accounts",
    "user_profiles",
    "account_instance",
    "account_tokens",
    "account_factors",
    "account_passkeys",
    "auth_ceremonies",
    "password_reset_requests",
    "guest_details",
    "mail_stage",
    "account_tiers",
    "tier_changes",
    "tier_change_counter",
    DOCS,
    EVENTS,
];

/// Where the accounts are, as the application database says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Marker {
    /// A new installation, or accounts from before they had their own file.
    None,
    /// In the file with this ID.
    OwnFile(String),
    /// An older version copied them back into the application database.
    CopiedBack,
}

/// What the application database keeps: the index of accounts and the marker.
pub async fn app_schema(app: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS account_index(user_id TEXT PRIMARY KEY,
            accounts_id TEXT NOT NULL) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS accounts_place(id INTEGER PRIMARY KEY CHECK(id=1),
            state TEXT NOT NULL CHECK(state IN ('own_file','copied_back')),
            file_id TEXT NOT NULL,rows TEXT NOT NULL,at INTEGER NOT NULL);",
    )
    .execute(app)
    .await?;
    Ok(())
}

/// Needs [`app_schema`].
pub async fn marker(app: &SqlitePool) -> Result<Marker> {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT state,file_id FROM accounts_place WHERE id=1")
            .fetch_optional(app)
            .await?;
    Ok(match row {
        None => Marker::None,
        Some((state, file)) if state == "own_file" => Marker::OwnFile(file),
        Some(_) => Marker::CopiedBack,
    })
}

/// Whether the application database holds accounts, or the first administrator's record, from
/// before the accounts had their own file.
pub async fn holds_accounts(app: &SqlitePool) -> Result<bool> {
    let mut db = app.acquire().await?;
    if is_there(&mut db, "user_accounts").await?
        && sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM user_accounts)")
            .fetch_one(&mut *db)
            .await?
    {
        return Ok(true);
    }
    Ok(is_there(&mut db, DOCS).await?
        && sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM docs WHERE key='admin')")
            .fetch_one(&mut *db)
            .await?)
}

/// Makes the two tables that `file` has in common with every database of the app, as `app` has
/// them. Accounts make their other tables themselves.
pub async fn record_tables(app: &SqlitePool, file: &SqlitePool) -> Result<()> {
    for table in [DOCS, EVENTS] {
        // Without the triggers: they serve chats and runs.
        let texts: Vec<String> = sqlx::query_scalar(
            "SELECT sql FROM sqlite_master WHERE tbl_name=? AND type IN ('table','index')
            AND sql IS NOT NULL ORDER BY type='index',name",
        )
        .bind(table)
        .fetch_all(app)
        .await?;
        ensure!(!texts.is_empty(), "Table {table} is missing");
        for text in texts {
            sqlx::raw_sql(&text).execute(file).await?;
        }
    }
    Ok(())
}

/// Says in the application database that the new file `file_id` holds the accounts.
pub async fn decide(app: &SqlitePool, file_id: &str) -> Result<()> {
    let mut tx = app.begin_with("BEGIN IMMEDIATE").await?;
    // Release 1d removes this: the version before this one reads and clears old rows here, and
    // it has to start on this installation if a release is taken back.
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS user_accounts(user_id TEXT PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS user_profiles(user_id TEXT PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS account_tokens(user_id TEXT);
        CREATE TABLE IF NOT EXISTS account_factors(user_id TEXT);
        CREATE TABLE IF NOT EXISTS account_passkeys(user_id TEXT);
        CREATE TABLE IF NOT EXISTS auth_ceremonies(user_id TEXT);
        CREATE TABLE IF NOT EXISTS account_tiers(user_id TEXT);
        CREATE TABLE IF NOT EXISTS mail_stage(user_id TEXT);
        CREATE TABLE IF NOT EXISTS account_instance(user_id TEXT);
        CREATE TABLE IF NOT EXISTS guest_details(at INTEGER);",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO accounts_place(id,state,file_id,rows,at) VALUES(1,'own_file',?,'{}',unixepoch())",
    )
    .bind(file_id)
    .execute(&mut *tx)
    .await?;
    Ok(tx.commit().await?)
}

/// The description a file of accounts carries about itself.
pub struct Description {
    pub file_id: String,
    /// False until the application database says that this file decides.
    pub in_use: bool,
    pub holds_accounts: bool,
    pub wrapped_key: Vec<u8>,
}

/// Writes the description of a new file.
pub async fn describe(
    file: &mut SqliteConnection,
    file_id: &str,
    wrapped_key: &[u8],
) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE accounts_file(id INTEGER PRIMARY KEY CHECK(id=1),accounts_id TEXT NOT NULL,
            file_id TEXT NOT NULL,state TEXT NOT NULL CHECK(state IN ('copied','in_use')),
            wrapped_key BLOB NOT NULL,created_at INTEGER NOT NULL)",
    )
    .execute(&mut *file)
    .await?;
    sqlx::query("INSERT INTO accounts_file VALUES(1,?,?,'copied',?,unixepoch())")
        .bind(APP_ACCOUNTS)
        .bind(file_id)
        .bind(wrapped_key)
        .execute(file)
        .await?;
    Ok(())
}

/// The description of `file`. An error when it is not a complete file of the app's accounts:
/// the ordinary start would otherwise add a missing table, empty.
pub async fn description(file: &mut SqliteConnection) -> Result<Description> {
    let row = sqlx::query("SELECT * FROM accounts_file WHERE id=1")
        .fetch_one(&mut *file)
        .await?;
    ensure!(
        row.try_get::<&str, _>("accounts_id")? == APP_ACCOUNTS,
        "The file holds another group's accounts"
    );
    for table in TABLES {
        ensure!(is_there(file, table).await?, "Table {table} is missing");
    }
    Ok(Description {
        file_id: row.try_get("file_id")?,
        in_use: row.try_get::<&str, _>("state")? == "in_use",
        holds_accounts: sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM user_accounts)")
            .fetch_one(&mut *file)
            .await?,
        wrapped_key: row.try_get("wrapped_key")?,
    })
}

/// The application database decided for this file.
pub async fn mark_in_use(file: &SqlitePool) -> Result<()> {
    sqlx::query("UPDATE accounts_file SET state='in_use' WHERE id=1 AND state='copied'")
        .execute(file)
        .await?;
    Ok(())
}

/// What lets someone in, or was sent to do so, in every database that holds accounts.
const SIGN_INS: [(&str, &str); 3] = [
    (
        DOCS,
        "key GLOB 'auth:*' AND key<>'auth:registration_policy'",
    ),
    ("account_tokens", "1"),
    ("auth_ceremonies", "1"),
];
/// The same in the application database only: website widgets, event readers, and notification
/// devices with their messages and the key they were made for.
const APP_SIGN_INS: [(&str, &str); 4] = [
    (
        DOCS,
        "key GLOB 'embed:credential:*' OR key GLOB 'embed:challenge:*'
            OR key GLOB 'embed:resume:*' OR key GLOB 'notification_reader:*' OR key='push_server_key'",
    ),
    ("embed_resume", "1"),
    ("push_device", "1"),
    ("push_job", "1"),
];

/// Ends every sign-in stored in `db`; `app`: it is the application database, whose open
/// invitation links to shared chats are withdrawn too. Returns how many records it ended.
pub async fn end_sign_ins(db: &mut SqliteConnection, app: bool) -> Result<u64> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let mut ended = 0;
    for (table, rows) in SIGN_INS.iter().chain(APP_SIGN_INS.iter().filter(|_| app)) {
        if is_there(&mut tx, table).await? {
            ended += sqlx::query(&format!("DELETE FROM {table} WHERE {rows}"))
                .execute(&mut *tx)
                .await?
                .rows_affected();
        }
    }
    if app && is_there(&mut tx, "shared_invitations").await? {
        ended += sqlx::query("UPDATE shared_invitations SET revoked=1 WHERE revoked=0")
            .execute(&mut *tx)
            .await?
            .rows_affected();
    }
    tx.commit().await?;
    Ok(ended)
}

/// A backup from before `table` was made has nothing to end there.
async fn is_there(db: &mut SqliteConnection, table: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
    )
    .bind(table)
    .fetch_one(db)
    .await?)
}

// The index is written after the account and removed after it, each in a transaction of its
// own: no transaction covers both files. What a crash leaves between them, the next start puts
// right ([`Repository::repair_index`]), so a failure here is logged and changes no answer.
impl<C: RecordCodec> Repository<'_, C> {
    /// Adds the stored account `id` to the index.
    pub async fn index_account(&self, id: &str) {
        let added =
            sqlx::query("INSERT OR IGNORE INTO account_index(user_id,accounts_id) VALUES(?,?)")
                .bind(id)
                .bind(APP_ACCOUNTS)
                .execute(self.app_pool)
                .await;
        if let Err(error) = added {
            tracing::warn!(%error, "A new account is not in the index until the next start");
        }
    }

    /// Removes the deleted account `id` from the index.
    pub(crate) async fn forget_account(&self, id: &str) {
        let removed = sqlx::query("DELETE FROM account_index WHERE user_id=?")
            .bind(id)
            .execute(self.app_pool)
            .await;
        if let Err(error) = removed {
            tracing::warn!(%error, "A deleted account stays in the index");
        }
    }

    /// At every start: adds the accounts missing in the index. An entry without an account
    /// gives no access; it is only counted.
    pub async fn repair_index(&self) -> Result<()> {
        let accounts: HashSet<String> = sqlx::query_scalar("SELECT user_id FROM user_accounts")
            .fetch_all(self.accounts)
            .await?
            .into_iter()
            .collect();
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        let indexed: HashSet<String> = sqlx::query_scalar("SELECT user_id FROM account_index")
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect();
        for id in accounts.difference(&indexed) {
            sqlx::query("INSERT INTO account_index(user_id,accounts_id) VALUES(?,?)")
                .bind(id)
                .bind(APP_ACCOUNTS)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        let without = indexed.difference(&accounts).count();
        if without > 0 {
            tracing::warn!(entries = without, "Index entries without an account");
        }
        Ok(())
    }
}
