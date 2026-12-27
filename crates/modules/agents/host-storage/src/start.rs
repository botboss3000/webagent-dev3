//! The check of every agent before a start uses any of them (#519; docs/workflow-foundation.md,
//! "An agent stopped by the safety check"). One damaged agent is stopped and the app starts
//! without it; what points to a fault of the app or the machine stops the start, as before.
use super::look::{judge, look_with_cause, owner, Look, OTHER};
use super::{refused, validate_destination};
use anyhow::{anyhow, bail, Context, Result};
use std::time::Duration;
use webagent_storage_host::agent_start;
use webagent_store_host::Store;

/// Before a refused agent is looked at again, with a new connection.
const SECOND_LOOK: Duration = Duration::from_secs(2);
/// Openings of a locked database before the start gives up; SQLite waits five seconds in each.
const OPENINGS: usize = 4;
const BETWEEN_OPENINGS: Duration = Duration::from_millis(500);

/// An agent this start stopped.
#[derive(Debug, Eq, PartialEq)]
pub struct Stopped {
    pub agent: String,
    /// The start check's fixed reason; never content.
    pub reason: String,
}

/// Why an agent is refused, and whether only the normal opening could tell.
struct Refusal {
    reason: &'static str,
    opened: bool,
}

/// The program of this process for [`check`]: its `role` and the fingerprint of its file.
pub async fn program(role: &str) -> Result<String> {
    use sha2::{Digest, Sha256};
    let file = std::env::current_exe()?;
    let digest = tokio::task::spawn_blocking(move || -> Result<_> {
        let mut digest = Sha256::new();
        std::io::copy(&mut std::fs::File::open(file)?, &mut digest)?;
        Ok(digest.finalize())
    })
    .await??;
    Ok(format!("{role}:{}", hex::encode(digest)))
}

/// Whether so many refused agents point to the app rather than to the agents: any one at the
/// first start of a new program; otherwise two or more that are over one in five.
fn stops_start(first: bool, checked: usize, refused: usize) -> bool {
    refused > 0 && (first || (refused >= 2 && refused * 5 > checked))
}

/// The normal opening of an existing database with its updates, then the full check. For
/// databases the look cannot judge: made by an older version, or with a side file beside them.
async fn open_fully(store: &Store, id: &str, owner: &str) -> Result<()> {
    let view = Store(store.stopped_agent_for_check(id).await?);
    let checked = async {
        view.import_agent_memberships().await?;
        view.migrate_mode_names().await?;
        validate_destination(&view, &view.agent_pool, id, owner).await
    }
    .await;
    view.agent_pool.close().await;
    checked
}

/// Why the start check refuses `id`, or None when it passes. `open`: leave the look out,
/// because it could not judge this agent before. An error says nothing about the agent and
/// stops the start.
async fn refusal(store: &Store, id: &str, open: bool) -> Result<Option<Refusal>> {
    if !open {
        let (found, cause) = look_with_cause(store, id).await?;
        match found {
            Look::Passed => return Ok(None),
            Look::Refused(reason) => {
                return Ok(Some(Refusal {
                    reason,
                    opened: false,
                }))
            }
            Look::Machine => {
                return Err(cause.unwrap_or_else(|| anyhow!("Its database could not be read")))
            }
            Look::Busy | Look::Older => {}
        }
    }
    for opening in 1..=OPENINGS {
        // What the opening reads of the application's own database, apart from the agent's: a
        // fault there must not count against the agent.
        let Some(owner) = owner(store, id).await? else {
            // Deleted meanwhile.
            return Ok(None);
        };
        sqlx::query("SELECT user_id,value FROM agent_memberships WHERE agent_id=?")
            .bind(id)
            .fetch_all(&store.app_pool)
            .await?;
        let Err(error) = open_fully(store, id, &owner).await else {
            return Ok(None);
        };
        let reason = match judge(&error) {
            Look::Refused(reason) => reason,
            // Still not complete after its updates.
            Look::Older => OTHER,
            Look::Busy if opening < OPENINGS => {
                tokio::time::sleep(BETWEEN_OPENINGS).await;
                continue;
            }
            _ => return Err(error),
        };
        return Ok(Some(Refusal {
            reason,
            opened: true,
        }));
    }
    bail!("Its database stays locked")
}

/// Check every agent that is not stopped, except the default one, and stop those that are
/// refused twice. An error stops the start, with no agent stopped by it unless a mark could not
/// be saved. Call it before anything opens an agent's database.
pub async fn check(store: &Store, program: &str) -> Result<Vec<Stopped>> {
    let first = !agent_start::started_before(&store.app_pool, program).await?;
    let mut agents = store.open_agent_ids().await?;
    agents.retain(|id| id != "shared_default");
    let mut suspected = Vec::new();
    for id in &agents {
        if let Some(found) = refusal(store, id, false)
            .await
            .with_context(|| refused(id))?
        {
            suspected.push((id, found.opened));
        }
    }
    if suspected.is_empty() {
        return Ok(Vec::new());
    }
    tokio::time::sleep(SECOND_LOOK).await;
    let mut found = Vec::new();
    for (id, opened) in suspected {
        if let Some(again) = refusal(store, id, opened)
            .await
            .with_context(|| refused(id))?
        {
            found.push((id, again.reason));
        }
    }
    if stops_start(first, agents.len(), found.len()) {
        let names: Vec<_> = found
            .iter()
            .map(|(id, reason)| format!("{} ({reason})", refused(id)))
            .collect();
        bail!(
            "{} of {} agents refused{}: {}",
            found.len(),
            agents.len(),
            if first {
                " at the first start of this version"
            } else {
                ""
            },
            names.join("; ")
        );
    }
    let mut stopped = Vec::new();
    for (id, reason) in found {
        store
            .stop_agent(id, reason)
            .await
            .with_context(|| format!("The stop mark of agent {id} could not be saved"))?;
        stopped.push(Stopped {
            agent: id.clone(),
            reason: reason.to_owned(),
        });
    }
    Ok(stopped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::look;
    use crate::look::tests::{agents, contents, file};
    use crate::{AccountsInit, AgentStorageStoreExt, Recheck};
    use std::path::Path;
    use webagent_storage_host::agent_plane::open_agent_pool;
    use webagent_store_host::store::StoreExt;

    const KNOWN: &str = "api:known";
    const UNREADABLE: &str = crate::look::UNREADABLE;

    async fn six(root: &Path) -> Store {
        let ids = [
            "agent_a", "agent_b", "agent_c", "agent_d", "agent_e", "agent_f",
        ];
        let store = agents(root, &ids).await;
        agent_start::started(&store.app_pool, KNOWN).await.unwrap();
        store
    }

    fn damage(root: &Path, id: &str) {
        std::fs::write(file(root, id), b"this is a text and no database").unwrap();
    }

    async fn marks(store: &Store) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM agent_stops")
            .fetch_one(&store.app_pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn one_damaged_agent_is_stopped_and_the_app_starts_without_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        damage(root, "agent_c");
        let before = contents(root, "agent_c");
        let stopped = check(&store, KNOWN).await.unwrap();
        assert_eq!(
            stopped,
            [Stopped {
                agent: "agent_c".into(),
                reason: UNREADABLE.into()
            }]
        );
        assert!(before == contents(root, "agent_c"));
        drop(store);

        // The rest of the start works, and a second one neither checks nor clears the agent.
        let store = Store::open(root).await.unwrap();
        store.migrate_agent_storage(root).await.unwrap();
        assert!(store.for_agent("agent_a").await.is_ok());
        assert!(store.for_agent("agent_c").await.is_err());
        assert_eq!(check(&store, KNOWN).await.unwrap(), []);
        assert_eq!(marks(&store).await, 1);
        assert!(before == contents(root, "agent_c"));
    }

    #[tokio::test]
    async fn a_new_version_that_refuses_an_agent_does_not_start() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        damage(root, "agent_c");
        let error = format!("{:#}", check(&store, "api:new").await.unwrap_err());
        assert!(
            error.contains("agent_c") && error.contains("first start"),
            "{error}"
        );
        assert_eq!(marks(&store).await, 0);
        // The version before it stops the agent, and then the new one starts.
        assert_eq!(check(&store, KNOWN).await.unwrap().len(), 1);
        assert_eq!(check(&store, "api:new").await.unwrap(), []);
    }

    #[tokio::test]
    async fn several_damaged_agents_stop_the_start_without_any_mark() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        damage(root, "agent_c");
        damage(root, "agent_e");
        let error = format!("{:#}", check(&store, KNOWN).await.unwrap_err());
        assert!(
            error.contains("agent_c") && error.contains("agent_e"),
            "{error}"
        );
        assert_eq!(marks(&store).await, 0);
    }

    #[tokio::test]
    async fn a_missing_database_is_refused_and_not_created() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        std::fs::remove_file(file(root, "agent_c")).unwrap();
        assert_eq!(check(&store, KNOWN).await.unwrap()[0].reason, UNREADABLE);
        assert!(!file(root, "agent_c").exists());
    }

    /// A `-wal` file can stay although nobody has the database open; the look then knows
    /// nothing, and the normal opening decides.
    #[tokio::test]
    async fn a_side_file_left_behind_neither_passes_nor_hides_damage() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        damage(root, "agent_c");
        for id in ["agent_b", "agent_c"] {
            std::fs::write(file(root, id).with_extension("db-wal"), b"").unwrap();
            assert_eq!(look(&store, id).await.unwrap(), Look::Busy);
        }
        let stopped = check(&store, KNOWN).await.unwrap();
        assert_eq!(stopped.len(), 1);
        assert_eq!(stopped[0].agent, "agent_c");
        assert_eq!(stopped[0].reason, UNREADABLE);
    }

    /// Our own previous process can hold a database for a moment at a restart.
    #[tokio::test]
    async fn a_database_locked_for_a_moment_is_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        let pool = open_agent_pool(root, "agent_b").await.unwrap();
        let mut held = pool.acquire().await.unwrap();
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *held)
            .await
            .unwrap();
        sqlx::query("UPDATE agents SET revision=revision")
            .execute(&mut *held)
            .await
            .unwrap();
        // Longer than SQLite waits in one opening.
        let release = async {
            tokio::time::sleep(Duration::from_secs(7)).await;
            sqlx::query("ROLLBACK").execute(&mut *held).await.unwrap();
        };
        let (found, ()) = tokio::join!(check(&store, KNOWN), release);
        assert_eq!(found.unwrap(), []);
        assert_eq!(marks(&store).await, 0);
    }

    #[tokio::test]
    async fn a_database_that_stays_locked_stops_the_start_without_a_mark() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        let pool = open_agent_pool(root, "agent_b").await.unwrap();
        let mut held = pool.acquire().await.unwrap();
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *held)
            .await
            .unwrap();
        let error = format!("{:#}", check(&store, KNOWN).await.unwrap_err());
        assert!(error.contains("agent_b"), "{error}");
        assert_eq!(marks(&store).await, 0);
    }

    #[tokio::test]
    async fn a_mark_that_cannot_be_saved_or_read_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        damage(root, "agent_c");
        sqlx::raw_sql(
            "CREATE TRIGGER full BEFORE INSERT ON agent_stops
            BEGIN SELECT RAISE(ABORT,'no room'); END;",
        )
        .execute(&store.app_pool)
        .await
        .unwrap();
        let error = format!("{:#}", check(&store, KNOWN).await.unwrap_err());
        assert!(error.contains("could not be saved"), "{error}");
        sqlx::query("DROP TABLE agent_stops")
            .execute(&store.app_pool)
            .await
            .unwrap();
        let error = format!("{:#}", check(&store, KNOWN).await.unwrap_err());
        assert!(error.contains("could not be read"), "{error}");
    }

    /// An empty file with a side file beside it is refused too, and not filled.
    #[tokio::test]
    async fn an_empty_database_is_never_filled() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        std::fs::write(file(root, "agent_c"), b"").unwrap();
        std::fs::write(file(root, "agent_c").with_extension("db-wal"), b"").unwrap();
        assert_eq!(check(&store, KNOWN).await.unwrap()[0].reason, UNREADABLE);
        let left = std::fs::metadata(file(root, "agent_c")).unwrap().len();
        assert_eq!(left, 0);
    }

    #[tokio::test]
    async fn an_agent_refused_once_and_then_fine_is_not_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        let good = std::fs::read(file(root, "agent_c")).unwrap();
        damage(root, "agent_c");
        let repair = async {
            tokio::time::sleep(SECOND_LOOK / 2).await;
            std::fs::write(file(root, "agent_c"), good).unwrap();
        };
        let (found, ()) = tokio::join!(check(&store, KNOWN), repair);
        assert_eq!(found.unwrap(), []);
        assert_eq!(marks(&store).await, 0);
    }

    /// The system fails to reach the file for another reason than that it is missing.
    #[tokio::test]
    async fn trouble_of_the_machine_stops_the_start_without_a_mark() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        // A folder on the way that is a file: the system answers "not a directory".
        let folder = root.join("agent_data/agent_c");
        std::fs::remove_dir_all(&folder).unwrap();
        std::fs::write(&folder, b"").unwrap();
        assert!(check(&store, KNOWN).await.is_err());
        assert_eq!(marks(&store).await, 0);
    }

    async fn on(store: &Store, id: &str, statement: &str) {
        let pool = open_agent_pool(&store.root, id).await.unwrap();
        sqlx::query(statement).execute(&pool).await.unwrap();
        pool.close().await;
    }

    /// Made since the last start, or by an older version: updated and accepted, also by the
    /// first start of a new version.
    #[tokio::test]
    async fn new_and_older_databases_are_brought_up_to_date_and_pass() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        for id in ["agent_a", "agent_b"] {
            on(
                &store,
                id,
                "DELETE FROM docs WHERE key LIKE '%:membership_storage_v1'",
            )
            .await;
        }
        on(
            &store,
            "agent_b",
            "ALTER TABLE agents DROP COLUMN avatar_color",
        )
        .await;
        assert_eq!(check(&store, "api:new").await.unwrap(), []);
        store.open_agents().await.unwrap();
    }

    #[tokio::test]
    async fn an_agent_whose_memberships_cannot_be_brought_over_is_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        store
            .create_admin_account("admin", "fixture-hash", "generation")
            .await
            .unwrap();
        on(
            &store,
            "agent_c",
            "DELETE FROM docs WHERE key LIKE '%:membership_storage_v1'",
        )
        .await;
        sqlx::query(
            "INSERT INTO agent_memberships(user_id,agent_id,value) VALUES('admin','agent_c',?)",
        )
        .bind(store.seal(&serde_json::json!({"user_id":"other"})).unwrap())
        .execute(&store.app_pool)
        .await
        .unwrap();
        assert_eq!(check(&store, KNOWN).await.unwrap()[0].agent, "agent_c");
        store.open_agents().await.unwrap();
    }

    #[tokio::test]
    async fn a_fault_of_the_apps_own_database_is_not_blamed_on_an_agent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        on(
            &store,
            "agent_c",
            "DELETE FROM docs WHERE key LIKE '%:membership_storage_v1'",
        )
        .await;
        sqlx::query("ALTER TABLE agent_memberships RENAME TO gone")
            .execute(&store.app_pool)
            .await
            .unwrap();
        assert!(check(&store, KNOWN).await.is_err());
        assert_eq!(marks(&store).await, 0);
    }

    #[tokio::test]
    async fn every_kind_of_damage_is_refused_with_its_reason() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        let cut = std::fs::OpenOptions::new()
            .write(true)
            .open(file(root, "agent_a"))
            .unwrap();
        cut.set_len(cut.metadata().unwrap().len() / 2).unwrap();
        sqlx::query("UPDATE agent_directory SET owner_id='somebody' WHERE id='agent_b'")
            .execute(&store.app_pool)
            .await
            .unwrap();
        let pool = open_agent_pool(root, "agent_d").await.unwrap();
        let key: Vec<u8> = sqlx::query_scalar("SELECT envelope FROM agent_key_envelopes")
            .fetch_one(&pool)
            .await
            .unwrap();
        pool.close().await;
        let pool = open_agent_pool(root, "agent_c").await.unwrap();
        sqlx::query("UPDATE agent_key_envelopes SET envelope=?")
            .bind(key)
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
        for (id, reasons) in [
            ("agent_a", &[UNREADABLE][..]),
            ("agent_b", &["Agent owner conflicts with directory"]),
            (
                "agent_c",
                &["Agent key identity mismatch", "Agent key unavailable"],
            ),
        ] {
            let found = refusal(&store, id, false).await.unwrap().unwrap();
            assert!(reasons.contains(&found.reason), "{id}: {}", found.reason);
        }
    }

    /// Only one part of the app restarts while another one reads and writes every database.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn agents_in_use_by_another_part_of_the_app_pass_and_nothing_is_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let ids = [
            "agent_a", "agent_b", "agent_c", "agent_d", "agent_e", "agent_f", "agent_g", "agent_h",
        ];
        let store = agents(root, &ids).await;
        agent_start::started(&store.app_pool, KNOWN).await.unwrap();
        let running = Store::open(root).await.unwrap();
        let mut users = Vec::new();
        for id in ids {
            let view = running.for_agent(id).await.unwrap();
            let note = view.seal_agent(&serde_json::json!(1)).unwrap();
            users.push(tokio::spawn(async move {
                // A valid record comes and goes, as when somebody uses the agent.
                loop {
                    for statement in [
                        "INSERT INTO docs(key,value) VALUES('main_notes_emitted:user:u1',?)",
                        "DELETE FROM docs WHERE key='main_notes_emitted:user:u1' AND ? IS NOT NULL",
                    ] {
                        sqlx::query(statement)
                            .bind(&note)
                            .execute(&view.agent_pool)
                            .await
                            .unwrap();
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                }
            }));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        for id in ids {
            assert_eq!(look(&store, id).await.unwrap(), Look::Busy);
        }
        // An ordinary restart, and the first start of a new version.
        for program in [KNOWN, "loop0:new"] {
            assert_eq!(check(&store, program).await.unwrap(), []);
        }
        // One hit would do in the rest of the start, which checks once more.
        for _ in 0..10 {
            store.migrate_agent_storage(root).await.unwrap();
        }
        assert_eq!(marks(&store).await, 0);
        for user in users {
            assert!(!user.is_finished(), "the other part was disturbed");
            user.abort();
        }
    }

    #[tokio::test]
    async fn two_of_eleven_are_both_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let ids = [
            "agent_a", "agent_b", "agent_c", "agent_d", "agent_e", "agent_f", "agent_g", "agent_h",
            "agent_i", "agent_j", "agent_k",
        ];
        let store = agents(root, &ids).await;
        agent_start::started(&store.app_pool, KNOWN).await.unwrap();
        damage(root, "agent_c");
        damage(root, "agent_e");
        assert_eq!(check(&store, KNOWN).await.unwrap().len(), 2);
        let stops = agent_start::unreported(&store.app_pool).await.unwrap();
        let another: Vec<_> = stops.iter().map(|stop| stop.another).collect();
        assert_eq!(another, [false, true]);
    }

    #[tokio::test]
    async fn the_web_part_and_a_loop_stop_the_same_agent_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        damage(root, "agent_c");
        let other = Store::open_before_agents(root).await.unwrap();
        let (one, two) = tokio::join!(check(&store, KNOWN), check(&other, KNOWN));
        assert_eq!((one.unwrap().len(), two.unwrap().len()), (1, 1));
        let app = &store.app_pool;
        let stops = agent_start::unreported(app).await.unwrap();
        assert_eq!(stops.len(), 1);
        agent_start::reported(app, &stops[0]).await.unwrap();
        // Marked again while it is stopped: nothing new to report.
        store.stop_agent("agent_c", UNREADABLE).await.unwrap();
        assert_eq!(agent_start::unreported(app).await.unwrap(), []);
    }

    #[tokio::test]
    async fn a_second_stop_within_a_week_is_known_after_the_first_agent_returned() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = six(root).await;
        let app = &store.app_pool;
        let good = std::fs::read(file(root, "agent_c")).unwrap();
        damage(root, "agent_c");
        check(&store, KNOWN).await.unwrap();
        // Kept until it is reported, whatever happens to the start that set the mark.
        for _ in 0..2 {
            let stops = agent_start::unreported(app).await.unwrap();
            assert_eq!(stops.len(), 1);
            assert!(!stops[0].another);
        }
        std::fs::write(file(root, "agent_c"), good).unwrap();
        assert_eq!(
            store.recheck_stopped_agent("agent_c").await.unwrap(),
            Recheck::Open
        );
        sqlx::query("UPDATE agent_stop_times SET stopped_at=stopped_at-86400,reported=1")
            .execute(app)
            .await
            .unwrap();
        damage(root, "agent_d");
        check(&store, KNOWN).await.unwrap();
        let stops = agent_start::unreported(app).await.unwrap();
        assert_eq!((stops.len(), stops[0].another), (1, true));
        sqlx::query("UPDATE agent_stop_times SET stopped_at=stopped_at-8*86400,reported=1")
            .execute(app)
            .await
            .unwrap();
        damage(root, "agent_e");
        check(&store, KNOWN).await.unwrap();
        assert!(!agent_start::unreported(app).await.unwrap()[0].another);
    }

    #[tokio::test]
    async fn the_last_known_name_is_for_owner_and_administrators_and_goes_with_the_agent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = agents(root, &["agent_a"]).await;
        let app = &store.app_pool;
        let name = |user: &'static str, administrator| {
            agent_start::last_known_name(app, "agent_a", user, administrator)
        };
        let kept = name("admin", false).await.unwrap();
        assert!(kept.is_some(), "kept at start");
        assert_eq!(name("somebody", true).await.unwrap(), kept);
        assert_eq!(name("somebody", false).await.unwrap(), None);
        agent_start::remember_name(app, "agent_a", "New name")
            .await
            .unwrap();
        assert_eq!(
            name("admin", false).await.unwrap().as_deref(),
            Some("New name")
        );
        store.unregister_agent("agent_a").await.unwrap();
        let left: i64 =
            sqlx::query_scalar("SELECT count(*) FROM agent_names WHERE agent_id='agent_a'")
                .fetch_one(app)
                .await
                .unwrap();
        assert_eq!(left, 0);
    }

    /// Far from the 90 seconds a release waits for each part of the app: at rest, and with a side
    /// file beside each, as when another part of the app has them open.
    #[tokio::test]
    async fn two_hundred_agents_are_checked_in_time() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let ids: Vec<_> = (0..200).map(|n| format!("agent_{n:03}")).collect();
        let ids: Vec<_> = ids.iter().map(String::as_str).collect();
        let store = agents(root, &ids).await;
        // Straight to the test's log, also when it passes.
        let say = |what: &str, took: Duration| {
            use std::io::Write;
            writeln!(
                std::io::stderr(),
                "start check, 200 agents, {what}: {took:?}"
            )
            .unwrap();
        };
        for busy in [false, true] {
            if busy {
                for id in &ids {
                    std::fs::write(file(root, id).with_extension("db-wal"), b"").unwrap();
                }
            }
            let began = std::time::Instant::now();
            assert_eq!(check(&store, "api:new").await.unwrap(), []);
            let took = began.elapsed();
            say(if busy { "side files" } else { "at rest" }, took);
            assert!(took < Duration::from_secs(30), "busy {busy}: {took:?}");
        }
        // What every start did before this check and still does after it, to compare.
        let began = std::time::Instant::now();
        store.open_agents().await.unwrap();
        store.migrate_agent_storage(root).await.unwrap();
        say("the rest of the start", began.elapsed());
    }

    #[test]
    fn only_what_points_to_the_app_stops_the_start() {
        // First start of a new program, agents checked, agents refused.
        for (first, checked, refused, stops) in [
            (true, 6, 0, false),
            (true, 200, 1, true),
            (false, 6, 0, false),
            (false, 1, 1, false),
            (false, 2, 1, false),
            (false, 2, 2, true),
            (false, 6, 2, true),
            // Exactly one in five is not over it.
            (false, 10, 2, false),
            (false, 11, 2, false),
            (false, 14, 3, true),
        ] {
            assert_eq!(
                stops_start(first, checked, refused),
                stops,
                "{first} {checked} {refused}"
            );
        }
    }
}
