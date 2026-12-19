//! Scout measurements (docs/scout.md, "Measurements"): one row per Scout step in the shared
//! `app.db` (numbers and ids only, no text), read by the Performance tracker page. In a loop
//! process the row is queued for its shared-database writer ([`crate::usage_writer`]), so a
//! run never waits on `app.db`. Rows older than [`RETENTION_DAYS`] are deleted by each day's
//! first write.
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::sync::atomic::{AtomicI64, Ordering};

/// Days of rows kept (the tracker's longest window is 365 days).
pub const RETENTION_DAYS: i64 = 366;

/// One Scout step's numbers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Event {
    pub tool: String,
    /// search, decision, helper or none.
    pub picked_by: String,
    /// The model that picked (empty for search and none).
    pub model: String,
    pub total_lines: u64,
    pub kept_lines: u64,
    /// Bytes of the whole text Scout read, and of what reached the agent.
    pub source_bytes: u64,
    pub kept_bytes: u64,
    pub millis: u64,
}

const TABLE: &str = "CREATE TABLE IF NOT EXISTS scout_events(seq INTEGER PRIMARY KEY \
    AUTOINCREMENT,day INTEGER NOT NULL,tool TEXT NOT NULL,picked_by TEXT NOT NULL,model TEXT \
    NOT NULL,total_lines INTEGER NOT NULL,kept_lines INTEGER NOT NULL,source_bytes INTEGER NOT \
    NULL,kept_bytes INTEGER NOT NULL,millis INTEGER NOT NULL)";

/// The last UTC day this process pruned old rows.
static PRUNED: AtomicI64 = AtomicI64::new(-1);

fn today() -> i64 {
    crate::usage_ledger::day(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs()),
    )
}

async fn write(pool: &SqlitePool, event: &Event, day: i64) -> Result<()> {
    sqlx::query(TABLE).execute(pool).await?;
    sqlx::query(
        "INSERT INTO scout_events(day,tool,picked_by,model,total_lines,kept_lines,source_bytes,\
         kept_bytes,millis) VALUES(?,?,?,?,?,?,?,?,?)",
    )
    .bind(day)
    .bind(&event.tool)
    .bind(&event.picked_by)
    .bind(&event.model)
    .bind(event.total_lines as i64)
    .bind(event.kept_lines as i64)
    .bind(event.source_bytes as i64)
    .bind(event.kept_bytes as i64)
    .bind(event.millis as i64)
    .execute(pool)
    .await?;
    if PRUNED.swap(day, Ordering::AcqRel) != day {
        sqlx::query("DELETE FROM scout_events WHERE day<?")
            .bind(day - RETENTION_DAYS)
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Records one step; a failed write is logged, never retried by the caller.
pub async fn record(pool: &SqlitePool, event: Event) {
    let day = today();
    let queued = {
        let pool = pool.clone();
        let event = event.clone();
        crate::usage_writer::action(move || {
            let pool = pool.clone();
            let event = event.clone();
            async move { write(&pool, &event, day).await }
        })
    };
    let record = crate::usage_writer::Record::Action("scout_event", queued);
    if crate::usage_writer::submit(pool, record).await.is_err() {
        if let Err(error) = write(pool, &event, day).await {
            tracing::warn!("Scout measurement not recorded: {error}");
        }
    }
}

/// The last `days` days (today included): per tool and per pick, the calls, average time,
/// and the bytes Scout read against the bytes that reached the agent.
pub async fn summary(pool: &SqlitePool, days: i64) -> Result<Value> {
    sqlx::query(TABLE).execute(pool).await?;
    let rows: Vec<(String, String, i64, i64, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT tool,picked_by,COUNT(*),CAST(AVG(millis) AS INTEGER),SUM(source_bytes),\
         SUM(kept_bytes),SUM(total_lines),SUM(kept_lines) FROM scout_events WHERE day>? \
         GROUP BY tool,picked_by ORDER BY tool,picked_by",
    )
    .bind(today() - days)
    .fetch_all(pool)
    .await?;
    let rows: Vec<Value> = rows
        .into_iter()
        .map(
            |(tool, picked_by, calls, millis, source, kept, total, kept_lines)| {
                json!({"tool":tool,"picked_by":picked_by,"calls":calls,"average_ms":millis,
                "source_bytes":source,"kept_bytes":kept,"total_lines":total,
                "kept_lines":kept_lines})
            },
        )
        .collect();
    let sum = |key: &str| {
        rows.iter()
            .map(|row| row[key].as_i64().unwrap_or(0))
            .sum::<i64>()
    };
    let narrowed: i64 = rows
        .iter()
        .filter(|row| row["picked_by"] != "none")
        .map(|row| row["calls"].as_i64().unwrap_or(0))
        .sum();
    Ok(json!({
        "calls": sum("calls"),
        "narrowed": narrowed,
        "source_bytes": sum("source_bytes"),
        "kept_bytes": sum("kept_bytes"),
        "rows": rows,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn steps_are_summed_per_tool_and_pick() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        for (picked_by, millis) in [("decision", 100), ("decision", 300), ("none", 5)] {
            let event = Event {
                tool: "file_read".into(),
                picked_by: picked_by.into(),
                source_bytes: 10_000,
                kept_bytes: if picked_by == "none" { 10_000 } else { 1_000 },
                millis,
                ..Event::default()
            };
            write(&pool, &event, today()).await.unwrap();
        }
        let summary = summary(&pool, 7).await.unwrap();
        assert_eq!(summary["calls"], 3);
        assert_eq!(summary["narrowed"], 2);
        assert_eq!(summary["kept_bytes"], 12_000);
        assert_eq!(summary["rows"][0]["picked_by"], "decision");
        assert_eq!(summary["rows"][0]["average_ms"], 200);
    }
}
