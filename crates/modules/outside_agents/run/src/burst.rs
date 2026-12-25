//! Calls close together count as one message of the person, so that using the tools directly is
//! neither free nor dearer than asking the agent (docs/outside-agents/direct-tools.md, section 7).
use anyhow::Result;
use sqlx::SqlitePool;
use webagent_access::authority::LiveAccess;
use webagent_access::outside_access::Settings;
use webagent_access::run_limits::lower;

/// The newest burst of a connection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Burst {
    pub id: String,
    pub first_at: i64,
    pub last_at: i64,
    pub calls: i64,
}

impl Burst {
    /// The newest burst of `connection`, over or not.
    pub async fn newest(pool: &SqlitePool, connection: &str) -> Result<Option<Self>> {
        let row: Option<(String, i64, i64, i64)> = sqlx::query_as(
            "SELECT burst_id,MIN(created_at),MAX(created_at),COUNT(*) FROM outside_calls \
             WHERE connection_id=?1 AND burst_id=(SELECT burst_id FROM outside_calls \
             WHERE connection_id=?1 ORDER BY created_at DESC,rowid DESC LIMIT 1) \
             GROUP BY burst_id",
        )
        .bind(connection)
        .fetch_optional(pool)
        .await?;
        Ok(row.map(|(id, first_at, last_at, calls)| Self {
            id,
            first_at,
            last_at,
            calls,
        }))
    }

    /// Whether it is not over at `now`, whatever the number of its calls.
    pub fn recent(&self, now: i64, settings: &Settings) -> bool {
        now - self.last_at < i64::from(settings.burst_gap_minutes) * 60
            && now - self.first_at < i64::from(settings.burst_max_minutes) * 60
    }

    /// Whether a call at `now` still belongs to it, when a burst holds at most `most` calls.
    pub fn goes_on(&self, now: i64, settings: &Settings, most: u32) -> bool {
        self.recent(now, settings) && self.calls < i64::from(most)
    }
}

/// How many calls one burst may have: the steps the caller's own runs may have.
pub(crate) fn most_calls(access: &LiveAccess, settings: &Settings) -> u32 {
    lower(
        access.capability_level.runtime.max_steps,
        access.run_limits_of_plan().max_steps,
    )
    .unwrap_or(settings.burst_max_calls)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_ends_with_a_pause_with_its_hour_and_with_its_calls() {
        let settings = Settings::default();
        let burst = Burst {
            id: "b".into(),
            first_at: 0,
            last_at: 3_000,
            calls: 5,
        };
        assert!(burst.goes_on(3_599, &settings, 6));
        assert!(!burst.goes_on(3_599, &settings, 5));
        assert!(!burst.goes_on(3_600, &settings, 6));
        let quiet = Burst {
            last_at: 0,
            ..burst
        };
        assert!(quiet.goes_on(599, &settings, 6));
        assert!(!quiet.goes_on(600, &settings, 6));
    }
}
