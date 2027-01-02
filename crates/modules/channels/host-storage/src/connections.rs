//! `channel_connections`: one row per bot (or number) an agent uses. One messaging account serves
//! one agent: `account_digest` is unique. The bot token is not here but in its own sealed record,
//! which `value` names.
use anyhow::Result;
use serde_json::Value;
use sqlx::{sqlite::SqliteRow, Row};
use webagent_host_core::StoreCore;

/// A connection as stored; `detail` is the sealed part, opened.
#[derive(Clone, Debug)]
pub struct Connection {
    pub id: String,
    pub agent_id: String,
    pub app: String,
    /// `working`, `off`, `attention` or `removed`.
    pub state: String,
    pub hook_digest: Vec<u8>,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
    /// Name, settings, the credential's record name, who changed it last.
    pub detail: Value,
}

pub struct NewConnection<'a> {
    pub id: &'a str,
    pub agent_id: &'a str,
    pub app: &'a str,
    pub account_digest: &'a [u8],
    pub hook_digest: &'a [u8],
    pub detail: &'a Value,
    pub now: i64,
}

fn read(store: &StoreCore, row: &SqliteRow) -> Result<Connection> {
    Ok(Connection {
        id: row.get("id"),
        agent_id: row.get("agent_id"),
        app: row.get("app"),
        state: row.get("state"),
        hook_digest: row.get("hook_digest"),
        revision: row.get("revision"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        detail: store.unseal(&row.get::<Vec<u8>, _>("value"))?,
    })
}

const COLUMNS: &str = "id,agent_id,app,state,hook_digest,revision,created_at,updated_at,value";

/// Store a new connection, `working`. `Ok(Err(()))` when the messaging account already serves
/// an agent (this one or another): the caller says so without naming that agent. A removed
/// row of the same agent is taken up again with its senders, so their chats go on; a removed row
/// of another agent is replaced.
pub async fn add_connection(
    store: &StoreCore,
    new: &NewConnection<'_>,
) -> Result<Result<String, ()>> {
    let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
    let before: Option<(String, String, String)> =
        sqlx::query_as("SELECT id,agent_id,state FROM channel_connections WHERE account_digest=?")
            .bind(new.account_digest)
            .fetch_optional(&mut *tx)
            .await?;
    let sealed = store.seal(new.detail)?;
    let id = match before {
        Some((_, _, state)) if state != "removed" => return Ok(Err(())),
        Some((id, agent, _)) if agent == new.agent_id => {
            sqlx::query(
                "UPDATE channel_connections SET state='working',hook_digest=?,value=?,\
                 revision=revision+1,updated_at=?,removed_at=NULL WHERE id=?",
            )
            .bind(new.hook_digest)
            .bind(&sealed)
            .bind(new.now)
            .bind(&id)
            .execute(&mut *tx)
            .await?;
            id
        }
        other => {
            if let Some((old, _, _)) = other {
                sqlx::query("DELETE FROM channel_people WHERE connection_id=?")
                    .bind(&old)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("DELETE FROM channel_connections WHERE id=?")
                    .bind(&old)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query(
                "INSERT INTO channel_connections(id,agent_id,app,state,account_digest,hook_digest,\
                 revision,created_at,updated_at,value) VALUES(?,?,?,'working',?,?,1,?,?,?)",
            )
            .bind(new.id)
            .bind(new.agent_id)
            .bind(new.app)
            .bind(new.account_digest)
            .bind(new.hook_digest)
            .bind(new.now)
            .bind(new.now)
            .bind(&sealed)
            .execute(&mut *tx)
            .await?;
            new.id.to_owned()
        }
    };
    tx.commit().await?;
    Ok(Ok(id))
}

/// The connection `id`, whatever its state.
pub async fn connection(store: &StoreCore, id: &str) -> Result<Option<Connection>> {
    let row = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM channel_connections WHERE id=?"
    ))
    .bind(id)
    .fetch_optional(&store.app_pool)
    .await?;
    row.as_ref().map(|row| read(store, row)).transpose()
}

/// The agent's connections that are not removed, oldest first.
pub async fn connections_of(store: &StoreCore, agent: &str) -> Result<Vec<Connection>> {
    let rows = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM channel_connections WHERE agent_id=? AND state<>'removed' \
         ORDER BY created_at,id"
    ))
    .bind(agent)
    .fetch_all(&store.app_pool)
    .await?;
    rows.iter().map(|row| read(store, row)).collect()
}

/// Change the state (and the sealed part, when given) of connection `id` at `revision`; false
/// when it changed meanwhile or is removed.
pub async fn set_state(
    store: &StoreCore,
    id: &str,
    revision: i64,
    state: &str,
    detail: Option<&Value>,
    now: i64,
) -> Result<bool> {
    anyhow::ensure!(
        matches!(state, "working" | "off" | "attention"),
        "unknown connection state"
    );
    let sealed = detail.map(|detail| store.seal(detail)).transpose()?;
    let changed = sqlx::query(
        "UPDATE channel_connections SET state=?,value=COALESCE(?,value),revision=revision+1,\
         updated_at=? WHERE id=? AND revision=? AND state<>'removed'",
    )
    .bind(state)
    .bind(sealed)
    .bind(now)
    .bind(id)
    .bind(revision)
    .execute(&store.app_pool)
    .await?;
    Ok(changed.rows_affected() == 1)
}

/// Mark connection `id` removed: nothing more is received or sent for it. Its waiting parts end
/// as `failed`, its live messages as `done` (so no answer is written for them later), and a part
/// being sent now cannot come back to `due` ([`crate::settle`]). Its senders stay, so the same bot connected again within the time
/// senders are kept finds them. False when it was removed already.
pub async fn remove_connection(store: &StoreCore, id: &str, now: i64) -> Result<bool> {
    let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
    let changed = sqlx::query(
        "UPDATE channel_connections SET state='removed',removed_at=?,revision=revision+1,\
         updated_at=? WHERE id=? AND state<>'removed'",
    )
    .bind(now)
    .bind(now)
    .bind(id)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if changed {
        sqlx::query(
            "UPDATE channel_outbox SET state='failed',state_at=? \
             WHERE connection_id=? AND state='due'",
        )
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE channel_inbox SET state='done',state_at=? \
             WHERE connection_id=? AND state IN ('received','admitted')",
        )
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(changed)
}
