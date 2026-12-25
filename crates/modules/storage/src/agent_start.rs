//! What a start keeps in the application database beside the stop marks (#519): the programs that
//! once completed a start, when agents were stopped, and each agent's last known name. None of
//! it depends on an agent's own database.
use anyhow::Result;
use sqlx::SqlitePool;

/// A second agent stopped within this time points to a common cause.
const RECENT_SECONDS: i64 = 7 * 24 * 60 * 60;

/// Create the tables; `agent_directory` must exist. The trigger takes a deleted agent's name
/// along, whichever way it is deleted.
pub(crate) async fn install(app: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS started_programs(program TEXT PRIMARY KEY,
            first_ready_at INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS agent_stop_times(agent_id TEXT PRIMARY KEY,
            reason TEXT NOT NULL,stopped_at INTEGER NOT NULL,reported INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS agent_names(agent_id TEXT PRIMARY KEY,name TEXT NOT NULL,
            seen_at INTEGER NOT NULL);
        CREATE TRIGGER IF NOT EXISTS agent_names_deleted AFTER DELETE ON agent_directory
        BEGIN DELETE FROM agent_names WHERE agent_id=OLD.id; END;",
    )
    .execute(app)
    .await?;
    Ok(())
}

/// Whether `program` (role and fingerprint of the file) completed a start before.
pub async fn started_before(app: &SqlitePool, program: &str) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM started_programs WHERE program=?)")
            .bind(program)
            .fetch_one(app)
            .await?,
    )
}

/// Record that `program` is ready: from now on its starts are ordinary restarts.
pub async fn started(app: &SqlitePool, program: &str) -> Result<()> {
    sqlx::query(
        "INSERT OR IGNORE INTO started_programs(program,first_ready_at) VALUES(?,unixepoch())",
    )
    .bind(program)
    .execute(app)
    .await?;
    Ok(())
}

/// Record a new stop in the write that sets its mark. An agent already marked keeps its first
/// time and is not reported again.
pub(crate) async fn record_stop(
    connection: &mut sqlx::SqliteConnection,
    stop: &crate::agent_stop::Stop,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO agent_stop_times(agent_id,reason,stopped_at,reported)
        SELECT ?1,?2,?3,0 WHERE NOT EXISTS(SELECT 1 FROM agent_stops WHERE agent_id=?1)
        ON CONFLICT(agent_id) DO UPDATE SET reason=excluded.reason,
            stopped_at=excluded.stopped_at,reported=0",
    )
    .bind(&stop.agent_id)
    .bind(&stop.reason)
    .bind(stop.stopped_at)
    .execute(connection)
    .await?;
    Ok(())
}

/// A stop the issue tracker does not have yet.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Unreported {
    pub agent: String,
    pub reason: String,
    pub stopped_at: i64,
    /// Another agent was stopped within the seven days before it.
    pub another: bool,
}

/// The stops to report, the oldest first.
pub async fn unreported(app: &SqlitePool) -> Result<Vec<Unreported>> {
    let rows: Vec<(String, String, i64, bool)> = sqlx::query_as(
        "SELECT s.agent_id,s.reason,s.stopped_at,EXISTS(SELECT 1 FROM agent_stop_times o
            WHERE (o.stopped_at,o.agent_id)<(s.stopped_at,s.agent_id)
            AND o.stopped_at>s.stopped_at-?)
        FROM agent_stop_times s WHERE s.reported=0 ORDER BY s.stopped_at,s.agent_id",
    )
    .bind(RECENT_SECONDS)
    .fetch_all(app)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(agent, reason, stopped_at, another)| Unreported {
            agent,
            reason,
            stopped_at,
            another,
        })
        .collect())
}

/// Record that `stop` is in the issue tracker.
pub async fn reported(app: &SqlitePool, stop: &Unreported) -> Result<()> {
    sqlx::query("UPDATE agent_stop_times SET reported=1 WHERE agent_id=? AND stopped_at=?")
        .bind(&stop.agent)
        .bind(stop.stopped_at)
        .execute(app)
        .await?;
    Ok(())
}

/// Keep `name` as the last known name of the registered `agent`.
pub async fn remember_name(app: &SqlitePool, agent: &str, name: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO agent_names(agent_id,name,seen_at)
        SELECT id,?2,unixepoch() FROM agent_directory WHERE id=?1
        ON CONFLICT(agent_id) DO UPDATE SET name=excluded.name,seen_at=excluded.seen_at
        WHERE name<>excluded.name",
    )
    .bind(agent)
    .bind(name)
    .execute(app)
    .await?;
    Ok(())
}

/// The last known name of `agent`, for its owner and administrators only: None for everybody
/// else, the same as for an agent without one.
pub async fn last_known_name(
    app: &SqlitePool,
    agent: &str,
    user: &str,
    administrator: bool,
) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT n.name FROM agent_names n JOIN agent_directory d ON d.id=n.agent_id
        WHERE n.agent_id=?1 AND (d.owner_id=?2 OR ?3)",
    )
    .bind(agent)
    .bind(user)
    .bind(administrator)
    .fetch_optional(app)
    .await?)
}
