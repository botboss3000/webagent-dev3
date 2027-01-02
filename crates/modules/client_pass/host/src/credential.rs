//! What a website's chat holds after a pass: like the chat's other credentials, in a list of its
//! own. Its row in `embed_pass` decides: without the row the record opens nothing.
use crate::{limits, seconds};
use anyhow::{anyhow, Result};
use serde_json::Value;
use sqlx::SqlitePool;
use webagent_accounts::groups::AccountsId;
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_app_state::App;
use webagent_host_core::now;

/// In front of the digest of a token from a pass.
pub const PREFIX: &str = "embed:pass:";
/// Ended credentials removed with each new one.
const REMOVED_AT_ONCE: i64 = 64;

/// Keeps a new credential `value` of `user` under `key`. Beyond the limit their oldest goes.
pub async fn keep(app: &App, key: &str, user: &str, value: &Value) -> Result<()> {
    let most = limits(app)?.live_credentials_per_person;
    let ends = value["expires"]
        .as_u64()
        .ok_or_else(|| anyhow!("A credential has an end"))?;
    app.store.put(key, value).await?;
    let pool = &app.store.app_pool;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("INSERT INTO embed_pass(credential_key,user_id,expires_at) VALUES(?,?,?)")
        .bind(key)
        .bind(user)
        .bind(seconds(ends))
        .execute(&mut *tx)
        .await?;
    let mut ended: Vec<String> = sqlx::query_scalar(
        "SELECT credential_key FROM embed_pass WHERE user_id=? ORDER BY id DESC LIMIT -1 OFFSET ?",
    )
    .bind(user)
    .bind(most)
    .fetch_all(&mut *tx)
    .await?;
    ended.extend(
        sqlx::query_scalar::<_, String>(
            "SELECT credential_key FROM embed_pass WHERE expires_at<=? LIMIT ?",
        )
        .bind(seconds(now()))
        .bind(REMOVED_AT_ONCE)
        .fetch_all(&mut *tx)
        .await?,
    );
    for key in &ended {
        remove_row(&mut tx, key).await?;
    }
    tx.commit().await?;
    for key in &ended {
        app.store.delete(key).await?;
    }
    Ok(())
}

/// Ends the credential `key` at once.
pub async fn end(app: &App, key: &str) -> Result<()> {
    remove_row(&mut *app.store.app_pool.acquire().await?, key).await?;
    app.store.delete(key).await?;
    Ok(())
}

async fn remove_row(db: &mut sqlx::SqliteConnection, key: &str) -> Result<()> {
    sqlx::query("DELETE FROM embed_pass WHERE credential_key=?")
        .bind(key)
        .execute(db)
        .await?;
    Ok(())
}

async fn listed(pool: &SqlitePool, key: &str) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM embed_pass WHERE credential_key=?)")
            .bind(key)
            .fetch_one(pool)
            .await?,
    )
}

/// Whether the credential `key`, given for `vouched`, still counts: it was not ended, its
/// connection is on and was not off in between, and the key that signed the pass is still there.
/// Asked at every request and while an answer is shown live. What cannot be read counts as ended.
pub async fn holds(app: &App, key: &str, vouched: &Value) -> bool {
    let holds = async {
        let text = |field: &str| vouched[field].as_str().unwrap_or_default();
        if !listed(&app.store.app_pool, key).await? {
            return Ok(false);
        }
        let group = AccountsId::parse(text("accounts_id"))?;
        let epoch = vouched["epoch"]
            .as_i64()
            .ok_or_else(|| anyhow!("A credential without its connection's state"))?;
        let accounts = GroupAccounts::open(&app.store, group).await?;
        accounts
            .repository()
            .connection_holds(text("connection_id"), epoch, text("kid"))
            .await
    };
    holds.await.unwrap_or_else(|error: anyhow::Error| {
        tracing::warn!(%error, "A website sign-in could not be checked and counts as ended");
        false
    })
}
