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
/// The second sign-in step after a correct password (5 minutes, at most 5 tries).
pub(crate) const LOGIN_STEP: &str = "login_step";
/// A fresh proof for one sign-in (10 minutes), keyed by that sign-in's record key.
pub(crate) const REAUTH: &str = "reauth";
/// Tries a second-step token allows.
pub(crate) const STEP_TRIES: i64 = 5;
const RETENTION_SECONDS: i64 = 7 * 24 * 60 * 60;
const PRUNE_ROWS: i64 = 500;

/// Create the table and its indexes in the application database.
pub(crate) async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS account_tokens(token_hash BLOB PRIMARY KEY,
            user_id TEXT NOT NULL,purpose TEXT NOT NULL,to_lookup BLOB,created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,used_at INTEGER,value BLOB NOT NULL,
            tries INTEGER NOT NULL DEFAULT 0);
        CREATE INDEX IF NOT EXISTS account_tokens_owner
            ON account_tokens(user_id,purpose,created_at);
        CREATE INDEX IF NOT EXISTS account_tokens_end ON account_tokens(expires_at);",
    )
    .execute(pool)
    .await?;
    // Tables made before second-step tokens existed get the tries counter.
    let has_tries: Option<String> = sqlx::query_scalar(
        "SELECT name FROM pragma_table_info('account_tokens') WHERE name='tries'",
    )
    .fetch_optional(pool)
    .await?;
    if has_tries.is_none() {
        sqlx::query("ALTER TABLE account_tokens ADD COLUMN tries INTEGER NOT NULL DEFAULT 0")
            .execute(pool)
            .await?;
    }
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

/// Look at `token` for `purpose` without using it: the owner and sealed value when it exists,
/// is unused and unexpired; `None` for every other case.
pub(crate) async fn peek(
    conn: &mut SqliteConnection,
    token: &str,
    purpose: &str,
    now: i64,
) -> Result<Option<(String, Vec<u8>)>> {
    if !well_formed(token) {
        return Ok(None);
    }
    let row = sqlx::query(
        "SELECT user_id,value FROM account_tokens WHERE token_hash=? AND purpose=? \
         AND used_at IS NULL AND expires_at>?",
    )
    .bind(digest(token))
    .bind(purpose)
    .bind(now)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(|row| (row.get("user_id"), row.get("value"))))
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

/// Count one try of a second-step token: its owner, sealed value and try number while it is
/// unused, unexpired and under [`STEP_TRIES`]; `None` otherwise (the token is then dead). The
/// token stays usable until [`consume`] succeeds.
pub(crate) async fn try_step(
    conn: &mut SqliteConnection,
    token: &str,
    now: i64,
) -> Result<Option<(String, Vec<u8>)>> {
    if !well_formed(token) {
        return Ok(None);
    }
    let row = sqlx::query(
        "UPDATE account_tokens SET tries=tries+1 WHERE token_hash=? AND purpose=? \
         AND used_at IS NULL AND expires_at>? AND tries<? RETURNING user_id,value",
    )
    .bind(digest(token))
    .bind(LOGIN_STEP)
    .bind(now)
    .bind(STEP_TRIES)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(|row| (row.get("user_id"), row.get("value"))))
}

/// The owner of a usable second-step token (unused, unexpired, under [`STEP_TRIES`]), without
/// counting a try: a passkey challenge for the step is bound to it.
pub(crate) async fn step_owner(pool: &SqlitePool, token: &str, now: i64) -> Result<Option<String>> {
    if !well_formed(token) {
        return Ok(None);
    }
    Ok(sqlx::query_scalar(
        "SELECT user_id FROM account_tokens WHERE token_hash=? AND purpose=? AND used_at IS NULL \
         AND expires_at>? AND tries<?",
    )
    .bind(digest(token))
    .bind(LOGIN_STEP)
    .bind(now)
    .bind(STEP_TRIES)
    .fetch_optional(pool)
    .await?)
}

/// Record a fresh proof for the sign-in whose record key is `auth_key`.
pub(crate) async fn record_reauth(
    conn: &mut SqliteConnection,
    user_id: &str,
    auth_key: &str,
    value: &[u8],
    now: i64,
) -> Result<()> {
    // Issuing retires the account's earlier proofs (any sign-in): only the newest counts.
    issue(
        conn,
        user_id,
        REAUTH,
        Some(&digest(auth_key)),
        value,
        now,
        600,
    )
    .await?;
    Ok(())
}

/// Whether the sign-in `auth_key` of `user_id` proved itself within the last 10 minutes.
pub(crate) async fn reauth_fresh(
    pool: &SqlitePool,
    user_id: &str,
    auth_key: &str,
    now: i64,
) -> Result<bool> {
    let found: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM account_tokens WHERE user_id=? AND purpose=? AND to_lookup=? \
         AND used_at IS NULL AND expires_at>? LIMIT 1",
    )
    .bind(user_id)
    .bind(REAUTH)
    .bind(digest(auth_key))
    .bind(now)
    .fetch_optional(pool)
    .await?;
    Ok(found.is_some())
}

/// One wrong password or code typed in a sign-in at a re-check (a row per try, keyed by the
/// sign-in, kept as long as other tokens). A password change does not reset the count.
pub(crate) const WRONG_TRY: &str = "wrong_try";
/// A sign-in whose re-checks are refused until the row's `expires_at`.
pub(crate) const RECHECK_PAUSED: &str = "recheck_paused";
/// The purposes whose rows hold an empty value: they only count, so nothing of them is sealed.
pub(crate) const WITHOUT_VALUE: [&str; 2] = [WRONG_TRY, RECHECK_PAUSED];

/// Store a row of `purpose` for the sign-in `auth_key` of `user_id`, ending at `expires_at`.
pub(crate) async fn record_for_sign_in(
    conn: &mut SqliteConnection,
    user_id: &str,
    purpose: &str,
    auth_key: &str,
    now: i64,
    expires_at: i64,
) -> Result<()> {
    prune(conn, now).await?;
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    sqlx::query(
        "INSERT INTO account_tokens(token_hash,user_id,purpose,to_lookup,created_at,expires_at,\
         value) VALUES(?,?,?,?,?,?,x'')",
    )
    .bind(&bytes[..])
    .bind(user_id)
    .bind(purpose)
    .bind(digest(auth_key))
    .bind(now)
    .bind(expires_at)
    .execute(conn)
    .await?;
    Ok(())
}

/// Rows of `purpose` stored for the sign-in `auth_key` of `user_id` after `since`.
pub(crate) async fn count_for_sign_in(
    conn: &mut SqliteConnection,
    user_id: &str,
    purpose: &str,
    auth_key: &str,
    since: i64,
) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM account_tokens WHERE user_id=? AND purpose=? AND to_lookup=? \
         AND created_at>?",
    )
    .bind(user_id)
    .bind(purpose)
    .bind(digest(auth_key))
    .bind(since)
    .fetch_one(conn)
    .await?)
}

/// The latest end of a [`RECHECK_PAUSED`] row of the sign-in `auth_key` still in force.
pub(crate) async fn paused_until(
    conn: &mut SqliteConnection,
    user_id: &str,
    auth_key: &str,
    now: i64,
) -> Result<Option<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT MAX(expires_at) FROM account_tokens WHERE user_id=? AND purpose=? \
         AND to_lookup=? AND expires_at>?",
    )
    .bind(user_id)
    .bind(RECHECK_PAUSED)
    .bind(digest(auth_key))
    .bind(now)
    .fetch_one(conn)
    .await?)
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

/// Remove every token of `user_id`, used or not (an expired guest's removal).
pub(crate) async fn remove_all(conn: &mut SqliteConnection, user_id: &str) -> Result<()> {
    sqlx::query("DELETE FROM account_tokens WHERE user_id=?")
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
