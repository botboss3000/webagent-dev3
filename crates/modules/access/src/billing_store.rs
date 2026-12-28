//! What the billing connection writes to the billing tables of `app.db` (docs/billing.md). Only
//! the API process's connection calls these; what follows from the tables is in `billing_link`.
//! Times are Unix seconds given by the caller.
use crate::billing::messages::Heard;
use crate::billing::Config;
use crate::billing_link::{Link, Situation, State};
use anyhow::Result;
use sqlx::{Row, SqliteConnection, SqlitePool};
use std::sync::Arc;
use webagent_usage::catalog_calls::{self, Confirmed};

/// The `billing_link` row as the connection needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Standing {
    pub link: Link,
    pub alert_after: i64,
    pub billing_id: Option<String>,
    pub charging_since: Option<i64>,
    pub prices_revision: i64,
    pub newest_change: i64,
    pub read_call_id: Option<String>,
    /// Administrators were told about the clock that runs now.
    pub alerted: bool,
}

async fn standing_in(db: &mut SqliteConnection) -> Result<Standing> {
    let row = sqlx::query("SELECT * FROM billing_link WHERE id=1")
        .fetch_one(db)
        .await?;
    Ok(Standing {
        link: Link::of(&row)?,
        alert_after: row.try_get("alert_after")?,
        billing_id: row.try_get("billing_id")?,
        charging_since: row.try_get("charging_since")?,
        prices_revision: row.try_get("prices_revision")?,
        newest_change: row.try_get("newest_change")?,
        read_call_id: row.try_get("read_call_id")?,
        alerted: row.try_get::<i64, _>("alerted")? != 0,
    })
}

pub async fn standing(pool: &SqlitePool) -> Result<Standing> {
    standing_in(&mut *pool.acquire().await?).await
}

/// Takes over the settings `config`. Switching off stops every clock; switching on again starts
/// them now, or everybody would pause at once for the time billing was switched off.
pub async fn follow(pool: &SqlitePool, config: &Config, now: i64) -> Result<()> {
    // Right of `=` stand the values from before the statement.
    sqlx::query(
        "UPDATE billing_link SET switched_on=?1,
            lost_at=CASE WHEN ?1=0 THEN NULL
                WHEN switched_on=0 AND first_connected_at IS NOT NULL THEN ?2 ELSE lost_at END,
            check_needed_at=CASE WHEN ?1=0 THEN NULL
                WHEN switched_on=0 AND state='check_needed' THEN ?2 ELSE check_needed_at END,
            clock_floor=CASE WHEN ?1=1 AND switched_on=0 AND first_connected_at IS NOT NULL
                THEN ?2 ELSE clock_floor END,
            alerted=CASE WHEN ?1=0 THEN 0 ELSE alerted END,
            offers=CASE WHEN ?1=0 THEN NULL ELSE offers END,
            alert_after=?3,pause_after=?4 WHERE id=1",
    )
    .bind(config.socket_path.is_some())
    .bind(now)
    .bind(i64::try_from(config.alert_after_minutes)?)
    .bind(i64::try_from(config.pause_after_minutes)?)
    .execute(pool)
    .await?;
    Ok(())
}

/// There is no connection: nothing is for sale, and the clock starts unless it already runs.
/// Also at the start of the API, so a restart during an outage does not start it again.
pub async fn lost(pool: &SqlitePool, now: i64) -> Result<()> {
    sqlx::query(
        "UPDATE billing_link SET offers=NULL,
            lost_at=CASE WHEN switched_on=1 AND first_connected_at IS NOT NULL
                THEN COALESCE(lost_at,?) ELSE lost_at END WHERE id=1",
    )
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

/// Where the clock of `link` stands for calls that become unconfirmed again at `now`: the start
/// of a clock that is running, else now. Read before anything that clears or moves a clock.
async fn floor(db: &mut SqliteConnection, link: &Link, now: i64) -> Result<i64> {
    let unconfirmed = catalog_calls::first_unconfirmed(db, link.read_seq).await?;
    Ok(link.clock_start(unconfirmed).map_or(now, |at| at.min(now)))
}

/// Stores the answer to the greeting. Another `billing_id` than before starts over: position 0
/// and that answer's price revision.
pub async fn greeted(pool: &SqlitePool, billing_id: &str, heard: &Heard, now: i64) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let before = standing_in(&mut tx).await?;
    if before.billing_id.as_deref() != Some(billing_id) {
        let floor = floor(&mut tx, &before.link, now).await?;
        sqlx::query(
            "UPDATE billing_link SET billing_id=?,read_seq=0,read_call_id=NULL,prices_revision=0,
                charging_since=NULL,clock_floor=? WHERE id=1",
        )
        .bind(billing_id)
        .bind(floor)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "UPDATE billing_link SET first_connected_at=COALESCE(first_connected_at,?),lost_at=NULL
        WHERE id=1",
    )
    .bind(now)
    .execute(&mut *tx)
    .await?;
    remember_in(&mut tx, heard, now).await?;
    Ok(tx.commit().await?)
}

/// Stores what an answer says about billing's state, before anybody uses that answer.
pub async fn remember(pool: &SqlitePool, heard: &Heard, now: i64) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    remember_in(&mut tx, heard, now).await?;
    Ok(tx.commit().await?)
}

async fn remember_in(db: &mut SqliteConnection, heard: &Heard, now: i64) -> Result<()> {
    if let Some((state, reason)) = &heard.state {
        sqlx::query(
            "UPDATE billing_link SET state=?1,check_reason=?2,
                check_needed_at=CASE WHEN ?1='check_needed' THEN COALESCE(check_needed_at,?3) END
            WHERE id=1",
        )
        .bind(state.name())
        .bind(reason)
        .bind(now)
        .execute(&mut *db)
        .await?;
        if *state == State::Waiting {
            // Nobody is charged, so nobody is switched off either.
            sqlx::query("DELETE FROM billing_catalog_access")
                .execute(&mut *db)
                .await?;
        }
    }
    if let Some(since) = heard.charging_since {
        sqlx::query("UPDATE billing_link SET charging_since=? WHERE id=1")
            .bind(since)
            .execute(&mut *db)
            .await?;
    }
    sqlx::query(
        "UPDATE billing_link SET prices_revision=max(prices_revision,?),last_contact_at=?
        WHERE id=1",
    )
    .bind(heard.prices_revision.unwrap_or(0))
    .bind(now)
    .execute(&mut *db)
    .await?;
    Ok(())
}

/// Billing has saved every call up to `after`. False: the call there is gone or another one, so
/// a database was restored, and billing reads from the start again.
pub async fn confirm(
    pool: &SqlitePool,
    after: i64,
    after_call_id: Option<&str>,
    now: i64,
) -> Result<bool> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let before = standing_in(&mut tx).await?;
    let known = match after_call_id {
        Some(call_id) => catalog_calls::is_at(&mut *tx, after, call_id).await?,
        None => after == 0,
    };
    let (seq, call_id) = if known {
        (after, after_call_id)
    } else {
        (0, None)
    };
    if known && seq == before.link.read_seq && call_id == before.read_call_id.as_deref() {
        return Ok(true);
    }
    let floor = if !known || seq < before.link.read_seq {
        Some(floor(&mut tx, &before.link, now).await?)
    } else {
        before.link.clock_floor
    };
    sqlx::query(
        "UPDATE billing_link SET read_seq=?,read_call_id=?,clock_floor=?,last_contact_at=?
        WHERE id=1",
    )
    .bind(seq)
    .bind(call_id)
    .bind(floor)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(known)
}

/// The position up to which recorded calls may be deleted after a week, for the recorder's daily
/// cleaning: billing's while it is on, none otherwise.
#[must_use]
pub fn confirmed(pool: &SqlitePool) -> Confirmed {
    let pool = pool.clone();
    Arc::new(move || {
        let pool = pool.clone();
        Box::pin(async move {
            let link = standing(&pool).await?.link;
            Ok((link.situation() == Situation::On).then_some(link.read_seq))
        })
    })
}

/// Since when billing makes no progress, while that counts.
pub async fn clock_start(pool: &SqlitePool, standing: &Standing) -> Result<Option<i64>> {
    if standing.link.situation() != Situation::On {
        return Ok(None);
    }
    let unconfirmed = catalog_calls::first_unconfirmed(pool, standing.link.read_seq).await?;
    Ok(standing.link.clock_start(unconfirmed))
}

pub async fn set_alerted(db: &mut SqliteConnection, alerted: bool) -> Result<()> {
    sqlx::query("UPDATE billing_link SET alerted=? WHERE id=1")
        .bind(alerted)
        .execute(db)
        .await?;
    Ok(())
}

/// One tier change billing has not confirmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub change: i64,
    pub user_id: String,
    pub tier: String,
    pub source: String,
    pub grant_until: Option<i64>,
    pub paid_until: Option<i64>,
    pub since: i64,
}

/// The oldest tier change that waits for billing.
pub async fn next_change(pool: &SqlitePool) -> Result<Option<Change>> {
    let row = sqlx::query("SELECT * FROM tier_changes ORDER BY change LIMIT 1")
        .fetch_optional(pool)
        .await?;
    row.map(|row| {
        Ok(Change {
            change: row.try_get("change")?,
            user_id: row.try_get("user_id")?,
            tier: row.try_get("tier")?,
            source: row.try_get("source")?,
            grant_until: row.try_get("grant_until")?,
            paid_until: row.try_get("paid_until")?,
            since: row.try_get("since")?,
        })
    })
    .transpose()
}

/// How many tier changes wait for billing.
pub async fn waiting_changes(pool: &SqlitePool) -> Result<i64> {
    Ok(sqlx::query_scalar("SELECT COUNT(*) FROM tier_changes")
        .fetch_one(pool)
        .await?)
}

pub async fn forget_change(pool: &SqlitePool, change: i64) -> Result<()> {
    sqlx::query("DELETE FROM tier_changes WHERE change=?")
        .bind(change)
        .execute(pool)
        .await?;
    Ok(())
}

/// Stores billing's switch for `user`; false: it stood there already.
pub async fn set_switch(
    pool: &SqlitePool,
    user: &str,
    allowed: bool,
    reason: &str,
    now: i64,
) -> Result<bool> {
    let written = sqlx::query(
        "INSERT INTO billing_catalog_access(user_id,allowed,reason,updated_at) VALUES(?,?,?,?)
        ON CONFLICT(user_id) DO UPDATE
            SET allowed=excluded.allowed,reason=excluded.reason,updated_at=excluded.updated_at
            WHERE allowed<>excluded.allowed OR reason<>excluded.reason",
    )
    .bind(user)
    .bind(allowed)
    .bind(reason)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(written.rows_affected() > 0)
}

/// Notes whether `user`'s buying is paused, which their plan summary says; `can_buy` reads it
/// here, since the summary itself is in the person's own database.
pub async fn set_purchases_blocked(pool: &SqlitePool, user: &str, blocked: bool) -> Result<()> {
    let change = if blocked {
        "INSERT OR IGNORE INTO billing_purchases_blocked(user_id) VALUES(?)"
    } else {
        "DELETE FROM billing_purchases_blocked WHERE user_id=?"
    };
    sqlx::query(change).bind(user).execute(pool).await?;
    Ok(())
}

/// Stores what is for sale; false: it stood there already. `offers` is what
/// `messages::read` gives, so equal offers are equal text.
pub async fn set_offers(pool: &SqlitePool, offers: &str) -> Result<bool> {
    let written = sqlx::query("UPDATE billing_link SET offers=?1 WHERE id=1 AND offers IS NOT ?1")
        .bind(offers)
        .execute(pool)
        .await?;
    Ok(written.rows_affected() > 0)
}

/// What is for sale now, as stored.
pub async fn offers(pool: &SqlitePool) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT offers FROM billing_link WHERE id=1")
            .fetch_one(pool)
            .await?,
    )
}

/// How long a handled reference is remembered: billing never sends an older one again.
const REFERENCES_KEPT: i64 = 400 * 86_400;

/// What was handled under a reference before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reference {
    New,
    /// The same message.
    Same,
    /// Another message.
    Other,
}

/// Looks up `reference`; `digest` stands for the message's fields.
pub async fn reference(
    db: &mut SqliteConnection,
    reference: &str,
    digest: &str,
) -> Result<Reference> {
    let stored: Option<String> =
        sqlx::query_scalar("SELECT digest FROM billing_applied WHERE reference=?")
            .bind(reference)
            .fetch_optional(db)
            .await?;
    Ok(match stored {
        None => Reference::New,
        Some(stored) if stored == digest => Reference::Same,
        Some(_) => Reference::Other,
    })
}

/// Records `reference` as handled, in the caller's transaction, and drops those too old.
pub async fn handled(
    db: &mut SqliteConnection,
    reference: &str,
    kind: &str,
    user: &str,
    digest: &str,
    now: i64,
) -> Result<()> {
    sqlx::query("DELETE FROM billing_applied WHERE applied_at<?")
        .bind(now - REFERENCES_KEPT)
        .execute(&mut *db)
        .await?;
    sqlx::query(
        "INSERT INTO billing_applied(reference,kind,user_id,digest,applied_at) VALUES(?,?,?,?,?)",
    )
    .bind(reference)
    .bind(kind)
    .bind(user)
    .bind(digest)
    .bind(now)
    .execute(&mut *db)
    .await?;
    Ok(())
}

#[cfg(test)]
#[path = "billing_store_tests.rs"]
mod tests;
