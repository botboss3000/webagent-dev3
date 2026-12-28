//! The one owner of `account_tiers`: the plain index of accounts above Free (ids, tier ids and
//! times only, never a decrypted record). Access decides which accounts belong in it. The
//! numbered tier changes for the billing service are kept here too, with their counter, because
//! they are written in the account's transaction. What else belongs to billing is Access's.
use crate::{access_records::AccountTransaction, RecordCodec, Repository};
use anyhow::Result;
use sqlx::{Row, SqliteConnection, SqlitePool};

/// Also created on first use, for a store whose start did not run [`ensure_tier_tables`].
const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS account_tiers(user_id TEXT PRIMARY KEY,tier_id TEXT NOT NULL,admin_tier TEXT NOT NULL,grant_until INTEGER,paid_until INTEGER,paid_tier TEXT,since INTEGER) WITHOUT ROWID";

/// The tier changes waiting for billing, and the one row that numbers them: `newest` always
/// rises, and only while `kept` is set is a change itself kept.
const CHANGES: &str = "CREATE TABLE IF NOT EXISTS tier_changes(
        change INTEGER PRIMARY KEY, user_id TEXT NOT NULL, tier TEXT NOT NULL,
        source TEXT NOT NULL, grant_until INTEGER, paid_until INTEGER,
        since INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS tier_change_counter(
        id INTEGER PRIMARY KEY CHECK(id=1), newest INTEGER NOT NULL DEFAULT 0,
        kept INTEGER NOT NULL DEFAULT 0);
    INSERT OR IGNORE INTO tier_change_counter(id) VALUES(1);";

/// How long a change waits for billing.
const CHANGES_KEPT: i64 = 400 * 86_400;

/// Creates the index, the tier changes and their counter, and adds the columns an older release's
/// index does not have. `newest` and `kept` are what an earlier release stored with billing's
/// connection: the counter never falls below that number, and keeping is never switched off by
/// it. Safe when the API and loop processes start together: all of it is one write transaction.
pub async fn ensure_tier_tables(pool: &SqlitePool, newest: i64, kept: bool) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(SCHEMA).execute(&mut *tx).await?;
    let columns: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_info('account_tiers')")
            .fetch_all(&mut *tx)
            .await?;
    for (name, add) in [
        (
            "paid_tier",
            "ALTER TABLE account_tiers ADD COLUMN paid_tier TEXT",
        ),
        (
            "since",
            "ALTER TABLE account_tiers ADD COLUMN since INTEGER",
        ),
    ] {
        if !columns.iter().any(|column| column == name) {
            sqlx::query(add).execute(&mut *tx).await?;
        }
    }
    sqlx::raw_sql(CHANGES).execute(&mut *tx).await?;
    sqlx::query("UPDATE tier_change_counter SET newest=max(newest,?),kept=max(kept,?) WHERE id=1")
        .bind(newest)
        .bind(kept)
        .execute(&mut *tx)
        .await?;
    Ok(tx.commit().await?)
}

/// From now on tier changes are kept for billing. Called before billing's first connection is
/// stored: a stop in between only keeps changes nobody asks for, the other order could lose one.
/// Also drops the changes that waited too long at `now`.
pub async fn keep_tier_changes(pool: &SqlitePool, now: i64) -> Result<()> {
    sqlx::query("UPDATE tier_change_counter SET kept=1 WHERE id=1 AND kept=0")
        .execute(pool)
        .await?;
    forget_late(&mut *pool.acquire().await?, now).await
}

async fn forget_late(db: &mut SqliteConnection, now: i64) -> Result<()> {
    sqlx::query("DELETE FROM tier_changes WHERE since<?")
        .bind(now - CHANGES_KEPT)
        .execute(db)
        .await?;
    Ok(())
}

/// The number of the newest tier change, kept or not.
pub async fn newest_tier_change(pool: &SqlitePool) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT newest FROM tier_change_counter WHERE id=1")
            .fetch_one(pool)
            .await?,
    )
}

/// One tier change billing has not confirmed. Times are Unix seconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaitingChange {
    pub change: i64,
    pub user_id: String,
    pub tier: String,
    pub source: String,
    pub grant_until: Option<i64>,
    pub paid_until: Option<i64>,
    pub since: i64,
}

/// The oldest tier change that waits for billing.
pub async fn next_tier_change(pool: &SqlitePool) -> Result<Option<WaitingChange>> {
    let row = sqlx::query("SELECT * FROM tier_changes ORDER BY change LIMIT 1")
        .fetch_optional(pool)
        .await?;
    row.map(|row| {
        Ok(WaitingChange {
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
pub async fn waiting_tier_changes(pool: &SqlitePool) -> Result<i64> {
    Ok(sqlx::query_scalar("SELECT COUNT(*) FROM tier_changes")
        .fetch_one(pool)
        .await?)
}

/// Billing is done with `change`.
pub async fn forget_tier_change(pool: &SqlitePool, change: i64) -> Result<()> {
    sqlx::query("DELETE FROM tier_changes WHERE change=?")
        .bind(change)
        .execute(pool)
        .await?;
    Ok(())
}

/// One row of the plain `account_tiers` index: an account above Free and where it comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TierRow {
    pub user_id: String,
    pub tier_id: String,
    pub admin_tier: String,
    pub grant_until: Option<u64>,
    /// The paid grant's tier and end.
    pub paid_tier: Option<String>,
    pub paid_until: Option<u64>,
    /// When what billing hears of this account last changed; `None`: not known. Writing a row
    /// without it keeps the stored one.
    pub since: Option<u64>,
}

/// One change of an account's tier as billing hears it (`tier_changes`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TierChange {
    pub tier: String,
    pub source: &'static str,
    pub grant_until: Option<u64>,
    pub paid_until: Option<u64>,
    /// When it took effect: a grant's own end when it ran out, not when that was noticed.
    pub since: u64,
}

const COLUMNS: &str = "user_id,tier_id,admin_tier,grant_until,paid_tier,paid_until,since";

/// The columns of [`TierRow`] as stored.
type StoredRow = (
    String,
    String,
    String,
    Option<i64>,
    Option<String>,
    Option<i64>,
    Option<i64>,
);

fn from_stored(
    (user_id, tier_id, admin_tier, grant, paid_tier, paid, since): StoredRow,
) -> TierRow {
    let time = |value: Option<i64>| value.and_then(|v| u64::try_from(v).ok());
    TierRow {
        user_id,
        tier_id,
        admin_tier,
        grant_until: time(grant),
        paid_tier,
        paid_until: time(paid),
        since: time(since),
    }
}

/// A time as SQLite stores it.
fn stored_time(time: Option<u64>) -> Option<i64> {
    time.and_then(|time| i64::try_from(time).ok())
}

impl<C: RecordCodec> Repository<'_, C> {
    /// Creates the table when missing, then writes `row`, or removes `user_id`'s row when `None`.
    pub async fn index_tier_in(
        &self,
        tx: &mut AccountTransaction,
        user_id: &str,
        row: Option<&TierRow>,
    ) -> Result<()> {
        sqlx::query(SCHEMA).execute(&mut *tx.0).await?;
        let Some(row) = row else {
            sqlx::query("DELETE FROM account_tiers WHERE user_id=?")
                .bind(user_id)
                .execute(&mut *tx.0)
                .await?;
            return Ok(());
        };
        sqlx::query("INSERT INTO account_tiers(user_id,tier_id,admin_tier,grant_until,paid_tier,paid_until,since) VALUES(?,?,?,?,?,?,?) ON CONFLICT(user_id) DO UPDATE SET tier_id=excluded.tier_id,admin_tier=excluded.admin_tier,grant_until=excluded.grant_until,paid_tier=excluded.paid_tier,paid_until=excluded.paid_until,since=COALESCE(excluded.since,since)")
            .bind(user_id)
            .bind(&row.tier_id)
            .bind(&row.admin_tier)
            .bind(stored_time(row.grant_until))
            .bind(&row.paid_tier)
            .bind(stored_time(row.paid_until))
            .bind(stored_time(row.since))
            .execute(&mut *tx.0)
            .await?;
        Ok(())
    }
    /// Gives each of `user_id`'s `changes` the next change number, in the transaction that makes
    /// them. The number always rises; the change itself is kept for billing only once billing
    /// was ever connected, so an installation without it collects no rows.
    pub async fn note_tier_changes_in(
        &self,
        tx: &mut AccountTransaction,
        user_id: &str,
        changes: &[TierChange],
    ) -> Result<()> {
        for change in changes {
            let (number, kept): (i64, bool) = sqlx::query_as(
                "UPDATE tier_change_counter SET newest=newest+1 WHERE id=1 RETURNING newest,kept",
            )
            .fetch_one(&mut *tx.0)
            .await?;
            if kept {
                sqlx::query("INSERT INTO tier_changes(change,user_id,tier,source,grant_until,paid_until,since) VALUES(?,?,?,?,?,?,?)")
                    .bind(number)
                    .bind(user_id)
                    .bind(&change.tier)
                    .bind(change.source)
                    .bind(stored_time(change.grant_until))
                    .bind(stored_time(change.paid_until))
                    .bind(i64::try_from(change.since)?)
                    .execute(&mut *tx.0)
                    .await?;
            }
        }
        Ok(())
    }
    /// The whole index inside the caller's transaction.
    pub async fn tier_rows_in(&self, tx: &mut AccountTransaction) -> Result<Vec<TierRow>> {
        sqlx::query(SCHEMA).execute(&mut *tx.0).await?;
        let rows: Vec<StoredRow> = sqlx::query_as(&format!("SELECT {COLUMNS} FROM account_tiers"))
            .fetch_all(&mut *tx.0)
            .await?;
        Ok(rows.into_iter().map(from_stored).collect())
    }
    /// The whole index by account id, and the newest change number, both of one moment.
    pub async fn tier_rows_and_change(&self) -> Result<(Vec<TierRow>, i64)> {
        let mut tx = self.app_pool.begin().await?;
        let rows: Vec<StoredRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM account_tiers ORDER BY user_id"
        ))
        .fetch_all(&mut *tx)
        .await?;
        let newest = sqlx::query_scalar("SELECT newest FROM tier_change_counter WHERE id=1")
            .fetch_one(&mut *tx)
            .await?;
        Ok((rows.into_iter().map(from_stored).collect(), newest))
    }
    /// Accounts above Free (no account record is decrypted). An account changed before this
    /// index existed appears at its next tier change.
    pub async fn accounts_above_free(&self) -> Result<Vec<TierRow>> {
        sqlx::query(SCHEMA).execute(self.app_pool).await?;
        let rows: Vec<StoredRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM account_tiers ORDER BY user_id"
        ))
        .fetch_all(self.app_pool)
        .await?;
        Ok(rows.into_iter().map(from_stored).collect())
    }
    /// One account's row (`None`: on Free or not yet indexed). Does not create the table, so a
    /// missing one is an error.
    pub async fn tier_row(&self, user_id: &str) -> Result<Option<TierRow>> {
        let row: Option<StoredRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM account_tiers WHERE user_id=?"
        ))
        .bind(user_id)
        .fetch_optional(self.app_pool)
        .await?;
        Ok(row.map(from_stored))
    }
}
