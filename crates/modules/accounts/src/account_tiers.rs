//! The one owner of `account_tiers`: the plain index of accounts above Free (ids, tier ids and
//! times only, never a decrypted record). Access decides which accounts belong in it. The
//! numbered tier changes for the billing service are written here too, because only this crate
//! can write in an account's transaction; Access creates their table (`billing_link::schema`).
use crate::{access_records::AccountTransaction, RecordCodec, Repository};
use anyhow::Result;
use sqlx::SqlitePool;

/// Also created on first use, for a store whose start did not run [`ensure_tier_index`].
const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS account_tiers(user_id TEXT PRIMARY KEY,tier_id TEXT NOT NULL,admin_tier TEXT NOT NULL,grant_until INTEGER,paid_until INTEGER,paid_tier TEXT,since INTEGER) WITHOUT ROWID";

/// Creates the index, and adds the columns an older release's table does not have. Safe when the
/// API and loop processes start together: the check and the change are one write transaction.
pub async fn ensure_tier_index(pool: &SqlitePool) -> Result<()> {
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
    Ok(tx.commit().await?)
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
            let (number, connected): (i64, bool) = sqlx::query_as(
                "UPDATE billing_link SET newest_change=newest_change+1 WHERE id=1
                RETURNING newest_change,first_connected_at IS NOT NULL",
            )
            .fetch_one(&mut *tx.0)
            .await?;
            if connected {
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
        let newest = sqlx::query_scalar("SELECT newest_change FROM billing_link WHERE id=1")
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
