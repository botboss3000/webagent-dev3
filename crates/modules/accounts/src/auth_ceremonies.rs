//! The one writer of `auth_ceremonies`: WebAuthn challenges (5 minutes, single use).
//!
//! A challenge is 32 random bytes; only its SHA-256 is stored. Each row names its purpose and
//! what it is bound to: the account and a digest of the sign-in (registration and
//! re-authentication) or of the second-step token; a passkey sign-in challenge is bound to
//! nothing. For registration the row also keeps the random user handle that was offered. A
//! challenge is used at most once, whatever the outcome of the check it allows. Rows are
//! deleted an hour after they expired, in bounded batches whenever a challenge is issued.
use anyhow::Result;
use rand::RngCore;
use sha2::{Digest, Sha256};
use sqlx::{Row, SqliteConnection, SqlitePool};

/// Adding a passkey (signed in).
pub(crate) const REGISTER: &str = "passkey_register";
/// Signing in with a passkey alone (signed out).
pub(crate) const LOGIN: &str = "passkey_login";
/// The second sign-in step after a correct password.
pub(crate) const STEP: &str = "passkey_step";
/// A fresh proof for one sign-in.
pub(crate) const REAUTH: &str = "passkey_reauth";
/// Life of a challenge.
pub(crate) const LIFE_SECONDS: i64 = 5 * 60;
const KEEP_SECONDS: i64 = 60 * 60;
const PRUNE_ROWS: i64 = 500;

/// Create the table and its index in the application database.
pub(crate) async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS auth_ceremonies(challenge_hash BLOB PRIMARY KEY,
            purpose TEXT NOT NULL,user_id TEXT,bound BLOB,handle BLOB,created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,used_at INTEGER);
        CREATE INDEX IF NOT EXISTS auth_ceremonies_end ON auth_ceremonies(expires_at);",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Remove every challenge bound to `user_id` (an expired guest's removal).
pub(crate) async fn remove_user(conn: &mut SqliteConnection, user_id: &str) -> Result<()> {
    sqlx::query("DELETE FROM auth_ceremonies WHERE user_id=?")
        .bind(user_id)
        .execute(conn)
        .await?;
    Ok(())
}

/// What a challenge is bound to.
pub(crate) struct Binding<'a> {
    pub purpose: &'a str,
    pub user_id: Option<&'a str>,
    pub bound: Option<&'a [u8]>,
}

/// Issue a challenge for `binding` (and the offered user `handle`); returns the challenge.
pub(crate) async fn issue(
    conn: &mut SqliteConnection,
    binding: &Binding<'_>,
    handle: Option<&[u8]>,
    now: i64,
) -> Result<[u8; 32]> {
    sqlx::query(
        "DELETE FROM auth_ceremonies WHERE challenge_hash IN (SELECT challenge_hash FROM \
         auth_ceremonies WHERE expires_at<? LIMIT ?)",
    )
    .bind(now - KEEP_SECONDS)
    .bind(PRUNE_ROWS)
    .execute(&mut *conn)
    .await?;
    let mut challenge = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut challenge);
    sqlx::query(
        "INSERT INTO auth_ceremonies(challenge_hash,purpose,user_id,bound,handle,created_at,\
         expires_at) VALUES(?,?,?,?,?,?,?)",
    )
    .bind(Sha256::digest(challenge).to_vec())
    .bind(binding.purpose)
    .bind(binding.user_id)
    .bind(binding.bound)
    .bind(handle)
    .bind(now)
    .bind(now + LIFE_SECONDS)
    .execute(conn)
    .await?;
    Ok(challenge)
}

/// Use `challenge` once for exactly `binding`. `None` when it is unknown, used, expired or
/// bound to anything else; otherwise the handle it offered (empty when none).
pub(crate) async fn consume(
    conn: &mut SqliteConnection,
    challenge: &[u8],
    binding: &Binding<'_>,
    now: i64,
) -> Result<Option<Vec<u8>>> {
    let row = sqlx::query(
        "UPDATE auth_ceremonies SET used_at=? WHERE challenge_hash=? AND purpose=? \
         AND user_id IS ? AND bound IS ? AND used_at IS NULL AND expires_at>? RETURNING handle",
    )
    .bind(now)
    .bind(Sha256::digest(challenge).to_vec())
    .bind(binding.purpose)
    .bind(binding.user_id)
    .bind(binding.bound)
    .bind(now)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(|row| row.get::<Option<Vec<u8>>, _>("handle").unwrap_or_default()))
}
