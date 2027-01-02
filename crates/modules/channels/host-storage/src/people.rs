//! `channel_people`: one row per (connection, sender). The sender's id is only a digest here;
//! the address to answer to, the name and the language are sealed. One sender of one bot is one
//! guest: the same sender of another bot is another row and another guest.
use anyhow::Result;
use serde_json::Value;
use sqlx::Row;
use webagent_host_core::StoreCore;

#[derive(Clone, Debug)]
pub struct Person {
    pub id: String,
    pub connection_id: String,
    pub user_id: String,
    /// `visitor` or `blocked`.
    pub state: String,
    pub last_in_at: i64,
    /// When the one refusal line was sent, so it is sent once.
    pub told_at: Option<i64>,
    /// Address, name, language, the chat in use.
    pub detail: Value,
}

/// The sender with `sender_digest` of `connection`; when there is none and `new` gives a guest
/// and its details, that guest becomes the sender, once: a second caller at the same time gets
/// the first one's row, and its own guest was not used (the caller removes it).
pub async fn person(
    store: &StoreCore,
    connection: &str,
    sender_digest: &[u8],
    new: Option<(&str, &str, &Value)>,
    now: i64,
) -> Result<Option<Person>> {
    if let Some((id, user, detail)) = new {
        sqlx::query(
            "INSERT OR IGNORE INTO channel_people(id,connection_id,sender_digest,user_id,state,\
             created_at,last_in_at,value) VALUES(?,?,?,?,'visitor',?,?,?)",
        )
        .bind(id)
        .bind(connection)
        .bind(sender_digest)
        .bind(user)
        .bind(now)
        .bind(now)
        .bind(store.seal(detail)?)
        .execute(&store.app_pool)
        .await?;
    }
    let row = sqlx::query(
        "SELECT id,connection_id,user_id,state,last_in_at,told_at,value FROM channel_people \
         WHERE connection_id=? AND sender_digest=?",
    )
    .bind(connection)
    .bind(sender_digest)
    .fetch_optional(&store.app_pool)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    Ok(Some(Person {
        id: row.get("id"),
        connection_id: row.get("connection_id"),
        user_id: row.get("user_id"),
        state: row.get("state"),
        last_in_at: row.get("last_in_at"),
        told_at: row.get("told_at"),
        detail: store.unseal(&row.get::<Vec<u8>, _>("value"))?,
    }))
}

/// Block or let in again sender `id` of `connection`. A blocked sender is never admitted and
/// never becomes a new visitor, since the row stays.
pub async fn block(store: &StoreCore, connection: &str, id: &str, blocked: bool) -> Result<bool> {
    let state = if blocked { "blocked" } else { "visitor" };
    let changed = sqlx::query(
        "UPDATE channel_people SET state=?,told_at=NULL WHERE id=? AND connection_id=?",
    )
    .bind(state)
    .bind(id)
    .bind(connection)
    .execute(&store.app_pool)
    .await?;
    Ok(changed.rows_affected() == 1)
}

/// Note a message of sender `id`: when it came and, when given, its new details.
pub async fn touch(store: &StoreCore, id: &str, now: i64, detail: Option<&Value>) -> Result<()> {
    let sealed = detail.map(|detail| store.seal(detail)).transpose()?;
    sqlx::query(
        "UPDATE channel_people SET last_in_at=MAX(last_in_at,?),value=COALESCE(?,value) WHERE id=?",
    )
    .bind(now)
    .bind(sealed)
    .bind(id)
    .execute(&store.app_pool)
    .await?;
    Ok(())
}

/// Whether sender `id` is to be told why they get no answer: true once, until they are let in
/// or blocked anew.
pub async fn tell_once(store: &StoreCore, id: &str, now: i64) -> Result<bool> {
    let changed = sqlx::query("UPDATE channel_people SET told_at=? WHERE id=? AND told_at IS NULL")
        .bind(now)
        .bind(id)
        .execute(&store.app_pool)
        .await?;
    Ok(changed.rows_affected() == 1)
}
