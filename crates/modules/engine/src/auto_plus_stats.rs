//! Auto-plus measurements (docs/auto-plus.md, "Measurement"): one row each time a chat would
//! have moved up to Auto-plus, would have stopped, would have come back, or dropped a trigger,
//! in the shared `app.db`, read by the Performance tracker page. Rows hold fixed words, numbers,
//! tool names and error classes only: no text, no ids. Rows are queued for the shared-database
//! writer ([`crate::usage_writer`]) as Scout's are, so a run never waits on `app.db`. Rows older
//! than [`RETENTION_DAYS`] are deleted by each day's first write.
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::sync::atomic::{AtomicI64, Ordering};
use webagent_auto_plus::Event as Step;

/// Days of rows kept (the tracker's longest window is 365 days).
pub const RETENTION_DAYS: i64 = 366;
/// Longest tool name or error class stored.
const MAX_LABEL: usize = 64;
/// Exception names stored as they are; any other is stored as `exception:other`, so a name
/// from someone's own code never reaches the page.
const KNOWN_EXCEPTIONS: [&str; 26] = [
    "AssertionError",
    "AttributeError",
    "ConnectionError",
    "Error",
    "FileNotFoundError",
    "ImportError",
    "IndentationError",
    "IndexError",
    "JSONDecodeError",
    "KeyError",
    "ModuleNotFoundError",
    "NameError",
    "NotImplementedError",
    "OSError",
    "PermissionError",
    "RangeError",
    "RecursionError",
    "ReferenceError",
    "RuntimeError",
    "StopIteration",
    "SyntaxError",
    "TimeoutError",
    "TypeError",
    "UnicodeDecodeError",
    "ValueError",
    "ZeroDivisionError",
];

/// One measurement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// `would_move_up`, `would_stop`, `would_end` or `dropped`.
    pub kind: &'static str,
    /// What made the chat due: `step` or `error` (column `cause`).
    pub trigger: &'static str,
    /// `would_move_up`: `near` when the repeated error's exact line differed, else `exact`
    /// (`step` triggers: empty); `would_stop`: `task_budget`, `task_budget_other_step` or
    /// `hour_cap`; `would_end`: `step_succeeded`, `call_limit` or `call_limit_untried` (the
    /// agent never tried the step again); `dropped`: `already_on`, `stale` or `other_task`.
    pub outcome: &'static str,
    /// `would_end`: model calls from the move up to its end; 0 otherwise.
    pub calls: u32,
    /// The tool of the step that triggered.
    pub tool: String,
    /// The repeated error's class (`rustc:E0308`, `test_failed`, `kind:not_found`, ...).
    pub class: String,
}

impl Event {
    /// The row of one step event of the counting rules.
    pub fn of(step: &Step) -> Self {
        match step {
            Step::WouldMoveUp {
                trigger,
                near,
                tool,
                class,
            } => Self::new("would_move_up", trigger.as_str(), "", 0, tool, class)
                .near(*near, *trigger),
            Step::WouldStop {
                trigger,
                reason,
                tool,
                class,
            } => Self::new("would_stop", trigger.as_str(), reason, 0, tool, class),
            Step::WouldEnd {
                trigger,
                outcome,
                calls,
                tool,
            } => Self::new(
                "would_end",
                trigger.as_str(),
                outcome.as_str(),
                *calls,
                tool,
                "",
            ),
            Step::Dropped {
                trigger,
                reason,
                tool,
            } => Self::new("dropped", trigger.as_str(), reason, 0, tool, ""),
        }
    }

    fn new(
        kind: &'static str,
        trigger: &'static str,
        outcome: &'static str,
        calls: u32,
        tool: &str,
        class: &str,
    ) -> Self {
        Self {
            kind,
            trigger,
            outcome,
            calls,
            tool: label(tool),
            class: class_label(class),
        }
    }

    fn near(mut self, near: bool, trigger: webagent_auto_plus::Trigger) -> Self {
        if trigger == webagent_auto_plus::Trigger::Error {
            self.outcome = if near { "near" } else { "exact" };
        }
        self
    }
}

/// `text` kept to letters, digits and `_ . : -`, at most [`MAX_LABEL`] characters.
fn label(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-'))
        .take(MAX_LABEL)
        .collect()
}

/// An error class as stored: an exception name outside [`KNOWN_EXCEPTIONS`] is `other`.
fn class_label(class: &str) -> String {
    match class.strip_prefix("exception:") {
        Some(name) if !KNOWN_EXCEPTIONS.contains(&name) => "exception:other".to_owned(),
        _ => label(class),
    }
}

const TABLE: &str = "CREATE TABLE IF NOT EXISTS auto_plus_events(seq INTEGER PRIMARY KEY \
    AUTOINCREMENT,day INTEGER NOT NULL,kind TEXT NOT NULL,cause TEXT NOT NULL,outcome TEXT \
    NOT NULL,calls INTEGER NOT NULL,tool TEXT NOT NULL DEFAULT '',class TEXT NOT NULL \
    DEFAULT '')";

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
        "INSERT INTO auto_plus_events(day,kind,cause,outcome,calls,tool,class) \
         VALUES(?,?,?,?,?,?,?)",
    )
    .bind(day)
    .bind(event.kind)
    .bind(event.trigger)
    .bind(event.outcome)
    .bind(i64::from(event.calls))
    .bind(&event.tool)
    .bind(&event.class)
    .execute(pool)
    .await?;
    if PRUNED.swap(day, Ordering::AcqRel) != day {
        sqlx::query("DELETE FROM auto_plus_events WHERE day<?")
            .bind(day - RETENTION_DAYS)
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Records one measurement; a failed write is logged, never retried by the caller.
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
    let record = crate::usage_writer::Record::Action("auto_plus_event", queued);
    if crate::usage_writer::submit(pool, record).await.is_err() {
        if let Err(error) = write(pool, &event, day).await {
            tracing::warn!("Auto-plus measurement not recorded: {error}");
        }
    }
}

/// The last `days` days (today included): the moves up that would have happened, how many of
/// the error triggers were near repeats, how the moves would have ended (an `early` end is a
/// success within one model call, a move that would not have helped), the stops and dropped
/// triggers, and the tools and error classes that triggered most.
pub async fn summary(pool: &SqlitePool, days: i64) -> Result<Value> {
    sqlx::query(TABLE).execute(pool).await?;
    let since = today() - days;
    let rows: Vec<(String, String, String, i64, i64, i64)> = sqlx::query_as(
        "SELECT kind,cause,outcome,COUNT(*),CAST(AVG(calls) AS INTEGER),\
         SUM(CASE WHEN calls<=1 THEN 1 ELSE 0 END) FROM auto_plus_events WHERE day>? \
         GROUP BY kind,cause,outcome ORDER BY kind,cause,outcome",
    )
    .bind(since)
    .fetch_all(pool)
    .await?;
    let rows: Vec<Value> = rows
        .into_iter()
        .map(|(kind, trigger, outcome, count, calls, within_one)| {
            json!({"kind":kind,"trigger":trigger,"outcome":outcome,"count":count,
                "average_calls":calls,"within_one_call":within_one})
        })
        .collect();
    let count = |kind: &str, outcome: Option<&str>| {
        rows.iter()
            .filter(|row| row["kind"] == kind && outcome.is_none_or(|o| row["outcome"] == o))
            .map(|row| row["count"].as_i64().unwrap_or(0))
            .sum::<i64>()
    };
    let early: i64 = rows
        .iter()
        .filter(|row| row["kind"] == "would_end" && row["outcome"] == "step_succeeded")
        .map(|row| row["within_one_call"].as_i64().unwrap_or(0))
        .sum();
    let top = |column: &'static str| async move {
        let query = format!(
            "SELECT {column},COUNT(*) FROM auto_plus_events WHERE day>? AND \
             kind='would_move_up' GROUP BY {column} ORDER BY COUNT(*) DESC,{column} LIMIT 10"
        );
        let rows: Vec<(String, i64)> = sqlx::query_as(&query).bind(since).fetch_all(pool).await?;
        Ok::<Value, anyhow::Error>(json!(rows
            .into_iter()
            .map(|(name, count)| json!({"name":name,"count":count}))
            .collect::<Vec<_>>()))
    };
    Ok(json!({
        "would_move_up": count("would_move_up", None),
        "error_triggers": count("would_move_up", Some("exact")) + count("would_move_up", Some("near")),
        "near_repeats": count("would_move_up", Some("near")),
        "ended_by_success": count("would_end", Some("step_succeeded")),
        "ended_early": early,
        "ended_by_call_limit": count("would_end", Some("call_limit"))
            + count("would_end", Some("call_limit_untried")),
        "ended_untried": count("would_end", Some("call_limit_untried")),
        "would_stop": count("would_stop", None),
        "dropped": count("dropped", None),
        "tools": top("tool").await?,
        "classes": top("class").await?,
        "rows": rows,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use webagent_auto_plus::{Outcome, Trigger};

    fn up(trigger: Trigger, near: bool, tool: &str, class: &str) -> Event {
        Event::of(&Step::WouldMoveUp {
            trigger,
            near,
            tool: tool.into(),
            class: class.into(),
        })
    }

    fn end(trigger: Trigger, outcome: Outcome, calls: u32) -> Event {
        Event::of(&Step::WouldEnd {
            trigger,
            outcome,
            calls,
            tool: "shell".into(),
        })
    }

    #[tokio::test]
    async fn moves_ends_stops_and_drops_are_summed_with_their_shares() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        let events = [
            up(Trigger::Step, false, "shell", ""),
            up(Trigger::Error, false, "shell", "rustc:E0308"),
            up(Trigger::Error, true, "python", "exception:KeyError"),
            end(Trigger::Step, Outcome::StepSucceeded, 1),
            end(Trigger::Step, Outcome::StepSucceeded, 4),
            end(Trigger::Error, Outcome::CallLimit, 10),
            end(Trigger::Step, Outcome::CallLimitUntried, 10),
            Event::of(&Step::WouldStop {
                trigger: Trigger::Error,
                reason: "task_budget",
                tool: "shell".into(),
                class: String::new(),
            }),
            Event::of(&Step::Dropped {
                trigger: Trigger::Step,
                reason: "stale",
                tool: "shell".into(),
            }),
        ];
        for event in &events {
            write(&pool, event, today()).await.unwrap();
        }
        let totals = summary(&pool, 7).await.unwrap();
        assert_eq!(totals["would_move_up"], 3);
        assert_eq!(totals["error_triggers"], 2);
        assert_eq!(totals["near_repeats"], 1);
        assert_eq!(totals["ended_by_success"], 2);
        assert_eq!(totals["ended_early"], 1);
        assert_eq!(totals["ended_by_call_limit"], 2);
        assert_eq!(totals["ended_untried"], 1);
        assert_eq!(
            (totals["would_stop"].clone(), totals["dropped"].clone()),
            (json!(1), json!(1))
        );
        assert_eq!(totals["tools"][0], json!({"name":"shell","count":2}));
        // Rows past the window are left out.
        write(&pool, &events[0], today() - 30).await.unwrap();
        assert_eq!(summary(&pool, 7).await.unwrap()["would_move_up"], 3);
    }

    #[test]
    fn labels_keep_only_fixed_words_and_known_exception_names() {
        assert_eq!(class_label("exception:KeyError"), "exception:KeyError");
        assert_eq!(
            class_label("exception:AcmeBillingFailure"),
            "exception:other"
        );
        assert_eq!(class_label("rustc:E0308"), "rustc:E0308");
        assert_eq!(label("tool name; DROP"), "toolnameDROP");
        assert_eq!(label(&"x".repeat(200)).len(), MAX_LABEL);
        assert_eq!(up(Trigger::Step, true, "shell", "").outcome, "");
        assert_eq!(up(Trigger::Error, true, "shell", "").outcome, "near");
    }
}
