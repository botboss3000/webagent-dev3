//! `channel_outbox`: the messages to send. They are written with the end of the inbox row they
//! answer, in one transaction, so an answer is never lost between the two and never written twice
//! (`UNIQUE(inbox_id, kind, part)`).
use anyhow::Result;
use serde_json::Value;
use sqlx::Row;
use webagent_host_core::StoreCore;

/// One message to send.
#[derive(Clone, Debug)]
pub struct Outbox {
    pub kind: String,
    /// Chat, text, buttons.
    pub detail: Value,
}

/// A part taken for sending.
#[derive(Clone, Debug)]
pub struct Part {
    pub id: String,
    pub inbox_id: String,
    pub connection_id: String,
    pub kind: String,
    pub part: i64,
    pub tries: i64,
    pub detail: Value,
}

/// How a send of a part ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Settled {
    Sent,
    /// Clearly not taken: due again at this time, unless the tries are used up.
    Again(i64),
    /// May have arrived: never sent again.
    Unknown,
    /// Refused for good.
    Failed,
}

/// End inbox row `inbox` (in state `from`) as `answered` and add `parts` to the outbox, in one
/// transaction; false when the row was not in `from` any more, and then nothing is added.
pub async fn answer(
    store: &StoreCore,
    inbox: &str,
    from: &str,
    parts: &[Outbox],
    now: i64,
) -> Result<bool> {
    let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
    let connection: Option<String> = sqlx::query_scalar(
        "UPDATE channel_inbox SET state='answered',state_at=? WHERE id=? AND state=? \
         RETURNING connection_id",
    )
    .bind(now)
    .bind(inbox)
    .bind(from)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(connection) = connection else {
        return Ok(false);
    };
    for (number, part) in parts.iter().enumerate() {
        sqlx::query(
            "INSERT OR IGNORE INTO channel_outbox(id,inbox_id,connection_id,kind,part,state,\
             due_at,state_at,value) VALUES(?,?,?,?,?,'due',?,?,?)",
        )
        .bind(webagent_host_core::uuid())
        .bind(inbox)
        .bind(&connection)
        .bind(&part.kind)
        .bind(i64::try_from(number)?)
        .bind(now)
        .bind(now)
        .bind(store.seal(&part.detail)?)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(true)
}

/// Whether a part is due now.
pub async fn due(store: &StoreCore, now: i64) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM channel_outbox WHERE state='due' AND due_at<=?)",
    )
    .bind(now)
    .fetch_one(&store.app_pool)
    .await?)
}

/// Take the oldest due part whose earlier parts of the same answer are all out of the way, and
/// mark it `sending` before anything is sent.
pub async fn take(store: &StoreCore, now: i64) -> Result<Option<Part>> {
    let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
    let row = sqlx::query(
        "SELECT o.id,o.inbox_id,o.connection_id,o.kind,o.part,o.tries,o.value FROM channel_outbox o \
         WHERE o.state='due' AND o.due_at<=? AND NOT EXISTS(SELECT 1 FROM channel_outbox e \
           WHERE e.inbox_id=o.inbox_id AND e.part<o.part AND e.kind=o.kind \
           AND e.state IN ('due','sending')) \
         ORDER BY o.due_at,o.inbox_id,o.part LIMIT 1",
    )
    .bind(now)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let id: String = row.get("id");
    sqlx::query(
        "UPDATE channel_outbox SET state='sending',tries=tries+1,state_at=? WHERE id=? AND state='due'",
    )
    .bind(now)
    .bind(&id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(Part {
        id,
        inbox_id: row.get("inbox_id"),
        connection_id: row.get("connection_id"),
        kind: row.get("kind"),
        part: row.get("part"),
        tries: row.get::<i64, _>("tries") + 1,
        detail: store.unseal(&row.get::<Vec<u8>, _>("value"))?,
    }))
}

/// Record how sending part `id` ended. [`Settled::Again`] after `most` tries, or once its
/// connection is removed (or gone), is `failed`.
pub async fn settle(
    store: &StoreCore,
    id: &str,
    outcome: Settled,
    most: i64,
    now: i64,
) -> Result<()> {
    let (state, due): (&str, Option<i64>) = match outcome {
        Settled::Sent => ("sent", None),
        Settled::Unknown => ("unknown", None),
        Settled::Failed => ("failed", None),
        Settled::Again(at) => ("due", Some(at)),
    };
    sqlx::query(
        "UPDATE channel_outbox SET state=CASE WHEN ?='due' AND (tries>=? OR NOT EXISTS(\
           SELECT 1 FROM channel_connections c WHERE c.id=channel_outbox.connection_id \
           AND c.state<>'removed')) THEN 'failed' ELSE ? END,\
         due_at=COALESCE(?,due_at),state_at=? WHERE id=? AND state='sending'",
    )
    .bind(state)
    .bind(most)
    .bind(state)
    .bind(due)
    .bind(now)
    .bind(id)
    .execute(&store.app_pool)
    .await?;
    Ok(())
}

/// At start: parts that were being sent when the app stopped may have arrived, so they become
/// `unknown` and are never sent again. How many.
pub async fn sending_after_restart(store: &StoreCore, now: i64) -> Result<u64> {
    let changed =
        sqlx::query("UPDATE channel_outbox SET state='unknown',state_at=? WHERE state='sending'")
            .bind(now)
            .execute(&store.app_pool)
            .await?;
    Ok(changed.rows_affected())
}
