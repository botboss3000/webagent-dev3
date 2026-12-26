//! The one owner of `account_tiers`: the plain index of accounts above Free (ids, tier ids and
//! times only, never a decrypted record). Access decides which accounts belong in it.
use crate::{access_records::AccountTransaction, RecordCodec, Repository};
use anyhow::Result;

/// Created on first use, not in [`Repository::initialize`]: until the first tier change the
/// table is missing.
const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS account_tiers(user_id TEXT PRIMARY KEY,tier_id TEXT NOT NULL,admin_tier TEXT NOT NULL,grant_until INTEGER,paid_until INTEGER) WITHOUT ROWID";

/// One row of the plain `account_tiers` index: an account above Free and where it comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TierRow {
    pub user_id: String,
    pub tier_id: String,
    pub admin_tier: String,
    pub grant_until: Option<u64>,
    pub paid_until: Option<u64>,
}

/// The columns of [`TierRow`] as stored.
type StoredRow = (String, String, String, Option<i64>, Option<i64>);

fn from_stored((user_id, tier_id, admin_tier, grant, paid): StoredRow) -> TierRow {
    TierRow {
        user_id,
        tier_id,
        admin_tier,
        grant_until: grant.and_then(|v| u64::try_from(v).ok()),
        paid_until: paid.and_then(|v| u64::try_from(v).ok()),
    }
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
        sqlx::query("INSERT INTO account_tiers(user_id,tier_id,admin_tier,grant_until,paid_until) VALUES(?,?,?,?,?) ON CONFLICT(user_id) DO UPDATE SET tier_id=excluded.tier_id,admin_tier=excluded.admin_tier,grant_until=excluded.grant_until,paid_until=excluded.paid_until")
            .bind(user_id)
            .bind(&row.tier_id)
            .bind(&row.admin_tier)
            .bind(row.grant_until.and_then(|until| i64::try_from(until).ok()))
            .bind(row.paid_until.and_then(|until| i64::try_from(until).ok()))
            .execute(&mut *tx.0)
            .await?;
        Ok(())
    }
    /// Accounts above Free (no account record is decrypted). An account changed before this
    /// index existed appears at its next tier change.
    pub async fn accounts_above_free(&self) -> Result<Vec<TierRow>> {
        sqlx::query(SCHEMA).execute(self.app_pool).await?;
        let rows: Vec<StoredRow> = sqlx::query_as(
            "SELECT user_id,tier_id,admin_tier,grant_until,paid_until FROM account_tiers ORDER BY user_id",
        )
        .fetch_all(self.app_pool)
        .await?;
        Ok(rows.into_iter().map(from_stored).collect())
    }
    /// One account's row (`None`: on Free or not yet indexed). Does not create the table, so a
    /// missing one is an error.
    pub async fn tier_row(&self, user_id: &str) -> Result<Option<TierRow>> {
        let row: Option<StoredRow> = sqlx::query_as(
            "SELECT user_id,tier_id,admin_tier,grant_until,paid_until FROM account_tiers WHERE user_id=?",
        )
        .bind(user_id)
        .fetch_optional(self.app_pool)
        .await?;
        Ok(row.map(from_stored))
    }
}
