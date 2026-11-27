//! The one writer of `account_tokens`: one-time tokens for links sent by mail (email
//! verification now; password reset and the second sign-in step later).
//!
//! A token is 32 random bytes written as 64 hex characters; only its SHA-256 is stored. Plain
//! columns hold the digest, owner, purpose, times and the address lookup value; what the token
//! is bound to (the address and the account generation) is sealed in `value`. Issuing a token
//! retires the account's older unused tokens of the same purpose (they stay as rows so the
//! durable per-account caps keep counting them). A token is used at most once, inside the same
//! transaction as the change it allows. Rows are deleted 7 days after they were used or
//! expired, in bounded batches whenever a token is issued.
use anyhow::Result;
use rand::RngCore;
use sha2::{Digest, Sha256};
use sqlx::{Row, SqliteConnection, SqlitePool};

/// Email verification links.
pub(crate) const VERIFY_EMAIL: &str = "verify_email";
/// Password reset links.
pub(crate) const PASSWORD_RESET: &str = "password_reset";
const RETENTION_SECONDS: i64 = 7 * 24 * 60 * 60;
const PRUNE_ROWS: i64 = 500;

/// Create the table and its indexes in the application database.
pub(crate) async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS account_tokens(token_hash BLOB PRIMARY KEY,
            user_id TEXT NOT NULL,purpose TEXT NOT NULL,to_lookup BLOB,created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,used_at INTEGER,value BLOB NOT NULL);
        CREATE INDEX IF NOT EXISTS account_tokens_owner
            ON account_tokens(user_id,purpose,created_at);
        CREATE INDEX IF NOT EXISTS account_tokens_end ON account_tokens(expires_at);",
    )
    .execute(pool)
    .await?;
    Ok(())
}

fn digest(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// Whether `token` has the shape of an issued token (64 lower-case hex characters).
pub(crate) fn well_formed(token: &str) -> bool {
    token.len() == 64
        && token
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Issue a new token for (`user_id`, `purpose`) bound to the sealed `value`, retiring the
/// account's older unused ones of that purpose; returns the token (never stored).
pub(crate) async fn issue(
    conn: &mut SqliteConnection,
    user_id: &str,
    purpose: &str,
    to_lookup: Option<&[u8]>,
    value: &[u8],
    now: i64,
    life_seconds: i64,
) -> Result<String> {
    prune(conn, now).await?;
    sqlx::query(
        "UPDATE account_tokens SET used_at=? WHERE user_id=? AND purpose=? AND used_at IS NULL",
    )
    .bind(now)
    .bind(user_id)
    .bind(purpose)
    .execute(&mut *conn)
    .await?;
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let token = crate::address_lookup::hex(&bytes);
    sqlx::query(
        "INSERT INTO account_tokens(token_hash,user_id,purpose,to_lookup,created_at,expires_at,\
         value) VALUES(?,?,?,?,?,?,?)",
    )
    .bind(digest(&token))
    .bind(user_id)
    .bind(purpose)
    .bind(to_lookup)
    .bind(now)
    .bind(now + life_seconds)
    .bind(value)
    .execute(conn)
    .await?;
    Ok(token)
}

/// Tokens of `purpose` issued to `user_id` since `since` (used, retired or not).
pub(crate) async fn issued_since(
    conn: &mut SqliteConnection,
    user_id: &str,
    purpose: &str,
    since: i64,
) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM account_tokens WHERE user_id=? AND purpose=? AND created_at>?",
    )
    .bind(user_id)
    .bind(purpose)
    .bind(since)
    .fetch_one(conn)
    .await?)
}

/// Use `token` once for `purpose`: the owner and sealed value when it exists, is unused and
/// unexpired; `None` for every other case.
pub(crate) async fn consume(
    conn: &mut SqliteConnection,
    token: &str,
    purpose: &str,
    now: i64,
) -> Result<Option<(String, Vec<u8>)>> {
    if !well_formed(token) {
        return Ok(None);
    }
    let row = sqlx::query(
        "UPDATE account_tokens SET used_at=? WHERE token_hash=? AND purpose=? \
         AND used_at IS NULL AND expires_at>? RETURNING user_id,value",
    )
    .bind(now)
    .bind(digest(token))
    .bind(purpose)
    .bind(now)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(|row| (row.get("user_id"), row.get("value"))))
}

/// The newest usable token's sealed value for (`user_id`, `purpose`), if any.
pub(crate) async fn pending(
    pool: &SqlitePool,
    user_id: &str,
    purpose: &str,
    now: i64,
) -> Result<Option<Vec<u8>>> {
    Ok(sqlx::query_scalar(
        "SELECT value FROM account_tokens WHERE user_id=? AND purpose=? AND used_at IS NULL \
         AND expires_at>? ORDER BY created_at DESC LIMIT 1",
    )
    .bind(user_id)
    .bind(purpose)
    .bind(now)
    .fetch_optional(pool)
    .await?)
}

/// Retire every unused token of (`user_id`, `purpose`).
pub(crate) async fn retire(
    conn: &mut SqliteConnection,
    user_id: &str,
    purpose: &str,
    now: i64,
) -> Result<()> {
    sqlx::query(
        "UPDATE account_tokens SET used_at=? WHERE user_id=? AND purpose=? AND used_at IS NULL",
    )
    .bind(now)
    .bind(user_id)
    .bind(purpose)
    .execute(conn)
    .await?;
    Ok(())
}

/// Retire every unused token of `user_id`, whatever its purpose (a password change).
pub(crate) async fn retire_all(conn: &mut SqliteConnection, user_id: &str, now: i64) -> Result<()> {
    sqlx::query("UPDATE account_tokens SET used_at=? WHERE user_id=? AND used_at IS NULL")
        .bind(now)
        .bind(user_id)
        .execute(conn)
        .await?;
    Ok(())
}

/// Retention: rows used or expired more than 7 days ago, at most [`PRUNE_ROWS`] per call.
async fn prune(conn: &mut SqliteConnection, now: i64) -> Result<()> {
    sqlx::query(
        "DELETE FROM account_tokens WHERE token_hash IN (SELECT token_hash FROM account_tokens \
         WHERE MIN(COALESCE(used_at,expires_at),expires_at)<? LIMIT ?)",
    )
    .bind(now - RETENTION_SECONDS)
    .bind(PRUNE_ROWS)
    .execute(conn)
    .await?;
    Ok(())
}
