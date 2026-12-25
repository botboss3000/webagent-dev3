//! One look at an agent's database by the start check's own rules, which changes nothing: no
//! table, no row, no file (docs/workflow-foundation.md, "An agent stopped by the safety check").
use super::validate_destination;
use anyhow::Result;
use std::collections::BTreeMap;
use std::time::Duration;
use webagent_store_host::Store;

/// What one look found.
#[derive(Debug, Eq, PartialEq)]
pub enum Look {
    Passed,
    /// Open in this or another process, or SQLite left its side file: nothing is known.
    Busy,
    /// Made by an older version, or new, and not brought up to date by a start yet.
    Older,
    /// The disk, the memory or the number of open files failed; it says nothing on the agent.
    Machine,
    /// The start check's reason, always one of [`REASONS`].
    Refused(&'static str),
}

pub(crate) const UNREADABLE: &str = "The agent's database is missing or cannot be read";
pub(crate) const OTHER: &str = "A record cannot be read";
/// Every reason a look gives. Other texts could hold content, so they become [`OTHER`].
const REASONS: [&str; 14] = [
    UNREADABLE,
    OTHER,
    "Agent database is not a file in its own folder",
    "Agent key unavailable",
    "Agent key identity mismatch",
    "Agent key missing for existing encrypted data",
    "Migrated agent database is missing its agent",
    "Agent owner conflicts with directory",
    "Invalid agent record",
    "Foreign agent document",
    "Invalid agent audit key",
    "Foreign or invalid agent audit receipt",
    "Foreign or invalid agent Notes record",
    "Agent database contains foreign rows",
];

pub(crate) fn judge(error: &anyhow::Error) -> Look {
    if error.is::<webagent_storage_host::NoAgentKeyYet>() {
        return Look::Older;
    }
    for cause in error.chain() {
        if let Some(error) = cause.downcast_ref::<std::io::Error>() {
            return if error.kind() == std::io::ErrorKind::NotFound {
                Look::Refused(UNREADABLE)
            } else {
                Look::Machine
            };
        }
        if let Some(error) = cause.downcast_ref::<sqlx::Error>() {
            let sqlx::Error::Database(database) = error else {
                return match error {
                    sqlx::Error::ColumnDecode { .. } | sqlx::Error::Decode(_) => {
                        Look::Refused(OTHER)
                    }
                    _ => Look::Machine,
                };
            };
            // The primary result code is the low byte (https://www.sqlite.org/rescode.html).
            let code = database
                .code()
                .and_then(|code| code.parse::<u32>().ok())
                .map(|code| code & 0xff);
            return match code {
                // SQLITE_ERROR has no finer code for a table or column that is not there yet.
                Some(1) => {
                    let text = database.message();
                    if text.starts_with("no such table") || text.starts_with("no such column") {
                        Look::Older
                    } else {
                        Look::Refused(UNREADABLE)
                    }
                }
                Some(5 | 6) => Look::Busy,
                // SQLITE_CORRUPT, SQLITE_NOTADB.
                Some(11 | 26) => Look::Refused(UNREADABLE),
                _ => Look::Machine,
            };
        }
    }
    let text = error.root_cause().to_string();
    Look::Refused(
        REASONS
            .into_iter()
            .find(|reason| *reason == text)
            .unwrap_or(OTHER),
    )
}

pub(crate) async fn owner(store: &Store, id: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
            .bind(id)
            .fetch_optional(&store.app_pool)
            .await?,
    )
}

/// The start check's rules, and whether the start still has to bring the memberships over from
/// the application's database: then nothing can be said before the normal opening.
async fn check(view: &Store, id: &str, owner: &str) -> Result<Look> {
    validate_destination(view, &view.agent_pool, id, owner).await?;
    let brought: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM docs WHERE key=?)")
        .bind(format!("agent:{id}:membership_storage_v1"))
        .fetch_one(&view.agent_pool)
        .await?;
    Ok(if brought { Look::Passed } else { Look::Older })
}

/// Look once at the database of the registered agent `id`. An error is one of the app's own
/// database.
pub async fn look(store: &Store, id: &str) -> Result<Look> {
    Ok(look_with_cause(store, id).await?.0)
}

/// [`look`], and the error behind what it found.
pub(crate) async fn look_with_cause(
    store: &Store,
    id: &str,
) -> Result<(Look, Option<anyhow::Error>)> {
    let Some(registered) = owner(store, id).await? else {
        // Deleted meanwhile.
        return Ok((Look::Busy, None));
    };
    let found = match store.agent_resting(id) {
        Ok(None) => return Ok((Look::Busy, None)),
        Ok(Some(before)) => {
            let checked = match store.agent_to_look_at(id).await {
                Ok(view) => {
                    let view = Store(view);
                    let checked = check(&view, id, &registered).await;
                    view.agent_pool.close().await;
                    checked
                }
                Err(error) => Err(error),
            };
            // Changed by somebody during the look: what was read may be half old, half new.
            if store.agent_resting(id).ok().flatten() != Some(before) {
                return Ok((Look::Busy, None));
            }
            checked
        }
        Err(error) => Err(error.into()),
    };
    if owner(store, id).await?.as_ref() != Some(&registered) {
        return Ok((Look::Busy, None));
    }
    Ok(match found {
        Ok(look) => (look, None),
        Err(error) => (judge(&error), Some(error)),
    })
}

/// The counts of one pass over all agents; it names no agent.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Counts {
    pub passed: usize,
    pub busy: usize,
    pub older: usize,
    pub machine: usize,
    pub refused: BTreeMap<&'static str, usize>,
    /// The time was over before their (next) look.
    pub left: usize,
}

/// Look at every agent but the default one, which the start check leaves out too, and those that
/// are stopped: one after the other with `pause` between them, for at most `limit`. Busy ones
/// are tried twice more, each time after `again`.
pub async fn look_at_all(
    store: &Store,
    pause: Duration,
    again: Duration,
    limit: Duration,
) -> Result<Counts> {
    let end = tokio::time::Instant::now() + limit;
    let mut counts = Counts::default();
    let mut waiting = store.open_agent_ids().await?;
    waiting.retain(|id| id != "shared_default");
    for round in 0..3 {
        if waiting.is_empty() {
            break;
        }
        if round > 0 {
            if tokio::time::Instant::now() + again >= end {
                break;
            }
            tokio::time::sleep(again).await;
        }
        let mut busy = Vec::new();
        let mut agents = waiting.into_iter();
        while let Some(id) = agents.next() {
            let Ok(found) = tokio::time::timeout_at(end, look(store, &id)).await else {
                counts.left = 1 + agents.len();
                counts.busy = busy.len();
                return Ok(counts);
            };
            match found.unwrap_or(Look::Machine) {
                Look::Passed => counts.passed += 1,
                Look::Busy => busy.push(id),
                Look::Older => counts.older += 1,
                Look::Machine => counts.machine += 1,
                Look::Refused(reason) => *counts.refused.entry(reason).or_default() += 1,
            }
            tokio::time::sleep(pause).await;
        }
        waiting = busy;
    }
    counts.busy = waiting.len();
    Ok(counts)
}

/// The one pass after a start, slow enough not to be noticed; None when it could not run. It
/// decides nothing.
pub async fn after_start(store: &Store) -> Option<Counts> {
    tokio::time::sleep(Duration::from_secs(120)).await;
    look_at_all(
        store,
        Duration::from_millis(250),
        Duration::from_secs(15),
        Duration::from_secs(300),
    )
    .await
    .ok()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::AgentStorageStoreExt;
    use serde_json::json;
    use std::path::Path;
    use webagent_storage_host::agent_plane::open_agent_pool;
    use webagent_store_host::store::StoreExt;

    pub(crate) fn file(root: &Path, id: &str) -> std::path::PathBuf {
        root.join("agent_data").join(id).join(format!("{id}.db"))
    }

    /// Registered, passed by the start check, and closed in this process.
    pub(crate) async fn agents(root: &Path, ids: &[&str]) -> Store {
        let store = Store::open(root).await.unwrap();
        store.migrate_agent_storage(root).await.unwrap();
        for id in ids {
            let pool = open_agent_pool(root, id).await.unwrap();
            sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES(?,'New','','openai_subscription','gpt-6-luna','active',?,1,1,1)")
                .bind(id)
                .bind(store.seal(&json!({"owner_id":"admin"})).unwrap())
                .execute(&pool)
                .await
                .unwrap();
            pool.close().await;
            sqlx::query("INSERT INTO agent_directory(id,owner_id) VALUES(?,'admin')")
                .bind(id)
                .execute(&store.app_pool)
                .await
                .unwrap();
        }
        store.migrate_agent_storage(root).await.unwrap();
        for id in ids {
            let view = store.for_agent(id).await.unwrap();
            view.import_agent_memberships().await.unwrap();
            drop(view);
            close(&store, id).await;
        }
        store
    }

    /// Close `pool` and leave the agent's database at rest. Two connections that close at the
    /// same moment each see the other and leave the side file; one more that comes and goes
    /// alone removes it.
    async fn closed(store: &Store, id: &str, pool: sqlx::SqlitePool) {
        use sqlx::Connection;
        pool.close().await;
        drop(pool);
        let options = sqlx::sqlite::SqliteConnectOptions::new().filename(file(&store.root, id));
        for _ in 0..100 {
            if store.agent_resting(id).unwrap().is_some() {
                return;
            }
            let mut alone = sqlx::SqliteConnection::connect_with(&options)
                .await
                .unwrap();
            sqlx::query("SELECT count(*) FROM sqlite_master")
                .execute(&mut alone)
                .await
                .unwrap();
            alone.close().await.unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // Who has it open, should this ever fail for another reason than a file left behind.
        let open: Vec<_> = std::fs::read_dir("/proc/self/fd")
            .unwrap()
            .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
            .filter(|path| path.starts_with(&store.root))
            .collect();
        panic!("{id} is not at rest after its pool was closed; open files: {open:?}");
    }

    async fn close(store: &Store, id: &str) {
        let pool = store.agent_states.write().await.remove(id);
        if let Some(pool) = pool {
            closed(store, id, pool).await;
        }
    }

    /// Names, sizes, bytes and change times of everything in the agent's folder.
    pub(crate) fn contents(
        root: &Path,
        id: &str,
    ) -> Vec<(std::ffi::OsString, Vec<u8>, std::time::SystemTime)> {
        let folder = root.join("agent_data").join(id);
        let mut found: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                (
                    entry.file_name(),
                    std::fs::read(entry.path()).unwrap(),
                    entry.metadata().unwrap().modified().unwrap(),
                )
            })
            .collect();
        found.sort();
        found
    }

    async fn unchanged(store: &Store, root: &Path, id: &str) -> Look {
        let before = contents(root, id);
        let found = look(store, id).await.unwrap();
        assert!(before == contents(root, id), "the look changed {id}");
        found
    }

    /// What two connections that close at the same moment can leave: a `-wal` file and nobody who
    /// has the database open. The look must neither pass nor refuse it, and leave the file alone.
    #[tokio::test]
    async fn a_side_file_left_behind_makes_an_unused_database_busy_until_it_is_opened_again() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = agents(root, &["agent_a"]).await;
        assert_eq!(unchanged(&store, root, "agent_a").await, Look::Passed);

        let side = root.join("agent_data/agent_a/agent_a.db-wal");
        std::fs::write(&side, b"").unwrap();
        assert_eq!(unchanged(&store, root, "agent_a").await, Look::Busy);

        let pool = open_agent_pool(root, "agent_a").await.unwrap();
        closed(&store, "agent_a", pool).await;
        assert!(!side.exists());
        assert_eq!(unchanged(&store, root, "agent_a").await, Look::Passed);
    }

    #[tokio::test]
    async fn a_look_judges_like_the_start_check_and_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let ids = [
            "agent_a", "agent_b", "agent_c", "agent_d", "agent_e", "agent_f", "agent_g", "agent_h",
        ];
        let store = agents(root, &ids).await;
        assert_eq!(unchanged(&store, root, "agent_a").await, Look::Passed);

        let pool = open_agent_pool(root, "agent_b").await.unwrap();
        // Open: SQLite's file beside it says so, and the look leaves it alone.
        assert_eq!(look(&store, "agent_b").await.unwrap(), Look::Busy);
        sqlx::query("INSERT INTO docs(key,value) VALUES('foreign:document',x'00')")
            .execute(&pool)
            .await
            .unwrap();
        closed(&store, "agent_b", pool).await;
        assert_eq!(
            unchanged(&store, root, "agent_b").await,
            Look::Refused("Agent database contains foreign rows")
        );
        std::fs::write(file(root, "agent_c"), b"this is a text and no database").unwrap();
        assert_eq!(
            unchanged(&store, root, "agent_c").await,
            Look::Refused(UNREADABLE)
        );
        std::fs::remove_file(file(root, "agent_d")).unwrap();
        assert_eq!(
            unchanged(&store, root, "agent_d").await,
            Look::Refused(UNREADABLE)
        );
        let pool = open_agent_pool(root, "agent_e").await.unwrap();
        sqlx::query("DROP TABLE agent_prompts")
            .execute(&pool)
            .await
            .unwrap();
        closed(&store, "agent_e", pool).await;
        assert_eq!(unchanged(&store, root, "agent_e").await, Look::Older);

        // Damage, not an older version: opening it normally would fill the file.
        std::fs::write(file(root, "agent_f"), b"").unwrap();
        assert_eq!(
            unchanged(&store, root, "agent_f").await,
            Look::Refused(UNREADABLE)
        );
        for (id, damage, found) in [
            (
                "agent_g",
                "UPDATE agents SET name=x'ff00'",
                Look::Refused(OTHER),
            ),
            (
                "agent_h",
                "DELETE FROM agent_key_envelopes",
                Look::Refused("Agent key missing for existing encrypted data"),
            ),
        ] {
            let pool = open_agent_pool(root, id).await.unwrap();
            sqlx::query(damage).execute(&pool).await.unwrap();
            closed(&store, id, pool).await;
            assert_eq!(unchanged(&store, root, id).await, found, "{id}");
        }

        let counts = look_at_all(
            &store,
            Duration::ZERO,
            Duration::ZERO,
            Duration::from_secs(60),
        )
        .await
        .unwrap();
        assert_eq!(
            counts,
            Counts {
                passed: 1,
                older: 1,
                refused: BTreeMap::from([
                    (UNREADABLE, 3),
                    ("Agent database contains foreign rows", 1),
                    (OTHER, 1),
                    ("Agent key missing for existing encrypted data", 1),
                ]),
                ..Default::default()
            }
        );
    }

    #[tokio::test]
    async fn a_pass_over_all_agents_counts_busy_ones_and_ends_in_time() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = agents(root, &["agent_a", "agent_b"]).await;
        let held = open_agent_pool(root, "agent_b").await.unwrap();
        let counts = look_at_all(
            &store,
            Duration::ZERO,
            Duration::ZERO,
            Duration::from_secs(60),
        )
        .await
        .unwrap();
        assert_eq!((counts.passed, counts.busy), (1, 1));
        closed(&store, "agent_b", held).await;
        let counts = look_at_all(&store, Duration::ZERO, Duration::ZERO, Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(counts.passed + counts.left, 2);
        assert!(counts.left >= 1);
        store.stop_agent("agent_b", "fixture").await.unwrap();
        let counts = look_at_all(
            &store,
            Duration::ZERO,
            Duration::ZERO,
            Duration::from_secs(60),
        )
        .await
        .unwrap();
        assert_eq!(
            (counts.passed, counts.busy),
            (1, 0),
            "a stopped agent is left out"
        );
    }

    /// Opened, changed and closed by somebody within one look: only the file itself shows it.
    #[tokio::test]
    async fn a_change_between_two_looks_at_the_file_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = agents(root, &["agent_a"]).await;
        let before = store.agent_resting("agent_a").unwrap();
        assert!(before.is_some());
        assert_eq!(store.agent_resting("agent_a").unwrap(), before);
        let pool = open_agent_pool(root, "agent_a").await.unwrap();
        assert_eq!(store.agent_resting("agent_a").unwrap(), None);
        sqlx::query("UPDATE agents SET revision=revision+1")
            .execute(&pool)
            .await
            .unwrap();
        closed(&store, "agent_a", pool).await;
        let after = store.agent_resting("agent_a").unwrap();
        assert!(after.is_some());
        assert_ne!(after, before);
    }
}
