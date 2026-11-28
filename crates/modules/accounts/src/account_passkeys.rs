//! The one writer of `account_passkeys`: each row is one passkey of one account.
//!
//! Plain columns hold no content: the credential id the authenticator chose (the key the
//! browser names at sign-in), the owner, the random user handle the passkey was made with,
//! times and the sign count. The public key, its algorithm, the label, transports and backup
//! flags are sealed in `value`. Counter-only writes (sign count, last use) do not touch the
//! account row: the per-request identity check does not read this table.
use anyhow::Result;
use sqlx::{Row, SqliteConnection, SqlitePool};

/// Passkeys one account may hold.
pub(crate) const MAX_PER_ACCOUNT: i64 = 10;

/// Create the table and its index in the application database.
pub(crate) async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS account_passkeys(credential_id BLOB PRIMARY KEY,
            user_id TEXT NOT NULL,user_handle BLOB NOT NULL,created_at INTEGER NOT NULL,
            last_used_at INTEGER,sign_count INTEGER NOT NULL DEFAULT 0,value BLOB NOT NULL);
        CREATE INDEX IF NOT EXISTS account_passkeys_owner ON account_passkeys(user_id);",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// One stored passkey.
pub(crate) struct Stored {
    pub credential_id: Vec<u8>,
    pub user_id: String,
    pub user_handle: Vec<u8>,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub sign_count: u32,
    pub value: Vec<u8>,
}

fn stored(row: &sqlx::sqlite::SqliteRow) -> Stored {
    Stored {
        credential_id: row.get("credential_id"),
        user_id: row.get("user_id"),
        user_handle: row.get("user_handle"),
        created_at: row.get("created_at"),
        last_used_at: row.get("last_used_at"),
        sign_count: u32::try_from(row.get::<i64, _>("sign_count")).unwrap_or(u32::MAX),
        value: row.get("value"),
    }
}

const COLUMNS: &str = "credential_id,user_id,user_handle,created_at,last_used_at,sign_count,value";

/// The passkey with `credential_id`, whoever owns it.
pub(crate) async fn by_credential(
    conn: &mut SqliteConnection,
    credential_id: &[u8],
) -> Result<Option<Stored>> {
    let row = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM account_passkeys WHERE credential_id=?"
    ))
    .bind(credential_id)
    .fetch_optional(conn)
    .await?;
    Ok(row.as_ref().map(stored))
}

/// Every passkey of `user_id`, oldest first.
pub(crate) async fn of_user(conn: &mut SqliteConnection, user_id: &str) -> Result<Vec<Stored>> {
    let rows = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM account_passkeys WHERE user_id=? ORDER BY created_at,credential_id"
    ))
    .bind(user_id)
    .fetch_all(conn)
    .await?;
    Ok(rows.iter().map(stored).collect())
}

/// How many passkeys `user_id` holds.
pub(crate) async fn count(conn: &mut SqliteConnection, user_id: &str) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM account_passkeys WHERE user_id=?")
            .bind(user_id)
            .fetch_one(conn)
            .await?,
    )
}

/// A new passkey as it will be stored.
pub(crate) struct New<'a> {
    pub credential_id: &'a [u8],
    pub user_id: &'a str,
    pub user_handle: &'a [u8],
    pub sign_count: u32,
    pub value: &'a [u8],
}

/// Store a new passkey; `false` when the credential id is already stored (for anyone).
pub(crate) async fn insert(conn: &mut SqliteConnection, new: &New<'_>, now: i64) -> Result<bool> {
    let changed = sqlx::query(
        "INSERT OR IGNORE INTO account_passkeys(credential_id,user_id,user_handle,created_at,\
         sign_count,value) VALUES(?,?,?,?,?,?)",
    )
    .bind(new.credential_id)
    .bind(new.user_id)
    .bind(new.user_handle)
    .bind(now)
    .bind(i64::from(new.sign_count))
    .bind(new.value)
    .execute(conn)
    .await?
    .rows_affected();
    Ok(changed == 1)
}

/// Record a sign-in with the passkey: the new sign count and the time.
pub(crate) async fn record_use(
    conn: &mut SqliteConnection,
    credential_id: &[u8],
    sign_count: u32,
    now: i64,
) -> Result<()> {
    sqlx::query("UPDATE account_passkeys SET sign_count=?,last_used_at=? WHERE credential_id=?")
        .bind(i64::from(sign_count))
        .bind(now)
        .bind(credential_id)
        .execute(conn)
        .await?;
    Ok(())
}

/// Replace the sealed value of `user_id`'s passkey (a new label, or the "possibly copied"
/// mark); `false` when that account has no such passkey.
pub(crate) async fn write_value(
    conn: &mut SqliteConnection,
    credential_id: &[u8],
    user_id: &str,
    value: &[u8],
) -> Result<bool> {
    let changed =
        sqlx::query("UPDATE account_passkeys SET value=? WHERE credential_id=? AND user_id=?")
            .bind(value)
            .bind(credential_id)
            .bind(user_id)
            .execute(conn)
            .await?
            .rows_affected();
    Ok(changed == 1)
}

/// Remove one of `user_id`'s passkeys; `false` when that account has no such passkey.
pub(crate) async fn remove(
    conn: &mut SqliteConnection,
    credential_id: &[u8],
    user_id: &str,
) -> Result<bool> {
    let changed = sqlx::query("DELETE FROM account_passkeys WHERE credential_id=? AND user_id=?")
        .bind(credential_id)
        .bind(user_id)
        .execute(conn)
        .await?
        .rows_affected();
    Ok(changed == 1)
}

/// Remove every passkey of `user_id` (administrator help, host recovery command).
pub(crate) async fn remove_all(conn: &mut SqliteConnection, user_id: &str) -> Result<()> {
    sqlx::query("DELETE FROM account_passkeys WHERE user_id=?")
        .bind(user_id)
        .execute(conn)
        .await?;
    Ok(())
}
