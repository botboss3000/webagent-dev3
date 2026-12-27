//! The "stopped by the safety check" mark of one agent (#519), kept outside the agent's own
//! database because that file is what is not trusted. It has two parts and either one closes the
//! agent: the row in the application database's `agent_stops` (the reason and the time) and the
//! file `db/agent_stops/<agent>`, which every connection to an agent's database looks for
//! ([`crate::pool`]), so a mark set by one process counts at once for pools other processes
//! already hold. Only a passed full check removes the mark; a mark that cannot be read counts
//! as set.
use anyhow::{anyhow, Result};
use sqlx::{Row, SqlitePool};
use std::path::{Path, PathBuf};

/// The agent is closed until it passes the full check again. The text names no reason: people
/// who may see it read it from [`find`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("This agent is unavailable: stopped by the safety check")
    }
}
impl std::error::Error for Stopped {}

/// Whether `error` says that an agent is stopped.
pub fn is_stopped(error: &anyhow::Error) -> bool {
    error.downcast_ref::<Stopped>().is_some()
}

/// One stopped agent, for its owner and administrators.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stop {
    pub agent_id: String,
    pub reason: String,
    /// Unix seconds.
    pub stopped_at: i64,
    /// Identifies this mark, so a check that began before a newer mark cannot remove that one.
    pub token: String,
}

/// The longest reason kept, in characters.
const REASON_LIMIT: usize = 500;

fn file(root: &Path, agent: &str) -> PathBuf {
    root.join("db/agent_stops").join(agent)
}

fn returned_file(root: &Path, agent: &str) -> PathBuf {
    root.join("db/agent_returns").join(agent)
}

/// The content of a mark or return file; None only when there is no such file.
fn read(file: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(file) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Whether the file part of `agent`'s mark is set. Anything but "no such file" counts as set.
/// `agent` must be a valid agent id; the shared default agent is never stopped.
pub fn closed(root: &Path, agent: &str) -> bool {
    agent != "shared_default" && present(&file(root, agent))
}

fn present(file: &Path) -> bool {
    !matches!(std::fs::symlink_metadata(file),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

/// Which return after a stop `agent` is on; None when it never was stopped. A pool or key from
/// before the last return may belong to a replaced file and is not used again.
pub fn returned(root: &Path, agent: &str) -> Result<Option<String>> {
    Ok(read(&returned_file(root, agent))?)
}

/// What closes the pool of one agent's database, looked at whenever a connection is opened or
/// taken from the pool.
#[derive(Debug)]
pub(crate) struct Gate {
    stop: PathBuf,
    returned: PathBuf,
    /// The agent's return when the pool was opened.
    at: Option<String>,
}

impl Gate {
    /// The gate of the agent whose database is at `path`
    /// (`<root>/agent_data/<agent>/<agent>.db`); None for every other database and for the
    /// shared default agent.
    pub(crate) fn of(path: &Path) -> Result<Option<Self>> {
        let parts = || {
            let folder = path.parent()?;
            let family = folder.parent()?;
            let agent = folder.file_name()?.to_str()?;
            (family.file_name()? == "agent_data" && agent != "shared_default")
                .then_some((family.parent()?, agent))
        };
        let Some((root, agent)) = parts() else {
            return Ok(None);
        };
        Ok(Some(Self {
            stop: file(root, agent),
            returned: returned_file(root, agent),
            at: returned(root, agent)?,
        }))
    }

    pub(crate) fn shut(&self) -> bool {
        present(&self.stop) || !read(&self.returned).is_ok_and(|now| now == self.at)
    }
}

/// Create the mark's table; `agent_directory` must exist. `pending_removals` are memberships of accounts deleted while their
/// agent was stopped; they go before the agent returns.
pub async fn install(app: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS agent_stops(agent_id TEXT PRIMARY KEY,reason TEXT NOT NULL,
            stopped_at INTEGER NOT NULL,token TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS agent_stop_removals(agent_id TEXT NOT NULL,
            user_id TEXT NOT NULL,PRIMARY KEY(agent_id,user_id));",
    )
    .execute(app)
    .await?;
    crate::agent_start::install(app).await?;
    crate::agent_short_names::install(app).await
}

async fn row(connection: &mut sqlx::SqliteConnection, agent: &str) -> Result<Option<Stop>> {
    let row =
        sqlx::query("SELECT agent_id,reason,stopped_at,token FROM agent_stops WHERE agent_id=?")
            .bind(agent)
            .fetch_optional(connection)
            .await?;
    Ok(row.map(|row| Stop {
        agent_id: row.get("agent_id"),
        reason: row.get("reason"),
        stopped_at: row.get("stopped_at"),
        token: row.get("token"),
    }))
}

/// The mark of `agent`, or None. An error means closed. A mark a crash left with one part, or
/// with parts that differ, is made whole here.
pub async fn find(app: &SqlitePool, root: &Path, agent: &str) -> Result<Option<Stop>> {
    let path = file(root, agent);
    let known = row(&mut *app.acquire().await?, agent).await?;
    if known.as_ref().map(|stop| &stop.token) == read(&path)?.as_ref() {
        return Ok(known);
    }
    // Either really half, or read while another process changed it: look again as the one
    // writer.
    let mut tx = app.begin().await?;
    sqlx::query("UPDATE agent_stops SET token=token WHERE agent_id=?")
        .bind(agent)
        .execute(&mut *tx)
        .await?;
    let known = row(&mut tx, agent).await?;
    let marked = read(&path)?;
    if known.as_ref().map(|stop| &stop.token) == marked.as_ref() {
        return Ok(known);
    }
    let reason = known.map_or("The mark was only partly saved".to_owned(), |stop| {
        stop.reason
    });
    let stop = new_stop(agent, reason)?;
    // Nothing when the row was there; without it, this stop was not recorded either.
    crate::agent_start::record_stop(&mut tx, &stop).await?;
    save(&mut tx, root, &stop).await?;
    tx.commit().await?;
    Ok(Some(stop))
}

fn new_stop(agent: &str, reason: String) -> Result<Stop> {
    Ok(Stop {
        agent_id: agent.to_owned(),
        reason,
        stopped_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs() as i64,
        token: uuid::Uuid::new_v4().to_string(),
    })
}

/// Write both parts. The caller holds the application database's one write transaction.
async fn save(connection: &mut sqlx::SqliteConnection, root: &Path, stop: &Stop) -> Result<()> {
    sqlx::query(
        "INSERT INTO agent_stops(agent_id,reason,stopped_at,token) VALUES(?,?,?,?)
        ON CONFLICT(agent_id) DO UPDATE SET reason=excluded.reason,
            stopped_at=excluded.stopped_at,token=excluded.token",
    )
    .bind(&stop.agent_id)
    .bind(&stop.reason)
    .bind(stop.stopped_at)
    .bind(&stop.token)
    .execute(connection)
    .await?;
    write_file(&file(root, &stop.agent_id), &stop.token)
}

/// Replace `path` as a whole, so no reader ever sees half of it.
fn write_file(path: &Path, text: &str) -> Result<()> {
    use std::io::Write;
    let folder = path
        .parent()
        .ok_or_else(|| anyhow!("Mark path has no folder"))?;
    std::fs::create_dir_all(folder)?;
    // No agent id contains a dot.
    let partial = path.with_extension("new");
    let mut output = std::fs::File::create(&partial)?;
    output.write_all(text.as_bytes())?;
    output.sync_all()?;
    std::fs::rename(&partial, path)?;
    // The new name itself must survive a power loss too.
    #[cfg(unix)]
    std::fs::File::open(folder)?.sync_all()?;
    Ok(())
}

/// Stop the registered agent `agent`. Both parts change inside one application-database write,
/// which one process at a time can hold. After an error the agent may be closed already.
pub async fn stop(app: &SqlitePool, root: &Path, agent: &str, reason: &str) -> Result<Stop> {
    // The app's own agents (the default agent and the Designer) stay running.
    if matches!(agent, "shared_default" | "shared_designer") {
        return Err(anyhow!("A built-in agent cannot be stopped"));
    }
    let stop = new_stop(agent, reason.chars().take(REASON_LIMIT).collect())?;
    let mut tx = app.begin().await?;
    // The first statement writes, so a deletion of this agent is either over or waits.
    let registered = sqlx::query("UPDATE agent_directory SET id=id WHERE id=?")
        .bind(agent)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if registered == 0 {
        return Err(anyhow!("Agent not found"));
    }
    // Before the mark, so a second process that stops the same agent changes nothing here.
    crate::agent_start::record_stop(&mut tx, &stop).await?;
    save(&mut tx, root, &stop).await?;
    tx.commit().await?;
    Ok(stop)
}

/// Remove the mark `stop` after its agent passed the full check, with the memberships in
/// `removed` gone from its database. False, with the agent still closed, when a newer mark
/// replaced it or another account was deleted meanwhile. Only the check itself may call this.
pub async fn clear_after_check(
    app: &SqlitePool,
    root: &Path,
    stop: &Stop,
    removed: &[String],
) -> Result<bool> {
    let agent = &stop.agent_id;
    let path = file(root, agent);
    let mut tx = app.begin().await?;
    // The first statement writes, so the reads below see the state no other process can change.
    let cleared = sqlx::query("DELETE FROM agent_stops WHERE agent_id=? AND token=?")
        .bind(agent)
        .bind(&stop.token)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    for user in removed {
        sqlx::query("DELETE FROM agent_stop_removals WHERE agent_id=? AND user_id=?")
            .bind(agent)
            .bind(user)
            .execute(&mut *tx)
            .await?;
    }
    let waiting: i64 =
        sqlx::query_scalar("SELECT count(*) FROM agent_stop_removals WHERE agent_id=?")
            .bind(agent)
            .fetch_one(&mut *tx)
            .await?;
    if cleared == 0 || waiting > 0 || read(&path)?.as_ref() != Some(&stop.token) {
        return Ok(false);
    }
    // Before the mark goes: pools and keys from before the stop must not open again.
    write_file(&returned_file(root, agent), &stop.token)?;
    std::fs::remove_file(&path)?;
    if let Err(error) = tx.commit().await {
        // The row stays, so the file must as well.
        write_file(&path, &stop.token)?;
        return Err(error.into());
    }
    Ok(true)
}

/// Remember that `user`'s membership must go before the stopped `agent` returns. Fails when the
/// agent returned meanwhile: the caller then tries again with its database open.
pub async fn remove_member_later(app: &SqlitePool, agent: &str, user: &str) -> Result<()> {
    let recorded = sqlx::query(
        "INSERT OR REPLACE INTO agent_stop_removals(agent_id,user_id)
        SELECT ?1,?2 WHERE EXISTS(SELECT 1 FROM agent_stops WHERE agent_id=?1)",
    )
    .bind(agent)
    .bind(user)
    .execute(app)
    .await?
    .rows_affected();
    if recorded == 0 {
        return Err(anyhow!("The agent is no longer stopped; try again"));
    }
    Ok(())
}

/// The accounts [`remove_member_later`] recorded for `agent`.
pub async fn members_to_remove(app: &SqlitePool, agent: &str) -> Result<Vec<String>> {
    Ok(
        sqlx::query_scalar("SELECT user_id FROM agent_stop_removals WHERE agent_id=?")
            .bind(agent)
            .fetch_all(app)
            .await?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::open_pool;

    async fn app(root: &Path) -> SqlitePool {
        let app = open_pool(&root.join("db/app.db"), true, false)
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE agent_directory(id TEXT PRIMARY KEY);
            INSERT INTO agent_directory VALUES('a1'),('a2'),('missing')",
        )
        .execute(&app)
        .await
        .unwrap();
        install(&app).await.unwrap();
        app
    }

    /// Every kind of statement on `pool` fails, and soon rather than at the acquire timeout.
    async fn assert_shut(pool: &SqlitePool) {
        for statement in [
            "SELECT 1",
            "SELECT count(*) FROM docs",
            "INSERT INTO docs(key,value) VALUES('late',x'00')",
            "BEGIN IMMEDIATE",
        ] {
            let answer = tokio::time::timeout(
                std::time::Duration::from_secs(3),
                sqlx::query(statement).execute(pool),
            )
            .await
            .expect("refused without a long wait");
            assert!(answer.is_err(), "{statement}");
        }
    }

    #[tokio::test]
    async fn the_built_in_agents_cannot_be_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let app = app(dir.path()).await;
        for agent in ["shared_default", "shared_designer"] {
            let refused = stop(&app, dir.path(), agent, "test").await.unwrap_err();
            assert_eq!(refused.to_string(), "A built-in agent cannot be stopped");
        }
    }

    #[tokio::test]
    async fn a_mark_closes_new_and_already_open_pools_and_creates_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let app = app(root).await;
        let path = root.join("agent_data/a1/a1.db");
        let held = open_pool(&path, false, false).await.unwrap();
        let other = open_pool(&root.join("agent_data/a2/a2.db"), false, false)
            .await
            .unwrap();
        let stop_1 = stop(&app, root, "a1", "reason").await.unwrap();
        assert_shut(&held).await;
        assert!(is_stopped(
            &open_pool(&path, false, false).await.unwrap_err()
        ));
        sqlx::query("SELECT 1").execute(&other).await.unwrap();
        // Set aside for repair: a held pool must not make a new file in its place.
        let aside = root.join("aside.db");
        std::fs::rename(&path, &aside).unwrap();
        assert_shut(&held).await;
        assert!(!path.exists());
        std::fs::rename(&aside, &path).unwrap();
        // After the return a new pool works and shows no late write; the old one stays shut.
        assert!(clear_after_check(&app, root, &stop_1, &[]).await.unwrap());
        assert_shut(&held).await;
        let fresh = open_pool(&path, false, false).await.unwrap();
        let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM docs")
            .fetch_one(&fresh)
            .await
            .unwrap();
        assert_eq!(rows, 0);
        stop(&app, root, "missing", "reason").await.unwrap();
        let missing = root.join("agent_data/missing/missing.db");
        assert!(open_pool(&missing, false, false).await.is_err());
        assert!(!missing.parent().unwrap().exists());
        assert!(stop(&app, root, "unregistered", "reason").await.is_err());
        assert!(!closed(root, "unregistered"));
    }

    #[tokio::test]
    async fn only_the_checked_mark_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let app = app(root).await;
        let old = stop(&app, root, "a1", "old").await.unwrap();
        let new = stop(&app, root, "a1", "new").await.unwrap();
        assert!(!clear_after_check(&app, root, &old, &[]).await.unwrap());
        assert!(closed(root, "a1"));
        assert_eq!(find(&app, root, "a1").await.unwrap(), Some(new.clone()));
        remove_member_later(&app, "a1", "guest").await.unwrap();
        assert!(!clear_after_check(&app, root, &new, &[]).await.unwrap());
        assert_eq!(find(&app, root, "a1").await.unwrap(), Some(new.clone()));
        let removed = members_to_remove(&app, "a1").await.unwrap();
        assert!(clear_after_check(&app, root, &new, &removed).await.unwrap());
        assert!(!closed(root, "a1"));
        assert_eq!(find(&app, root, "a1").await.unwrap(), None);
        assert!(remove_member_later(&app, "a1", "guest").await.is_err());
    }

    #[tokio::test]
    async fn either_part_alone_closes_and_an_unreadable_mark_counts_as_set() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let app = app(root).await;
        stop(&app, root, "a1", "reason").await.unwrap();
        std::fs::remove_file(file(root, "a1")).unwrap();
        let whole = find(&app, root, "a1").await.unwrap().unwrap();
        assert_eq!(whole.reason, "reason");
        assert!(closed(root, "a1"), "the file is put back");
        write_file(&file(root, "a2"), "half").unwrap();
        let half = find(&app, root, "a2").await.unwrap().unwrap();
        // Made whole, so work that needs the row goes on.
        remove_member_later(&app, "a2", "guest").await.unwrap();
        let guest = ["guest".to_owned()];
        assert!(clear_after_check(&app, root, &half, &guest).await.unwrap());
        assert!(!closed(root, "a2"));
        // A folder that is no folder: neither present nor "no such file".
        std::fs::remove_dir_all(root.join("db/agent_stops")).unwrap();
        std::fs::write(root.join("db/agent_stops"), b"").unwrap();
        assert!(closed(root, "a3"));
        assert!(find(&app, root, "a3").await.is_err());
        assert!(!closed(root, "shared_default"));
        assert!(stop(&app, root, "a2", "reason").await.is_err());
        sqlx::query("DROP TABLE agent_stops")
            .execute(&app)
            .await
            .unwrap();
        assert!(find(&app, root, "a5").await.is_err());
    }
}
