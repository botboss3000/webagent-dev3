//! What the message review of an agent used, for the Models pages (docs/model-usage.md). One row
//! per minute and model in the agent's own database: numbers only, no text and no person.
use anyhow::Result;
use sqlx::{Row, SqlitePool};

/// The table, created with the other tables of an agent's database.
pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS review_usage(
    at INTEGER NOT NULL, entry_id TEXT NOT NULL, model TEXT NOT NULL,
    calls INTEGER NOT NULL, input_tokens INTEGER NOT NULL, output_tokens INTEGER NOT NULL,
    cost_usd REAL NOT NULL, unpriced_calls INTEGER NOT NULL,
    PRIMARY KEY(at,entry_id,model)) WITHOUT ROWID;";

/// One answered call of a review model.
#[derive(Debug, Clone, Copy)]
pub struct Used<'a> {
    pub entry: &'a str,
    pub model: &'a str,
    pub input: u64,
    pub output: u64,
    /// As the provider reported it, when it did.
    pub cost: Option<f64>,
}

/// The calls of one minute and model.
#[derive(Debug, Clone, PartialEq)]
pub struct Minute {
    /// Its first second.
    pub at: i64,
    pub entry: String,
    pub model: String,
    pub calls: u64,
    pub input: u64,
    pub output: u64,
    pub cost: f64,
    /// Calls whose cost the provider did not report.
    pub unpriced: u64,
}

pub async fn add(pool: &SqlitePool, used: &Used<'_>, now: i64) -> Result<()> {
    sqlx::query(
        "INSERT INTO review_usage(at,entry_id,model,calls,input_tokens,output_tokens,cost_usd,
         unpriced_calls) VALUES(?,?,?,1,?,?,?,?) ON CONFLICT(at,entry_id,model) DO UPDATE SET
         calls=calls+1,input_tokens=input_tokens+excluded.input_tokens,
         output_tokens=output_tokens+excluded.output_tokens,cost_usd=cost_usd+excluded.cost_usd,
         unpriced_calls=unpriced_calls+excluded.unpriced_calls",
    )
    .bind(now - now.rem_euclid(60))
    .bind(used.entry)
    .bind(used.model)
    .bind(i64::try_from(used.input)?)
    .bind(i64::try_from(used.output)?)
    .bind(used.cost.unwrap_or(0.))
    .bind(i64::from(used.cost.is_none()))
    .execute(pool)
    .await?;
    Ok(())
}

/// Every row, oldest first.
pub async fn all(pool: &SqlitePool) -> Result<Vec<Minute>> {
    let rows = sqlx::query("SELECT * FROM review_usage ORDER BY at,entry_id,model")
        .fetch_all(pool)
        .await?;
    let count = |row: &sqlx::sqlite::SqliteRow, name: &str| -> Result<u64> {
        Ok(u64::try_from(row.try_get::<i64, _>(name)?)?)
    };
    rows.iter()
        .map(|row| {
            Ok(Minute {
                at: row.try_get("at")?,
                entry: row.try_get("entry_id")?,
                model: row.try_get("model")?,
                calls: count(row, "calls")?,
                input: count(row, "input_tokens")?,
                output: count(row, "output_tokens")?,
                cost: row.try_get("cost_usd")?,
                unpriced: count(row, "unpriced_calls")?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn calls_of_one_minute_and_model_share_a_row() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(SCHEMA).execute(&pool).await.unwrap();
        let used = |cost| Used {
            entry: "platform:text",
            model: "text",
            input: 100,
            output: 5,
            cost,
        };
        add(&pool, &used(Some(0.5)), 125).await.unwrap();
        add(&pool, &used(None), 179).await.unwrap();
        add(&pool, &used(None), 180).await.unwrap();
        let rows = all(&pool).await.unwrap();
        assert_eq!(rows.len(), 2);
        let first = &rows[0];
        assert_eq!((first.at, first.calls, first.unpriced), (120, 2, 1));
        assert_eq!((first.input, first.output, first.cost), (200, 10, 0.5));
        assert_eq!((rows[1].at, rows[1].calls), (180, 1));
    }
}
