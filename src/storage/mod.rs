//! Durable storage for the three owners: application, agent, and user.
//! A run revision and a time-limited lease stop stale processes from replacing
//! newer progress. See docs/code-tour.md before following the SQL below.
#[cfg(test)]
use webagent_chat_host_storage::ArtifactStore;
#[cfg(test)]
use webagent_chat_host_storage::TaskListStore;
#[cfg(test)]
mod activity_tests;
mod agent_encryption;
#[cfg(test)]
mod agent_memberships_tests;
#[cfg(test)]
mod base_task_tests;
#[cfg(test)]
mod execution_metadata_tests;
#[cfg(test)]
mod mode_names_tests;
#[cfg(test)]
mod own_skills_tests;
#[cfg(test)]
mod reasoning_cleanup_tests;
pub(crate) use webagent_chat_host_storage::search;
#[cfg(test)]
mod search_tests;
#[cfg(test)]
mod task_list_tests;
#[cfg(test)]
pub(crate) use webagent_chat_host_storage::task_list::RECORD_MESSAGE_REQUESTS;
#[path = "../../crates/modules/actions/host/storage.rs"]
mod actions;
#[path = "../../crates/modules/files/host/storage/compression_upkeep.rs"]
mod compression_upkeep;
#[cfg(test)]
mod requester_quota_tests;
#[cfg(test)]
pub(crate) use webagent_storage_host::requester_quota::FAIL_RETAKE;
pub(crate) use webagent_storage_host::requester_quota::{
    limit_refusal, AGENT_USERS_FULL, OWNER_RUNS_FULL,
};
#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod run_save_long_history_tests;
#[cfg(test)]
mod run_step_records_tests;
#[cfg(test)]
mod scan_tests;
pub(crate) use webagent_storage_host::scan::WriteMarks;
#[path = "../../crates/modules/chat/host/storage/people_messages.rs"]
pub(crate) mod people_messages;
#[path = "../../crates/modules/chat/host/storage/shared_chat.rs"]
pub(crate) mod shared_chat;
#[path = "../../crates/modules/chat/host/storage/staff.rs"]
pub(crate) mod staff;
#[path = "../../crates/modules/files/host/storage/storage_limits.rs"]
pub(crate) mod storage_limits;
#[path = "../../crates/modules/notifications/host/user_notices.rs"]
mod user_notices;

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
#[cfg(test)]
use sqlx::{Row, SqlitePool};
#[cfg(test)]
use std::path::Path;
#[cfg(test)]
use std::sync::Arc;

#[cfg(test)]
use webagent_access_host_storage::AccountsInit;
use webagent_accounts_host::AccountsStore;
pub use webagent_host_core::StoreCore;
#[cfg(test)]
use webagent_storage::recovery::recovery_item_digest;
#[cfg(test)]
use webagent_storage_host::publication::near_duplicate;
pub use webagent_storage_host::StorageStore;

#[cfg(test)]
use webagent_storage::{codec::load_or_create_key, recovery::recovery_digest};
// The encryption switch is Storage-owned; existing callers keep the crate::store path.
pub(crate) use webagent_storage::settings::{
    admin_encryption_enabled, read_settings, settings_path,
};

#[cfg(test)]
use crate::store::session::ChatSessionStoreExt;
#[cfg(test)]
use crate::store::session::FollowupQueueStoreExt;

/// The root storage handle: `webagent-storage-host`'s [`StorageStore`], whose resources and
/// primitives are the shared [`StoreCore`] reached through `Deref`. Root-only record methods are
/// the root-local extension traits below; foreign port traits are implemented for [`Store`].
pub use webagent_store_host::Store;

pub(crate) use background_tasks::BackgroundTaskStoreExt;
pub(crate) use context_assets::ContextAssetsStoreExt;
pub(crate) use engine::EngineRepositoryExt;
pub(crate) use message_admission::ManagerStoreExt;
pub(crate) use module_records::ModuleRecordsStoreExt;
#[cfg(test)]
pub(crate) use webagent_storage_host::open_pool;

// The storage core (StoreExt and the port impls) lives in `webagent-store-host`.
#[cfg(test)]
#[path = "moved_tests/auto_plus.rs"]
mod auto_plus_moved_tests;
#[cfg(test)]
#[path = "moved_tests/background_tasks.rs"]
mod background_tasks_moved_tests;
#[cfg(test)]
#[path = "moved_tests/context_assets.rs"]
mod context_assets_moved_tests;
#[cfg(test)]
#[path = "moved_tests/conversation_history.rs"]
mod conversation_history_moved_tests;
#[cfg(test)]
#[path = "moved_tests/deleted_cleanup_tests.rs"]
mod deleted_cleanup_tests;
#[cfg(test)]
#[path = "moved_tests/followup_queue.rs"]
mod followup_queue_moved_tests;
#[cfg(test)]
#[path = "moved_tests/history_retention.rs"]
mod history_retention_moved_tests;
#[cfg(test)]
#[path = "moved_tests/main_notes.rs"]
mod main_notes_moved_tests;
#[cfg(test)]
#[path = "moved_tests/message_admission.rs"]
mod message_admission_moved_tests;
#[cfg(test)]
#[path = "moved_tests/module_records.rs"]
mod module_records_moved_tests;
#[cfg(test)]
#[path = "moved_tests/naming.rs"]
mod naming_moved_tests;
#[cfg(test)]
#[path = "moved_tests/participation.rs"]
mod participation_moved_tests;
#[cfg(test)]
#[path = "moved_tests/session_messaging.rs"]
mod session_messaging_moved_tests;
#[cfg(test)]
#[path = "moved_tests/session.rs"]
mod session_moved_tests;
pub(crate) use webagent_store_host::store::StoreExt;
pub(crate) use webagent_store_host::store::StoreExt as StoreRootExt;
pub(crate) use webagent_store_host::{
    attachments, background_tasks, context_assets, conversation_history, engine, history_retention,
    message_admission, module_records, participation, session,
};

#[cfg(test)]
mod tests {
    /// Verify only the fixed administrator profiles retain worker-readable directory and database modes after reopen.
    #[tokio::test]
    async fn only_fixed_admin_profiles_keep_worker_permissions_on_reopen() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        for (relative, directory_mode, file_mode) in [
            ("user_data/admin/admin.db", 0o770, 0o660),
            ("agent_data/shared_default/shared_default.db", 0o770, 0o660),
            ("user_data/other/other.db", 0o700, 0o600),
            ("agent_data/other/other.db", 0o700, 0o600),
            ("db/app.db", 0o770, 0o660),
        ] {
            let path = root.path().join(relative);
            for _ in 0..2 {
                let pool = super::open_pool(&path, false, false).await.unwrap();
                assert_eq!(
                    std::fs::metadata(path.parent().unwrap())
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o777,
                    directory_mode
                );
                assert_eq!(
                    std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                    file_mode
                );
                pool.close().await;
            }
        }
    }

    /// Verify legacy model, disabled ability and encrypted prompt values survive the canonical-table migration.
    #[tokio::test]
    async fn legacy_agent_docs_and_prompt_slots_migrate_into_canonical_tables() {
        let root = tempfile::tempdir().unwrap();
        let store = super::Store::open(root.path()).await.unwrap();
        store
            .put(
                "agent:shared_default:model",
                &serde_json::json!({"provider":"openai_subscription","model":"gpt-6-sol"}),
            )
            .await
            .unwrap();
        store
            .put(
                "agent_abilities:shared_default",
                &serde_json::json!({"revision":3,"visibility":{"codebase_admin":"off"},
                "skill_visibility":{"codebase_admin":"on_request"}}),
            )
            .await
            .unwrap();
        sqlx::query("INSERT INTO prompt_slots(slot_name,order_index,locked,merge_mode,content,revision,updated_at) VALUES(?,?,?,?,?,?,?)")
            .bind("legacy").bind(10_i64).bind(1_i64).bind("replace")
            .bind(store.seal(&serde_json::json!("saved prompt")).unwrap())
            .bind(2_i64).bind(100_i64).execute(&store.agent_pool).await.unwrap();
        sqlx::query("DELETE FROM agents WHERE id='shared_default'")
            .execute(&store.agent_pool)
            .await
            .unwrap();
        store.app_pool.close().await;
        store.pool.close().await;
        store.agent_pool.close().await;
        let migrated = super::Store::open(root.path()).await.unwrap();
        assert_eq!(migrated.agent_model().await.unwrap()["model"], "gpt-6-sol");
        assert_eq!(
            migrated.agent_abilities().await.unwrap()["visibility"]["codebase_admin"],
            "off"
        );
        assert_eq!(
            migrated.agent_abilities().await.unwrap()["skill_visibility"]["codebase_admin"],
            "on_request"
        );
        assert_eq!(
            migrated.get_prompt_slot("legacy").await.unwrap().unwrap()["content"],
            "saved prompt"
        );
        let enabled: i64 = sqlx::query_scalar(
            "SELECT enabled FROM agent_connections WHERE id='ability:codebase_admin'",
        )
        .fetch_one(&migrated.agent_pool)
        .await
        .unwrap();
        assert_eq!(enabled, 0);
    }
    use super::*;
    /// Verify agent/session controls stay in separate encrypted authorities and survive reopening.
    #[tokio::test]
    async fn ability_controls_use_encrypted_authorities_and_survive_reopen() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let agent = json!({"revision":1,"visibility":{"codebase_admin":"loaded"}});
        let session = json!({"revision":1,"active":[],"suppressed":["codebase_admin"]});
        store
            .put("agent_abilities:shared_default", &agent)
            .await
            .unwrap();
        store
            .put("session_ability_state:s1", &session)
            .await
            .unwrap();
        let agent_blob: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind("agent_abilities:shared_default")
            .fetch_one(&store.agent_pool)
            .await
            .unwrap();
        let session_blob: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind("session_ability_state:s1")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert!(!agent_blob
            .windows(b"codebase_admin".len())
            .any(|part| part == b"codebase_admin"));
        assert!(!session_blob
            .windows(b"codebase_admin".len())
            .any(|part| part == b"codebase_admin"));
        let wrong_agent: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind("agent_abilities:shared_default")
            .fetch_optional(&store.pool)
            .await
            .unwrap();
        let wrong_session: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind("session_ability_state:s1")
                .fetch_optional(&store.agent_pool)
                .await
                .unwrap();
        assert!(wrong_agent.is_none() && wrong_session.is_none());
        store.app_pool.close().await;
        store.pool.close().await;
        store.agent_pool.close().await;
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            reopened
                .get("agent_abilities:shared_default")
                .await
                .unwrap(),
            Some(agent)
        );
        assert_eq!(
            reopened.get("session_ability_state:s1").await.unwrap(),
            Some(session)
        );
    }

    /// Verify session mode routes to encrypted user storage without contaminating application records.
    #[tokio::test]
    async fn session_mode_is_encrypted_in_user_storage_and_survives_reopen() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put("session:s1", &json!({"id":"s1","title":"Test session"}))
            .await
            .unwrap();
        let mode = json!({"mode":"coding","revision":1});
        store.put("session_mode:s1", &mode).await.unwrap();
        assert_eq!(store.list("session:").await.unwrap().len(), 1);
        assert_eq!(
            store.list("session_mode:").await.unwrap(),
            vec![mode.clone()]
        );
        let sealed: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind("session_mode:s1")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert!(!sealed
            .windows(b"coding".len())
            .any(|part| part == b"coding"));
        let app_copy: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind("session_mode:s1")
            .fetch_optional(&store.app_pool)
            .await
            .unwrap();
        assert!(app_copy.is_none());
        store.app_pool.close().await;
        store.pool.close().await;
        store.agent_pool.close().await;

        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(reopened.get("session_mode:s1").await.unwrap(), Some(mode));
        assert_eq!(reopened.list("session:").await.unwrap().len(), 1);
    }

    /// Verify prompt ordering, inherited metadata, CAS rejection and encrypted durability through slot updates and deletion.
    #[tokio::test]
    async fn prompt_slots_are_ordered_revisioned_encrypted_and_durable() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let first = store
            .upsert_prompt_slot("core", "private prompt", None, None, None, 0)
            .await
            .unwrap();
        assert_eq!(first["revision"], 1);
        assert_eq!(first["order_index"], 10);
        assert_eq!(first["lock"], false);
        assert_eq!(first["merge_mode"], "replace");
        let second = store
            .upsert_prompt_slot("style", "formal", Some(5), Some(true), Some("append"), 0)
            .await
            .unwrap();
        assert_eq!(second["order_index"], 5);
        assert_eq!(
            store
                .list_prompt_slots()
                .await
                .unwrap()
                .iter()
                .map(|slot| slot["slot_name"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>(),
            vec!["style", "core"]
        );
        let updated = store
            .upsert_prompt_slot("style", "brief", None, None, None, 1)
            .await
            .unwrap();
        assert_eq!(updated["revision"], 2);
        assert_eq!(updated["order_index"], 5);
        assert_eq!(updated["lock"], true);
        assert_eq!(updated["merge_mode"], "append");
        assert_eq!(
            store.get_prompt_slot("style").await.unwrap().unwrap(),
            updated
        );
        assert_eq!(
            store
                .upsert_prompt_slot("style", "stale", None, None, None, 1)
                .await
                .unwrap_err()
                .to_string(),
            "Prompt slot revision mismatch"
        );
        assert_eq!(
            store
                .delete_prompt_slot("style", 1)
                .await
                .unwrap_err()
                .to_string(),
            "Prompt slot revision mismatch"
        );
        assert_eq!(
            store
                .delete_prompt_slot("absent", 1)
                .await
                .unwrap_err()
                .to_string(),
            "Prompt slot not found"
        );
        let encrypted: Vec<u8> =
            sqlx::query_scalar("SELECT content FROM agent_prompts WHERE slot_name='core'")
                .fetch_one(&store.agent_pool)
                .await
                .unwrap();
        assert!(!encrypted
            .windows(b"private prompt".len())
            .any(|window| window == b"private prompt"));
        store.app_pool.close().await;
        store.pool.close().await;
        store.agent_pool.close().await;
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            reopened.get_prompt_slot("core").await.unwrap().unwrap()["content"],
            "private prompt"
        );
        assert_eq!(
            reopened.get_prompt_slot("style").await.unwrap().unwrap()["revision"],
            2
        );
        assert!(reopened.delete_prompt_slot("style", 2).await.unwrap());
        assert!(reopened.get_prompt_slot("style").await.unwrap().is_none());
    }

    /// Exercise prompt-slot identity, metadata and aggregate capacity rejection through the real Store.
    #[tokio::test]
    async fn prompt_slots_enforce_name_size_count_total_and_metadata_bounds() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        for name in ["", " bad", "bad\nname", "__skills__", "__profile__"] {
            assert!(store
                .upsert_prompt_slot(name, "", None, None, None, 0)
                .await
                .is_err());
        }
        assert!(store
            .upsert_prompt_slot(&"x".repeat(129), "", None, None, None, 0)
            .await
            .is_err());
        assert!(store
            .upsert_prompt_slot(
                "bad-content",
                &"x".repeat(16 * 1024 + 1),
                None,
                None,
                None,
                0
            )
            .await
            .is_err());
        assert!(store
            .upsert_prompt_slot("bad-mode", "", None, None, Some("prepend"), 0)
            .await
            .is_err());
        assert!(store
            .upsert_prompt_slot("bad-order", "", Some(-1), None, None, 0)
            .await
            .is_err());
        assert!(store
            .upsert_prompt_slot("bad-revision", "", None, None, None, -1)
            .await
            .is_err());
        for i in 0..4 {
            store
                .upsert_prompt_slot(
                    &format!("large-{i}"),
                    &"x".repeat(16 * 1024),
                    None,
                    None,
                    None,
                    0,
                )
                .await
                .unwrap();
        }
        assert!(store
            .upsert_prompt_slot("over-total", "x", None, None, None, 0)
            .await
            .unwrap_err()
            .to_string()
            .contains("total exceeds limit"));
        for i in 4..32 {
            store
                .upsert_prompt_slot(&format!("slot-{i}"), "", None, None, None, 0)
                .await
                .unwrap();
        }
        assert_eq!(store.list_prompt_slots().await.unwrap().len(), 32);
        assert!(store
            .upsert_prompt_slot("over-count", "", None, None, None, 0)
            .await
            .unwrap_err()
            .to_string()
            .contains("count exceeds limit"));
        assert_eq!(store.list_prompt_slots().await.unwrap().len(), 32);
    }

    /// Verify cached context appends only interactions beyond its retained sequence cursor.
    #[tokio::test]
    async fn context_cache_appends_only_new_interactions() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","checkpoint_input":[],"checkpoint_through":0}),
            )
            .await
            .unwrap();
        store
            .atomic_docs_event(
                vec![],
                "s",
                "message",
                &json!({"role":"user","content":"first","run_id":"r1"}),
            )
            .await
            .unwrap();
        assert_eq!(store.context("s").await.unwrap()[0]["content"], "first");
        let first_cursor = store
            .context_cache
            .lock()
            .unwrap()
            .get(&store.context_cache_key("s"), 0, 0)
            .unwrap()
            .1;
        store
            .atomic_docs_event(
                vec![],
                "s",
                "message",
                &json!({"role":"user","content":"second","run_id":"r2"}),
            )
            .await
            .unwrap();
        let input = store.context("s").await.unwrap();
        assert_eq!(input.len(), 2);
        assert_eq!(input[0]["content"], "first");
        assert_eq!(input[1]["content"], "second");
        let second_cursor = store
            .context_cache
            .lock()
            .unwrap()
            .get(&store.context_cache_key("s"), 0, 0)
            .unwrap()
            .1;
        assert!(second_cursor > first_cursor);
    }

    /// Verify compaction replaces a cached checkpoint even at the same cursor and remains canonical after reopen.
    #[tokio::test]
    async fn context_cache_invalidates_same_cursor_checkpoint_and_rebuilds_after_reopen() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","checkpoint_input":[{"role":"user","content":"old"}],"checkpoint_through":0}),
            )
            .await
            .unwrap();
        assert_eq!(store.context("s").await.unwrap()[0]["content"], "old");
        let summary = json!({"role":"user","content":"summary"});
        let source = json!([{"role":"user","content":"old"}]);
        let mut checkpoint = json!({"id":"r1","session_id":"s","status":"running",
            "input":[summary.clone()],"compactions":1,"updated_at":1});
        store
            .save_run(
                &mut checkpoint,
                "context_compacted",
                &json!({"run_id":"r1","segment_id":"r1-1","source_digest":webagent_configuration::digest(&source),
                    "source":source,"dropped_items":1}),
            )
            .await
            .unwrap();
        assert_eq!(store.context("s").await.unwrap(), vec![summary.clone()]);
        checkpoint["status"] = json!("completed");
        store
            .save_run(
                &mut checkpoint,
                "run_status",
                &json!({"run_id":"r1","status":"completed"}),
            )
            .await
            .unwrap();
        assert_eq!(store.context("s").await.unwrap(), vec![summary.clone()]);
        store
            .atomic_docs_event(
                vec![],
                "s",
                "message",
                &json!({"role":"user","content":"new","run_id":"r2"}),
            )
            .await
            .unwrap();
        assert_eq!(store.context("s").await.unwrap().len(), 2);
        store.pool.close().await;
        store.app_pool.close().await;
        store.agent_pool.close().await;
        let reopened = Store::open(root.path()).await.unwrap();
        let rebuilt = reopened.context("s").await.unwrap();
        assert_eq!(rebuilt.len(), 2);
        assert_eq!(rebuilt[0], summary);
        assert_eq!(rebuilt[1]["content"], "new");
    }

    /// Race context readers with compaction and verify old readers cannot repopulate a discarded checkpoint.
    #[tokio::test]
    async fn concurrent_context_readers_cannot_restore_precheckpoint_cache() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","checkpoint_input":[{"role":"user","content":"old"}],"checkpoint_through":0}),
            )
            .await
            .unwrap();
        store.context("s").await.unwrap();
        let mut readers = Vec::new();
        for _ in 0..16 {
            let clone = store.clone();
            readers.push(tokio::spawn(
                async move { clone.context("s").await.unwrap() },
            ));
        }
        let mut checkpoint = json!({"id":"r1","session_id":"s","status":"running",
            "input":[],"compactions":1,"updated_at":1});
        checkpoint["input"] = json!([{"role":"user","content":"new checkpoint"}]);
        let source = json!([{"role":"user","content":"old"}]);
        store
            .save_run(
                &mut checkpoint,
                "context_compacted",
                &json!({"run_id":"r1","segment_id":"r1-1","source_digest":webagent_configuration::digest(&source),
                    "source":source,"dropped_items":1}),
            )
            .await
            .unwrap();
        for reader in readers {
            reader.await.unwrap();
        }
        for _ in 0..4 {
            assert_eq!(
                store.context("s").await.unwrap()[0]["content"],
                "new checkpoint"
            );
        }
    }

    /// A start that leaves the accounts in app.db: the import always comes before their move.
    async fn unmoved(root: &std::path::Path) -> Store {
        let store = Store::open_moving(root, false).await.unwrap();
        store.open_agents().await.unwrap();
        store
    }

    /// Verify version-one migration preserves newer authorities while importing legacy history and stable event mappings.
    #[tokio::test]
    async fn split_storage_preserves_legacy_history_and_retries_version_one_marker() {
        let root = tempfile::tempdir().unwrap();
        let first = unmoved(root.path()).await;
        first
            .put("settings", &json!({"model":"new"}))
            .await
            .unwrap();
        first
            .put("storage:split_migrated", &json!({"version":1}))
            .await
            .unwrap();
        first.put("policy", &json!({"version":4})).await.unwrap();
        first
            .put("provider_tokens", &json!({"access_token":"new"}))
            .await
            .unwrap();
        first
            .put("agent:shared_default:model", &json!({"model":"new-agent"}))
            .await
            .unwrap();
        for ordinal in 1..=4 {
            first
                .event("old", "split_event", &json!({"ordinal":ordinal}))
                .await
                .unwrap();
        }
        sqlx::query(
            "INSERT INTO events(seq,session_id,kind,payload) VALUES(9,'','split_policy',?)",
        )
        .bind(first.seal(&json!({"version":4})).unwrap())
        .execute(&first.app_pool)
        .await
        .unwrap();
        let legacy_path = root.path().join("runtime.sqlite");
        let legacy = SqlitePool::connect(&format!("sqlite://{}?mode=rwc", legacy_path.display()))
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB NOT NULL);
            CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT NOT NULL,kind TEXT NOT NULL,payload BLOB NOT NULL);
            CREATE TABLE run_index(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,status TEXT NOT NULL,updated_at INTEGER NOT NULL);")
            .execute(&legacy).await.unwrap();
        for (key, value) in [
            ("", json!({"empty":"key"})),
            ("admin", json!({"username":"admin"})),
            ("provider_tokens", json!({"access_token":"old"})),
            ("settings", json!({"model":"chosen"})),
            ("policy", json!({"version":3})),
            ("control", json!({"shutoff":false})),
            (
                "agent:shared_default:model",
                json!({"model":"chosen-agent"}),
            ),
            ("receipt:message:old:req", json!({"result":{"run_id":"r1"}})),
            (
                "session:old",
                json!({
                    "id":"old","created_at":10,
                    "messages":[
                        {"role":"user","content":"hello","run_id":"r1"},
                        {"role":"assistant","content":"world","run_id":"r1"}
                    ],
                    "context":[{"role":"user","content":"hello"},{"role":"assistant","content":"world"}]
                }),
            ),
            (
                "run:r1",
                json!({"id":"r1","session_id":"old","status":"completed","updated_at":11,"input":[]}),
            ),
            (
                "run_view:r1",
                json!({"id":"r1","session_id":"old","status":"completed","updated_at":11}),
            ),
        ] {
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                .bind(key)
                .bind(first.seal(&value).unwrap())
                .execute(&legacy)
                .await
                .unwrap();
        }
        for ordinal in 0..130 {
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                .bind(format!("extra:{ordinal:03}"))
                .bind(first.seal(&json!({"ordinal":ordinal})).unwrap())
                .execute(&legacy)
                .await
                .unwrap();
        }
        for (seq, sid, kind, payload) in [
            (
                4,
                "old",
                "message",
                json!({"role":"user","content":"hello","run_id":"r1"}),
            ),
            (
                7,
                "old",
                "run_status",
                json!({"run_id":"r1","status":"completed"}),
            ),
            (9, "", "policy_changed", json!({"version":3})),
        ] {
            sqlx::query("INSERT INTO events(seq,session_id,kind,payload) VALUES(?,?,?,?)")
                .bind(seq)
                .bind(sid)
                .bind(kind)
                .bind(first.seal(&payload).unwrap())
                .execute(&legacy)
                .await
                .unwrap();
        }
        sqlx::query("INSERT INTO run_index(id,session_id,status,updated_at) VALUES('r1','old','completed',11)")
            .execute(&legacy).await.unwrap();
        legacy.close().await;
        first.app_pool.close().await;
        first.pool.close().await;
        first.agent_pool.close().await;

        let migrated = unmoved(root.path()).await;
        assert_eq!(migrated.get("").await.unwrap().unwrap()["empty"], "key");
        assert_eq!(
            migrated.get("extra:129").await.unwrap().unwrap()["ordinal"],
            129
        );
        assert_eq!(
            migrated.get("settings").await.unwrap().unwrap()["model"],
            "new"
        );
        assert_eq!(
            migrated
                .get("agent:shared_default:model")
                .await
                .unwrap()
                .unwrap()["model"],
            "new-agent"
        );
        assert_eq!(
            migrated
                .get("receipt:message:old:req")
                .await
                .unwrap()
                .unwrap()["result"]["run_id"],
            "r1"
        );
        assert_eq!(
            migrated.get("run:r1").await.unwrap().unwrap()["status"],
            "completed"
        );
        assert_eq!(migrated.context("old").await.unwrap().len(), 2);
        let (messages, cursor) = migrated.chat_snapshot("old").await.unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["content"], "hello");
        assert_eq!(messages[1]["content"], "world");
        assert_eq!(migrated.recent_runs(Some("old")).await.unwrap().len(), 1);
        let events = migrated.events("old", 0).await.unwrap();
        assert_eq!(
            events
                .iter()
                .map(|event| event["seq"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            vec![1, 2, 3, 4, 5, 6]
        );
        assert_eq!(migrated.events("old", 4).await.unwrap().len(), 2);
        assert_eq!(events[4]["payload"]["content"], "hello");
        let mapped: i64 =
            sqlx::query_scalar("SELECT new_seq FROM legacy_event_map WHERE legacy_seq=4")
                .fetch_one(&migrated.pool)
                .await
                .unwrap();
        assert_eq!(mapped, 5);
        let app_event: Vec<u8> = sqlx::query_scalar("SELECT payload FROM events WHERE seq=10")
            .fetch_one(&migrated.app_pool)
            .await
            .unwrap();
        assert_eq!(migrated.unseal(&app_event).unwrap()["version"], 3);
        assert_eq!(migrated.get("policy").await.unwrap().unwrap()["version"], 4);
        assert_eq!(
            migrated.get("provider_tokens").await.unwrap().unwrap()["access_token"],
            "new"
        );
        assert_eq!(
            migrated
                .get("storage:split_migrated")
                .await
                .unwrap()
                .unwrap()["version"],
            2
        );
        migrated.app_pool.close().await;
        migrated.pool.close().await;
        migrated.agent_pool.close().await;
        let reopened = unmoved(root.path()).await;
        assert_eq!(reopened.chat_snapshot("old").await.unwrap().1, cursor);
        assert_eq!(reopened.events("old", 0).await.unwrap().len(), 6);
        assert!(legacy_path.exists());
    }
    /// Verify a conflicting initial migration leaves no false completion marker.
    #[tokio::test]
    async fn split_storage_rejects_conflicting_destination_without_completion_marker() {
        let root = tempfile::tempdir().unwrap();
        let first = unmoved(root.path()).await;
        first
            .put("settings", &json!({"model":"new"}))
            .await
            .unwrap();
        let legacy_path = root.path().join("runtime.sqlite");
        let legacy = SqlitePool::connect(&format!("sqlite://{}?mode=rwc", legacy_path.display()))
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB NOT NULL);
            CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT NOT NULL,kind TEXT NOT NULL,payload BLOB NOT NULL);
            CREATE TABLE run_index(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,status TEXT NOT NULL,updated_at INTEGER NOT NULL);")
            .execute(&legacy).await.unwrap();
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind("settings")
            .bind(first.seal(&json!({"model":"old"})).unwrap())
            .execute(&legacy)
            .await
            .unwrap();
        legacy.close().await;
        first.app_pool.close().await;
        first.pool.close().await;
        first.agent_pool.close().await;
        let err = Store::open_moving(root.path(), false).await.err().unwrap();
        assert!(
            err.to_string().contains("Conflicting migrated document"),
            "{err:#}"
        );
        let app = open_pool(&root.path().join("db/app.db"), true, false)
            .await
            .unwrap();
        assert!(sqlx::query_scalar::<_, Vec<u8>>(
            "SELECT value FROM docs WHERE key='storage:split_migrated'"
        )
        .fetch_optional(&app)
        .await
        .unwrap()
        .is_none());
    }
    /// Verify conflicting run identity/status blocks migration without overwriting destination state.
    #[tokio::test]
    async fn version_one_migration_rejects_conflicting_run_index() {
        let root = tempfile::tempdir().unwrap();
        let first = unmoved(root.path()).await;
        first
            .put("storage:split_migrated", &json!({"version":1}))
            .await
            .unwrap();
        sqlx::query("INSERT INTO run_index(id,session_id,status,updated_at) VALUES('r1','new','running',20)")
            .execute(&first.pool).await.unwrap();
        let path = root.path().join("runtime.sqlite");
        let legacy = SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB NOT NULL);
            CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT NOT NULL,kind TEXT NOT NULL,payload BLOB NOT NULL);
            CREATE TABLE run_index(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,status TEXT NOT NULL,updated_at INTEGER NOT NULL);")
            .execute(&legacy).await.unwrap();
        sqlx::query("INSERT INTO run_index(id,session_id,status,updated_at) VALUES('r1','old','completed',10)")
            .execute(&legacy).await.unwrap();
        legacy.close().await;
        first.app_pool.close().await;
        first.pool.close().await;
        first.agent_pool.close().await;
        let err = Store::open_moving(root.path(), false).await.err().unwrap();
        assert!(
            err.to_string()
                .contains("Conflicting migrated run index: r1"),
            "{err:#}"
        );
        let user = open_pool(&root.path().join("user_data/admin/admin.db"), true, true)
            .await
            .unwrap();
        let status: String = sqlx::query_scalar("SELECT status FROM run_index WHERE id='r1'")
            .fetch_one(&user)
            .await
            .unwrap();
        assert_eq!(status, "running");
        let app = open_pool(&root.path().join("db/app.db"), true, false)
            .await
            .unwrap();
        let marker: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='storage:split_migrated'")
                .fetch_one(&app)
                .await
                .unwrap();
        assert_eq!(first.unseal(&marker).unwrap()["version"], 1);
    }
    /// Verify resumed migration allocates new sequences when an older event already owns the tempting destination sequence.
    #[tokio::test]
    async fn version_one_retry_does_not_reuse_an_already_mapped_event_sequence() {
        let root = tempfile::tempdir().unwrap();
        let first = unmoved(root.path()).await;
        first
            .put("storage:split_migrated", &json!({"version":1}))
            .await
            .unwrap();
        for ordinal in 1..=4 {
            first
                .event("old", "split", &json!({"ordinal":ordinal}))
                .await
                .unwrap();
        }
        let user_payload = json!({"kind":"legacy-user"});
        let app_payload = json!({"kind":"legacy-app"});
        sqlx::query("INSERT INTO events(seq,session_id,kind,payload) VALUES(5,'old','legacy',?)")
            .bind(first.seal(&user_payload).unwrap())
            .execute(&first.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO legacy_event_map(legacy_seq,new_seq) VALUES(4,5)")
            .execute(&first.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO events(seq,session_id,kind,payload) VALUES(9,'','split',?)")
            .bind(first.seal(&json!({"kind":"split-app"})).unwrap())
            .execute(&first.app_pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO events(seq,session_id,kind,payload) VALUES(10,'','legacy',?)")
            .bind(first.seal(&app_payload).unwrap())
            .execute(&first.app_pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO legacy_event_map(legacy_seq,new_seq) VALUES(9,10)")
            .execute(&first.app_pool)
            .await
            .unwrap();
        let path = root.path().join("runtime.sqlite");
        let legacy = SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB NOT NULL);
            CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT NOT NULL,kind TEXT NOT NULL,payload BLOB NOT NULL);
            CREATE TABLE run_index(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,status TEXT NOT NULL,updated_at INTEGER NOT NULL);")
            .execute(&legacy).await.unwrap();
        for (seq, sid, payload) in [
            (4, "old", &user_payload),
            (5, "old", &user_payload),
            (9, "", &app_payload),
            (10, "", &app_payload),
        ] {
            sqlx::query("INSERT INTO events(seq,session_id,kind,payload) VALUES(?,?,?,?)")
                .bind(seq)
                .bind(sid)
                .bind("legacy")
                .bind(first.seal(payload).unwrap())
                .execute(&legacy)
                .await
                .unwrap();
        }
        legacy.close().await;
        first.app_pool.close().await;
        first.pool.close().await;
        first.agent_pool.close().await;
        let migrated = unmoved(root.path()).await;
        let user_map: i64 =
            sqlx::query_scalar("SELECT new_seq FROM legacy_event_map WHERE legacy_seq=5")
                .fetch_one(&migrated.pool)
                .await
                .unwrap();
        let app_map: i64 =
            sqlx::query_scalar("SELECT new_seq FROM legacy_event_map WHERE legacy_seq=10")
                .fetch_one(&migrated.app_pool)
                .await
                .unwrap();
        assert_eq!((user_map, app_map), (6, 11));
        assert_eq!(migrated.events("old", 0).await.unwrap().len(), 6);
        migrated.app_pool.close().await;
        migrated.pool.close().await;
        migrated.agent_pool.close().await;
        let reopened = unmoved(root.path()).await;
        assert_eq!(reopened.events("old", 0).await.unwrap().len(), 6);
        // Start-up's own audit events (the test accounts it creates) are not migrated ones.
        let app_count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM events WHERE kind!='account_created'")
                .fetch_one(&reopened.app_pool)
                .await
                .unwrap();
        assert_eq!(app_count, 3);
    }
    /// Verify bounded state inspection preserves session isolation and omits pending/provider secrets.
    #[tokio::test]
    async fn typed_state_inspection_is_session_scoped_bounded_and_redacted() {
        let root = tempfile::tempdir().unwrap();
        let s = Store::open(root.path()).await.unwrap();
        s.put(
            "session:a",
            &json!({"id":"a","title":"Alpha","created_at":12}),
        )
        .await
        .unwrap();
        s.put(
            "session:b",
            &json!({"id":"b","title":"Beta","created_at":13}),
        )
        .await
        .unwrap();
        for (seq, sid) in [(2, "a"), (4, "a"), (5, "b"), (6, "a")] {
            sqlx::query("INSERT INTO chat(seq,id,session_id,run_id,role,content,created_at) VALUES(?,?,?,?,?,?,?)")
                .bind(seq).bind(format!("message:{seq}")).bind(sid)
                .bind(format!("run:{seq}")).bind("user")
                .bind(s.seal(&json!(format!("text {seq}"))).unwrap())
                .bind(100 + seq).execute(&s.pool).await.unwrap();
        }
        let summary = s.session_summary("a").await.unwrap();
        assert_eq!(
            summary,
            json!({"id":"a","title":"Alpha","created_at":12,"chat_count":3,"chat_cursor":6})
        );
        let first = s.chat_page("a", 0, 2).await.unwrap();
        assert_eq!(first["messages"].as_array().unwrap().len(), 2);
        assert_eq!(first["messages"][0]["seq"], 2);
        assert_eq!(first["messages"][1]["seq"], 4);
        assert_eq!(first["next_seq"], 4);
        assert_eq!(first["has_more"], true);
        let second = s.chat_page("a", 4, 2).await.unwrap();
        assert_eq!(second["messages"].as_array().unwrap().len(), 1);
        assert_eq!(second["messages"][0]["seq"], 6);
        assert_eq!(second["next_seq"], 6);
        assert_eq!(second["has_more"], false);
        let empty = s.chat_page("a", 6, 2).await.unwrap();
        assert_eq!(empty["next_seq"], 6);
        assert_eq!(empty["has_more"], false);
        assert!(empty["messages"].as_array().unwrap().is_empty());
        for (after, limit) in [(-1, 1), (0, 0), (0, 51)] {
            assert!(s.chat_page("a", after, limit).await.is_err());
        }
        assert!(s.session_summary("missing").await.is_err());
        assert!(s.chat_page("missing", 0, 1).await.is_err());

        for (id, sid, updated_at) in [("r1", "a", 10), ("r2", "a", 20), ("r3", "b", 30)] {
            s.put(&format!("run:{id}"), &json!({
                "id":id,"session_id":sid,"status":"completed","updated_at":updated_at,
                "error":null,"uncertain":false,"turns":2,
                "pending":{"secret":"do not expose"},"provider_selection":{"token":"do not expose"}
            })).await.unwrap();
        }
        let runs = s.run_summaries("a", 2).await.unwrap();
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0]["id"], "r2");
        assert_eq!(runs[1]["id"], "r1");
        let keys = runs[0]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(
            keys,
            vec!["error", "id", "status", "turns", "uncertain", "updated_at"]
        );
        assert!(!serde_json::to_string(&runs)
            .unwrap()
            .contains("do not expose"));
        assert_eq!(s.run_summaries("a", 1).await.unwrap().len(), 1);
        assert!(s.run_summaries("a", 0).await.is_err());
        assert!(s.run_summaries("a", 51).await.is_err());
        assert!(s.run_summaries("missing", 1).await.is_err());
    }
    /// Verify encrypted records survive reopen and reject ciphertext tampering.
    #[tokio::test]
    async fn encrypted_records_survive_reopen_and_tampering_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let s = Store::open(root.path()).await.unwrap();
        s.put("secret", &json!({"content":"private text"}))
            .await
            .unwrap();
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='secret'")
            .fetch_one(&s.app_pool)
            .await
            .unwrap();
        assert!(!raw.windows(12).any(|w| w == b"private text"));
        let mut corrupt = raw.clone();
        corrupt[15] ^= 1;
        assert!(s.unseal(&corrupt).is_err());
        s.app_pool.close().await;
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            reopened.get("secret").await.unwrap().unwrap()["content"],
            "private text"
        );
    }
    /// Verify session event replay resumes strictly after the returned sequence.
    #[tokio::test]
    async fn replay_cursor_has_no_duplicate_events() {
        let root = tempfile::tempdir().unwrap();
        let s = Store::open(root.path()).await.unwrap();
        s.event("a", "message", &json!({"text":"one"}))
            .await
            .unwrap();
        let events = s.events("a", 0).await.unwrap();
        assert_eq!(events.len(), 1);
        assert!(s
            .events("a", events[0]["seq"].as_i64().unwrap())
            .await
            .unwrap()
            .is_empty());
        assert!(s.events("b", 0).await.unwrap().is_empty());
    }
    /// Verify reopening existing data with a missing key fails without publishing a replacement.
    #[tokio::test]
    async fn missing_key_does_not_create_unusable_replacement() {
        let root = tempfile::tempdir().unwrap();
        let s = Store::open(root.path()).await.unwrap();
        s.put("secret", &json!({"content":"private text"}))
            .await
            .unwrap();
        s.pool.close().await;
        std::fs::remove_file(root.path().join("encryption.key")).unwrap();
        let err = Store::open(root.path()).await.err().unwrap();
        assert!(err.to_string().contains("encryption key is missing"));
        assert!(!root.path().join("encryption.key").exists());
    }
    /// Race key creators and verify every caller observes the same complete published key.
    #[test]
    fn concurrent_key_creation_publishes_one_complete_key() {
        let root = tempfile::tempdir().unwrap();
        let handles = (0..8)
            .map(|_| {
                let path = root.path().to_path_buf();
                std::thread::spawn(move || load_or_create_key(&path).unwrap().expose().to_vec())
            })
            .collect::<Vec<_>>();
        let keys = handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect::<Vec<_>>();
        assert!(keys.iter().all(|key| key == &keys[0]));
        assert_eq!(
            std::fs::read(root.path().join("encryption.key")).unwrap(),
            keys[0]
        );
    }
    /// Verify progress publication is nonterminal, idempotent by stable ID and rejects conflicting text.
    #[tokio::test]
    async fn working_message_is_atomic_nonterminal_and_idempotent() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let mut run = json!({"id":"working-run","session_id":"working-session",
            "status":"running","generation":"generation","lease_epoch":0,
            "input":[{"type":"function_call_output","call_id":"call-1","output":"ok"}],
            "turns":1});
        store
            .put(
                "session:working-session",
                &json!({"id":"working-session","created_at":1}),
            )
            .await
            .unwrap();
        let payload = json!({"id":"working:working-run:call-1","text":"Progress update"});
        store
            .save_run(&mut run, "working_message", &payload)
            .await
            .unwrap();
        store
            .save_run(&mut run, "working_message", &payload)
            .await
            .unwrap();
        let summary = store.session_read_summary("working-session").await.unwrap();
        assert!(summary["last_active_at"].as_i64().unwrap() > 1);
        let rows = sqlx::query("SELECT id,terminal_run_id,content FROM chat WHERE run_id=?")
            .bind("working-run")
            .fetch_all(&store.pool)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].get::<String, _>("id"), "working:working-run:call-1");
        assert!(rows[0]
            .get::<Option<String>, _>("terminal_run_id")
            .is_none());
        assert_eq!(
            store.unseal(&rows[0].get::<Vec<u8>, _>("content")).unwrap(),
            json!("Progress update")
        );
        let conflict = json!({"id":"working:working-run:call-1","text":"Different"});
        assert!(store
            .save_run(&mut run, "working_message", &conflict)
            .await
            .is_err());
    }
    /// Verify a closer or chat panel publishes the newest live message, even after other tools.
    #[tokio::test]
    async fn closing_tool_keeps_the_live_message() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:keep-session",
                &json!({"id":"keep-session","created_at":1}),
            )
            .await
            .unwrap();
        let mut run = json!({"id":"keep-run","session_id":"keep-session","status":"running",
            "generation":"generation","lease_epoch":0,"input":[],"model_turn":1});
        let say = |text: &str| {
            json!({"output":[{"type":"message","role":"assistant",
                "content":[{"type":"output_text","text":text}]}]})
        };
        let call = |name: &str| json!({"output":[{"type":"function_call","call_id":name,"name":name,"arguments":"{}"}]});
        store
            .save_run(&mut run, "model_output", &say("Answer"))
            .await
            .unwrap();
        // Other tools between the message and the closer do not matter.
        run["model_turn"] = json!(2);
        store
            .save_run(&mut run, "model_output", &call("file_read"))
            .await
            .unwrap();
        run["model_turn"] = json!(3);
        store
            .save_run(&mut run, "model_output", &call("ask_user_form"))
            .await
            .unwrap();
        run["model_turn"] = json!(4);
        run["status"] = json!("completed");
        let mut terminal = say("Pick one");
        terminal["terminal_text"] = json!("Pick one");
        store
            .save_run(&mut run, "model_output", &terminal)
            .await
            .unwrap();
        let (chat, _) = store.chat_snapshot("keep-session").await.unwrap();
        let ids = chat
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            ids,
            ["working:keep-run:1:kept:echo:0", "assistant:keep-run"]
        );
        assert_eq!(chat[0]["content"], "Answer");
        // A final reply that repeats the kept message with a few words added replaces it.
        let kept = "The UI tests passed for all four idle page fixes and nothing has been released yet. Release now?";
        let mut run = json!({"id":"same-run","session_id":"keep-session","status":"running",
            "generation":"generation","lease_epoch":0,"input":[],"model_turn":1});
        store
            .save_run(&mut run, "model_output", &say(kept))
            .await
            .unwrap();
        run["model_turn"] = json!(2);
        store
            .save_run(&mut run, "model_output", &call("ask_user_form"))
            .await
            .unwrap();
        run["model_turn"] = json!(3);
        run["status"] = json!("completed");
        let reply = format!("{kept} Use the panel below.");
        let mut terminal = say(&reply);
        terminal["terminal_text"] = json!(reply);
        store
            .save_run(&mut run, "model_output", &terminal)
            .await
            .unwrap();
        let (chat, _) = store.chat_snapshot("keep-session").await.unwrap();
        let ids = chat
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(ids[2..], ["assistant:same-run"]);
    }
    /// Verify the near-duplicate threshold: 0 turns it off, 1 needs the same set of words.
    #[test]
    fn near_duplicate_follows_its_threshold() {
        let kept = json!("Tests passed. Release now?");
        let reply = json!("Tests passed. Release now? Use the panel.");
        assert!(super::near_duplicate(&kept, &reply, 0.5));
        assert!(!super::near_duplicate(&kept, &reply, 0.8));
        assert!(!super::near_duplicate(&kept, &kept, 0.0));
        assert!(super::near_duplicate(
            &kept,
            &json!("tests passed release now"),
            1.0
        ));
    }
    /// Verify a run's live row follows its newest unpublished message, survives a user message
    /// and run end, and gives way to an agent publication or terminal reply.
    #[tokio::test]
    async fn live_message_holds_one_slot_per_publication() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:live-session",
                &json!({"id":"live-session","created_at":1}),
            )
            .await
            .unwrap();
        let mut run = json!({"id":"live-run","session_id":"live-session","status":"running",
            "generation":"generation","lease_epoch":0,"input":[],"model_turn":1});
        let say = |text: &str| {
            json!({"output":[{"type":"message","role":"assistant",
                "content":[{"type":"output_text","text":text}]}]})
        };
        let ids = |chat: Vec<Value>| {
            chat.iter()
                .map(|m| m["id"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        store
            .save_run(&mut run, "model_output", &say("One"))
            .await
            .unwrap();
        run["model_turn"] = json!(2);
        store
            .save_run(&mut run, "model_output", &say("Two"))
            .await
            .unwrap();
        // A replayed step does not duplicate the row it already wrote.
        store
            .save_run(&mut run, "model_output", &say("Two"))
            .await
            .unwrap();
        let (chat, _) = store.chat_snapshot("live-session").await.unwrap();
        assert_eq!(ids(chat.clone()), ["live:live-run:2:0"]);
        assert_eq!(chat[0]["content"], "Two");
        // A user message closes the slot; the next update opens a new one below it.
        sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES('user:next','live-session','next','user',?,1)")
            .bind(store.encode_user_record(&json!("?")).unwrap())
            .execute(&store.pool).await.unwrap();
        run["model_turn"] = json!(3);
        store
            .save_run(&mut run, "model_output", &say("Three"))
            .await
            .unwrap();
        let payload = json!({"id":"working:live-run:3:0","text":"Published","replaces_live":true});
        store
            .save_run(&mut run, "working_message", &payload)
            .await
            .unwrap();
        run["model_turn"] = json!(4);
        store
            .save_run(&mut run, "model_output", &say("Four"))
            .await
            .unwrap();
        let (chat, _) = store.chat_snapshot("live-session").await.unwrap();
        assert_eq!(
            ids(chat),
            [
                "live:live-run:2:0",
                "user:next",
                "working:live-run:3:0",
                "live:live-run:4:0"
            ]
        );
        run["model_turn"] = json!(5);
        run["status"] = json!("completed");
        let mut terminal = say("Done");
        terminal["terminal_text"] = json!("Done");
        store
            .save_run(&mut run, "model_output", &terminal)
            .await
            .unwrap();
        let (chat, _) = store.chat_snapshot("live-session").await.unwrap();
        assert_eq!(
            ids(chat),
            [
                "live:live-run:2:0",
                "user:next",
                "working:live-run:3:0",
                "assistant:live-run"
            ]
        );
    }
    /// Verify automatic working bubbles retain model order and reject oversized publication without partial changes.
    #[tokio::test]
    async fn auto_promotion_is_ordered_atomic_and_idempotent() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:auto-session",
                &json!({"id":"auto-session","created_at":1}),
            )
            .await
            .unwrap();
        let mut run = json!({"id":"auto-run","session_id":"auto-session","status":"running",
            "generation":"generation","lease_epoch":0,"input":[],"turns":1});
        let output = json!([
            {"type":"message","role":"assistant","content":[{"type":"output_text","text":"First"}]},
            {"type":"function_call","call_id":"read-1","name":"file_read","arguments":"{}"},
            {"type":"message","role":"assistant","content":[{"type":"output_text","text":"Second"}]}
        ]);
        let payload = json!({"output":output,"auto_promote":true});
        store
            .save_run(&mut run, "model_output", &payload)
            .await
            .unwrap();
        store
            .save_run(&mut run, "model_output", &payload)
            .await
            .unwrap();
        let (chat, _) = store.chat_snapshot("auto-session").await.unwrap();
        assert_eq!(chat.len(), 2);
        assert_eq!(chat[0]["id"], "working:auto-run:auto:1:0");
        assert_eq!(chat[0]["content"], "First");
        assert_eq!(chat[1]["id"], "working:auto-run:auto:1:2");
        assert_eq!(chat[1]["content"], "Second");
        let activity = store
            .private_activity("auto-session", 0, false)
            .await
            .unwrap();
        assert_eq!(activity["events"].as_array().unwrap().len(), 3);
        assert_eq!(activity["segments"].as_array().unwrap().len(), 2);
        let mut oversized = json!({"id":"too-large","session_id":"auto-session","status":"running",
            "generation":"generation","lease_epoch":0,"input":[],"turns":1});
        let bad = json!({"output":[{"type":"message","content":[{"text":"x".repeat(16385)}]}],
            "auto_promote":true});
        assert!(store
            .save_run(&mut oversized, "model_output", &bad)
            .await
            .is_err());
        let (unchanged, _) = store.chat_snapshot("auto-session").await.unwrap();
        assert_eq!(unchanged.len(), 2);
    }
    /// Create a real claimed run with substantial split input for lease ownership and writer-race tests.
    async fn renewal_fixture() -> (tempfile::TempDir, Store, Value) {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        store
            .put(
                "session:renew-session",
                &json!({"id":"renew-session","agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        let mut run = json!({"id":"renew-run","session_id":"renew-session","status":"queued",
            "generation":"","run_revision":0,"turns":1,"updated_at":1,
            "input":(0..64).map(|i|json!({"role":"user","content":format!("{i}:{}","x".repeat(4096))})).collect::<Vec<_>>()});
        store.put("run:renew-run", &run).await.unwrap();
        assert!(store
            .claim_run(&mut run, "renew-owner", "renew-generation")
            .await
            .unwrap());
        (root, store, run)
    }

    /// The engine's and the store's finished-run shapes agree, so the engine's run fence
    /// matches what every writer stores.
    #[test]
    fn engine_and_store_trim_finished_runs_the_same_way() {
        for status in ["completed", "cancelled", "failed", "running"] {
            let run = json!({"id":"r","status":status,"input":[{"role":"user","content":"hi"}],
                "tool_result_projection":{"revision":1}});
            let stored = webagent_storage::recovery::finished_run(&run);
            assert_eq!(stored, webagent_engine::repository::finished_record(&run));
            assert_eq!(
                webagent_storage::recovery::finished_run(&stored),
                webagent_engine::repository::finished_record(&stored)
            );
        }
    }

    /// A run that finishes drops its stored input copy and duplicate-result tracking; the
    /// session keeps the tracking for the next run. A finished run written outside the
    /// engine (here the user's cancel) is stored the same way.
    #[tokio::test]
    async fn finished_run_drops_its_input_copy_and_keeps_session_projection() {
        let (_root, store, mut run) = renewal_fixture().await;
        run["tool_result_projection"] = json!({"revision":1,"origins":{}});
        run["status"] = json!("cancelled");
        store
            .save_run_override(&mut run, "run_status", &json!({"id":"renew-run"}))
            .await
            .unwrap();
        let rows: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM recovery_input WHERE run_id='renew-run'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(rows, 0);
        let stored = store.get("run:renew-run").await.unwrap().unwrap();
        assert_eq!(stored["status"], "cancelled");
        assert_eq!(stored["input"], json!([]));
        assert!(stored.get("tool_result_projection").is_none());
        let session = store.get("session:renew-session").await.unwrap().unwrap();
        assert_eq!(session["tool_result_projection_mark"]["revision"], 1);
        let kept = store.get("session_projection:renew-session").await.unwrap();
        assert_eq!(
            kept.unwrap()["tool_result_projection"],
            json!({"revision":1,"origins":{}})
        );
        // The cancel command saves through the shared document write, not the engine.
        let cancelled = json!({"id":"cancelled-run","session_id":"renew-session",
            "status":"cancelled","run_revision":0,"input":[{"role":"user","content":"x"}]});
        store
            .atomic_docs_event(
                vec![("run:cancelled-run".into(), cancelled.clone())],
                "renew-session",
                "run_status",
                &json!({"id":"cancelled-run","status":"cancelled"}),
            )
            .await
            .unwrap();
        let stored = store.get("run:cancelled-run").await.unwrap().unwrap();
        assert_eq!(stored["input"], json!([]));
        assert_eq!(
            stored["input_digest"],
            webagent_configuration::digest(&cancelled["input"])
        );
    }

    /// Verify renewal uses small metadata and rejects wrong generation, owner, epoch and stopped runs.
    #[tokio::test]
    async fn renewal_metadata_keeps_large_input_and_rejects_stale_ownership() {
        let (_root, store, run) = renewal_fixture().await;
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='run:renew-run'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        let metadata = store.unseal(&raw).unwrap();
        assert!(metadata["input"].is_null());
        assert_eq!(metadata["_recovery_input"]["count"], 64);
        assert_eq!(metadata["generation"], "renew-generation");
        assert_eq!(metadata["lease_epoch"], run["lease_epoch"]);
        sqlx::query("UPDATE run_index SET lease_expires_at=0 WHERE id='renew-run'")
            .execute(&store.pool)
            .await
            .unwrap();
        let epoch = run["lease_epoch"].as_i64().unwrap();
        assert!(store
            .renew_run_lease("renew-run", "renew-generation", "renew-owner", epoch)
            .await
            .unwrap());
        let before: i64 =
            sqlx::query_scalar("SELECT lease_expires_at FROM run_index WHERE id='renew-run'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert!(before > webagent_host_core::now() as i64);
        for (generation, owner, attempt_epoch) in [
            ("wrong-generation", "renew-owner", epoch),
            ("renew-generation", "wrong-owner", epoch),
            ("renew-generation", "renew-owner", epoch + 1),
        ] {
            assert!(!store
                .renew_run_lease("renew-run", generation, owner, attempt_epoch)
                .await
                .unwrap());
            let after: i64 =
                sqlx::query_scalar("SELECT lease_expires_at FROM run_index WHERE id='renew-run'")
                    .fetch_one(&store.pool)
                    .await
                    .unwrap();
            assert_eq!(after, before);
        }
        assert!(!store
            .renew_run_lease("missing-run", "renew-generation", "renew-owner", epoch)
            .await
            .unwrap());
        let mut stopped = run.clone();
        stopped["status"] = json!("stopped");
        store
            .save_run(&mut stopped, "run_status", &json!({}))
            .await
            .unwrap();
        assert!(!store
            .renew_run_lease("renew-run", "renew-generation", "renew-owner", epoch)
            .await
            .unwrap());
    }

    /// Demonstrate the obsolete deferred renewal snapshot fails after a real queue commit, then exercise the reserved-writer path.
    #[tokio::test]
    async fn renewal_deferred_snapshot_reproduces_concurrent_queue_write_conflict() {
        let (_root, store, run) = renewal_fixture().await;
        let mut old = store.pool.begin().await.unwrap();
        let _: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='run:renew-run'")
            .fetch_one(&mut *old)
            .await
            .unwrap();
        let entry = json!({"id":"queued-followup","message_id":"user:queued-followup","session_id":"renew-session",
            "agent_id":"shared_default","revision":0,"status":"pending","review_status":"acceptable","choice":"steer",
            "content":"ordinary followup","context_content":"ordinary followup","attachments":[]});
        // A real queue submission commits between the old renewal read/write.
        store
            .followup_submit(
                "renew-session",
                entry,
                vec![],
                "queued-followup",
                "digest",
                &json!({}),
            )
            .await
            .unwrap();
        let failure=sqlx::query("UPDATE run_index SET lease_expires_at=? WHERE id=? AND lease_owner=? AND lease_epoch=?")
            .bind(webagent_host_core::now() as i64+30).bind("renew-run").bind("renew-owner").bind(run["lease_epoch"].as_i64().unwrap())
            .execute(&mut *old).await.unwrap_err();
        assert_eq!(
            failure
                .as_database_error()
                .and_then(|e| e.code())
                .as_deref(),
            Some("517")
        );
        old.rollback().await.unwrap();
        assert!(store
            .renew_run_lease(
                "renew-run",
                "renew-generation",
                "renew-owner",
                run["lease_epoch"].as_i64().unwrap()
            )
            .await
            .unwrap());
        assert_eq!(
            store.followup_queue("renew-session").await.unwrap()["entries"][0]["status"],
            "pending"
        );
    }

    /// Verify lease renewal waits behind an active writer without spuriously abandoning ownership.
    #[tokio::test]
    async fn renewal_waits_for_queue_writer_instead_of_cancelling_owned_run() {
        let (_root, store, run) = renewal_fixture().await;
        let epoch = run["lease_epoch"].as_i64().unwrap();
        for revision in 1..=3 {
            let mut queue_writer = store.pool.begin().await.unwrap();
            let queue = json!({"schema_version":1,"session_id":"renew-session","revision":revision,
                "held":false,"reason":null,"entries":[]});
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
                .bind("followup_queue:renew-session").bind(store.seal(&queue).unwrap()).execute(&mut *queue_writer).await.unwrap();
            let renewed_store = store.clone();
            let (started, ready) = tokio::sync::oneshot::channel();
            let renewal = tokio::spawn(async move {
                started.send(()).unwrap();
                renewed_store
                    .renew_run_lease("renew-run", "renew-generation", "renew-owner", epoch)
                    .await
            });
            ready.await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            assert!(
                !renewal.is_finished(),
                "Renewal must wait behind an existing writer, not fail a read-to-write upgrade"
            );
            queue_writer.commit().await.unwrap();
            assert!(
                tokio::time::timeout(std::time::Duration::from_secs(10), renewal)
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap()
            );
            assert_eq!(
                store.followup_queue("renew-session").await.unwrap()["revision"],
                revision
            );
            assert_eq!(
                store.get("run:renew-run").await.unwrap().unwrap()["generation"],
                "renew-generation"
            );
        }
    }

    /// Verify command acknowledgment, takeover and lease expiry preserve exactly one authorized terminal publication.
    #[tokio::test]
    async fn command_ack_and_lease_takeover_fence_terminal_publication() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        if store.account_by_id("admin").await.unwrap().is_none() {
            store
                .create_admin_account("root", "long-hash-placeholder", "generation")
                .await
                .unwrap();
        }

        store
            .put(
                "session:s1",
                &json!({"id":"s1","agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        let run = json!({"id":"r1","session_id":"s1","status":"queued","generation":"",
            "input":[],"turns":1,"updated_at":1});
        store
            .atomic_docs_event(
                vec![
                    ("run:r1".into(), run.clone()),
                    (
                        "receipt:message:s1:one".into(),
                        json!({"result":{"run_id":"r1"}}),
                    ),
                ],
                "s1",
                "message",
                &json!({"role":"user","content":"hello","run_id":"r1"}),
            )
            .await
            .unwrap();
        assert_eq!(store.acknowledge_loop_commands().await.unwrap(), 1);
        assert_eq!(store.acknowledge_loop_commands().await.unwrap(), 0);
        let mut first = store.get("run:r1").await.unwrap().unwrap();
        assert!(store
            .claim_run(&mut first, "loop-a", "generation-a")
            .await
            .unwrap());
        let mut stale_http = first.clone();
        first["pending"] = json!({"state":"executing","name":"file_write"});
        store
            .save_run(&mut first, "run_status", &json!({}))
            .await
            .unwrap();
        stale_http["status"] = json!("stopped");
        assert!(store
            .save_run(&mut stale_http, "run_status", &json!({}))
            .await
            .is_err());
        assert_eq!(
            store.get("run:r1").await.unwrap().unwrap()["pending"]["state"],
            "executing"
        );
        let rejected = store
            .atomic_docs_event(
                vec![
                    ("run:r1".into(), stale_http.clone()),
                    ("receipt:run:r1:cancel:stale".into(), json!({"result":{}})),
                ],
                "s1",
                "run_status",
                &json!({"id":"r1","status":"stopped"}),
            )
            .await;
        assert!(rejected.is_err());
        assert!(store
            .get("receipt:run:r1:cancel:stale")
            .await
            .unwrap()
            .is_none());
        first["status"] = json!("queued");
        store
            .save_run(&mut first, "run_status", &json!({}))
            .await
            .unwrap();
        let mut second = store.get("run:r1").await.unwrap().unwrap();
        assert!(store
            .claim_run(&mut second, "loop-b", "generation-b")
            .await
            .unwrap());
        sqlx::query("UPDATE run_index SET lease_expires_at=0 WHERE id='r1'")
            .execute(&store.pool)
            .await
            .unwrap();
        let mut expired = second.clone();
        expired["status"] = json!("completed");
        assert!(store
            .save_run(
                &mut expired,
                "model_output",
                &json!({"output":[],"terminal_text":"expired"})
            )
            .await
            .is_err());
        sqlx::query("UPDATE run_index SET lease_expires_at=strftime('%s','now')+30 WHERE id='r1'")
            .execute(&store.pool)
            .await
            .unwrap();
        first["status"] = json!("completed");
        assert!(store
            .save_run(
                &mut first,
                "model_output",
                &json!({"output":[],"terminal_text":"stale"})
            )
            .await
            .is_err());
        let policy = crate::workflow::Policy::resolve(None).unwrap();
        crate::publication::terminal(&store, &mut second, &[], "accepted", &policy)
            .await
            .unwrap();
        crate::publication::terminal(&store, &mut second, &[], "accepted", &policy)
            .await
            .unwrap();
        let chat_count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM chat WHERE terminal_run_id='r1'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        let outbox_count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM publication_outbox WHERE run_id='r1'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!((chat_count, outbox_count), (1, 1));
        let observer = Store::open(root.path()).await.unwrap();
        assert_eq!(
            observer.get("run:r1").await.unwrap().unwrap()["status"],
            "completed"
        );
    }
    /// Status-only saves must leave large history ciphertext untouched, while
    /// append and replacement publish complete recovery state atomically.
    #[tokio::test]
    async fn recovery_input_deltas_survive_reopen_and_reject_incomplete_rows() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        let mut run = json!({"id":"delta","session_id":"s","status":"queued",
            "input":[{"role":"user","content":"雪".repeat(1000)}]});
        store.put("run:delta", &run).await.unwrap();
        let original: Vec<u8> = sqlx::query_scalar(
            "SELECT item FROM recovery_input WHERE run_id='delta' AND ordinal=0",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        store
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .unwrap();
        let unchanged: Vec<u8> = sqlx::query_scalar(
            "SELECT item FROM recovery_input WHERE run_id='delta' AND ordinal=0",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(original, unchanged);
        run["input"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"function_call_output","call_id":"c","output":"ok"}));
        store
            .save_run(&mut run, "tool_result", &json!({}))
            .await
            .unwrap();
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(reopened.get("run:delta").await.unwrap().unwrap(), run);
        assert_eq!(reopened.list("run:").await.unwrap(), vec![run.clone()]);
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='run:delta'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        let metadata = store.unseal(&raw).unwrap();
        assert!(metadata.get("input").is_none());
        assert_eq!(metadata["_recovery_input"]["count"], 2);
        // A failed terminal save must roll back metadata and any item changes.
        let before = run.clone();
        run["status"] = json!("completed");
        run["turns"] = json!(1);
        assert!(store
            .save_run(
                &mut run,
                "model_output",
                &json!({"output":[],"terminal_text":""})
            )
            .await
            .is_err());
        assert_eq!(store.get("run:delta").await.unwrap().unwrap(), before);
        run = before;
        run["input"] = json!([{"role":"user","content":"replacement"}]);
        store
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .unwrap();
        assert_eq!(store.get("run:delta").await.unwrap().unwrap(), run);
        sqlx::query("DELETE FROM recovery_input WHERE run_id='delta'")
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(store
            .get("run:delta")
            .await
            .unwrap_err()
            .to_string()
            .contains("Incomplete recovery"));
        // RECOVERY-WRITE-REGRESSION: corruption cannot be healed by a status save.
        assert!(store
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .is_err());
        store.delete("run:delta").await.unwrap();
        assert!(store.get("run:delta").await.unwrap().is_none());
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM recovery_input WHERE run_id='delta'"
            )
            .fetch_one(&store.pool)
            .await
            .unwrap(),
            0
        );
    }

    /// Verify old inline input remains readable and upgrades through the normal checkpoint writer.
    #[tokio::test]
    async fn legacy_inline_recovery_remains_readable_and_upgrades_on_save() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        let mut run = json!({"id":"legacy-input","session_id":"s","status":"queued","input":[{"role":"user","content":"old"}]});
        sqlx::query("INSERT INTO docs(key,value) VALUES('run:legacy-input',?)")
            .bind(store.seal(&run).unwrap())
            .execute(&store.pool)
            .await
            .unwrap();
        assert_eq!(store.get("run:legacy-input").await.unwrap().unwrap(), run);
        store
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .unwrap();
        assert_eq!(store.get("run:legacy-input").await.unwrap().unwrap(), run);
    }

    /// RECOVERY-HASH-REGRESSION: streaming and buffered hashes agree for nested
    /// objects, escapes, Unicode, numeric values, empty input and large results.
    #[test]
    fn recovery_streaming_digest_matches_compact_json() {
        for item in [
            Value::Null,
            json!([]),
            json!({"text":"雪\n\"", "nested":[true,1,1.25]}),
            json!({"output":"x".repeat(100_000)}),
        ] {
            assert_eq!(
                recovery_item_digest(&item).unwrap(),
                recovery_digest(&serde_json::to_vec(&item).unwrap())
            );
        }
    }

    /// RECOVERY-MANIFEST-REGRESSION: exercise old split records, authenticated
    /// commitments, corruption rejection, and rollback using temporary state only.
    #[tokio::test]
    async fn recovery_manifest_upgrades_legacy_split_and_rejects_corruption() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        let mut run = json!({"id":"manifest","session_id":"s","status":"queued",
            "input":[{"role":"user","content":"雪"},{"role":"assistant","content":"reply"}]});
        store.put("run:manifest", &run).await.unwrap();
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='run:manifest'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        let mut legacy = store.unseal(&raw).unwrap();
        legacy["_recovery_input"]
            .as_object_mut()
            .unwrap()
            .remove("manifest");
        sqlx::query("UPDATE docs SET value=? WHERE key='run:manifest'")
            .bind(store.seal(&legacy).unwrap())
            .execute(&store.pool)
            .await
            .unwrap();
        let before: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT item FROM recovery_input WHERE run_id='manifest' ORDER BY ordinal",
        )
        .fetch_all(&store.pool)
        .await
        .unwrap();
        assert_eq!(store.get("run:manifest").await.unwrap().unwrap(), run);
        store
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .unwrap();
        let metadata_raw: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='run:manifest'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        let metadata = store.unseal(&metadata_raw).unwrap();
        assert_eq!(
            metadata["_recovery_input"]["manifest"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let after: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT item FROM recovery_input WHERE run_id='manifest' ORDER BY ordinal",
        )
        .fetch_all(&store.pool)
        .await
        .unwrap();
        assert_eq!(before, after);
        // A valid ciphertext from another ordinal must also fail, not just junk.
        for damaged in [vec![0u8; 10], before[1].clone()] {
            sqlx::query("UPDATE recovery_input SET item=? WHERE run_id='manifest' AND ordinal=0")
                .bind(damaged)
                .execute(&store.pool)
                .await
                .unwrap();
            assert!(store.get("run:manifest").await.is_err());
            let revision = run["revision"].clone();
            assert!(store
                .save_run(&mut run, "run_status", &json!({}))
                .await
                .is_err());
            assert_eq!(run["revision"], revision);
            let retained: Vec<u8> =
                sqlx::query_scalar("SELECT value FROM docs WHERE key='run:manifest'")
                    .fetch_one(&store.pool)
                    .await
                    .unwrap();
            assert_eq!(metadata_raw, retained);
        }
        sqlx::query("UPDATE recovery_input SET item=? WHERE run_id='manifest' AND ordinal=0")
            .bind(&before[0])
            .execute(&store.pool)
            .await
            .unwrap();
        let mut malformed = metadata.clone();
        malformed["_recovery_input"]["manifest"] = json!([]);
        sqlx::query("UPDATE docs SET value=? WHERE key='run:manifest'")
            .bind(store.seal(&malformed).unwrap())
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(store.get("run:manifest").await.is_err());
        assert!(store
            .save_run(&mut run, "run_status", &json!({}))
            .await
            .is_err());
    }

    /// One retained LRU serves all accounts; identical session IDs remain isolated.
    #[tokio::test]
    async fn shared_context_cache_is_account_scoped_and_reconfiguration_is_global() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        // Fixture-only account creation; exercise the real lazy user-handle path.
        sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES('other','other',?)")
            .bind(
                store
                    .seal_account(&json!({"user_id":"other","username":"other"}))
                    .unwrap(),
            )
            .execute(&store.accounts_pool)
            .await
            .unwrap();
        let other = store.for_user("other").await.unwrap();
        assert!(Arc::ptr_eq(&store.context_cache, &other.context_cache));
        for (handle, text) in [(&store, "admin text"), (&other, "other text")] {
            handle.put("session:s",&json!({"id":"s","checkpoint_input":[{"role":"user","content":text}],"checkpoint_through":0})).await.unwrap();
            assert_eq!(handle.context("s").await.unwrap()[0]["content"], text);
        }
        assert_eq!(
            store.context("s").await.unwrap()[0]["content"],
            "admin text"
        );
        other
            .put(
                "session:s",
                &json!({"id":"s","checkpoint_input":[],"checkpoint_through":0}),
            )
            .await
            .unwrap();
        assert!(store
            .context_cache
            .lock()
            .unwrap()
            .get(&store.context_cache_key("s"), 0, 0)
            .is_some());
        other.configure_cache(0);
        assert!(store
            .context_cache
            .lock()
            .unwrap()
            .get(&store.context_cache_key("s"), 0, 0)
            .is_none());
        assert_eq!(
            store.context("s").await.unwrap()[0]["content"],
            "admin text"
        );
        assert!(store
            .context_cache
            .lock()
            .unwrap()
            .get(&store.context_cache_key("s"), 0, 0)
            .is_none());
    }
}

#[cfg(test)]
mod recovery_measurements {
    use super::*;
    // RECOVERY-SAVE-BENCHMARK: opt-in, temporary encrypted state only. Measure
    // real transactional saves and reopen, not provider latency or total RSS.
    #[tokio::test]
    #[ignore = "repeatable recovery timing fixture"]
    async fn repeated_recovery_save_measurement() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let input = (0..512)
            .map(|i| json!({"role":"user","content":format!("{i}:{}","x".repeat(100))}))
            .collect::<Vec<_>>();
        let mut run =
            json!({"id":"bench","session_id":"bench-session","status":"queued","input":input});
        store.put("run:bench", &run).await.unwrap();
        let original: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT item FROM recovery_input WHERE run_id='bench' ORDER BY ordinal",
        )
        .fetch_all(&store.pool)
        .await
        .unwrap();
        let start = std::time::Instant::now();
        for i in 0..50 {
            run["updated_at"] = json!(i);
            store
                .save_run(&mut run, "run_status", &json!({}))
                .await
                .unwrap();
        }
        let elapsed = start.elapsed();
        let retained: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT item FROM recovery_input WHERE run_id='bench' ORDER BY ordinal",
        )
        .fetch_all(&store.pool)
        .await
        .unwrap();
        assert_eq!(original, retained);
        let start = std::time::Instant::now();
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(reopened.get("run:bench").await.unwrap().unwrap(), run);
        println!("recovery measurement: items=512 status_saves=50 save_total={elapsed:?} reopen_and_read={:?} unchanged_ciphertext_rows=512",start.elapsed());
    }
}

#[cfg(test)]
mod admin_storage_policy_tests {
    use super::*;
    /// Write an isolated administrator encryption policy for plaintext-envelope compatibility tests.
    fn configure(root: &Path, enabled: bool) {
        std::fs::create_dir_all(root.join("config")).unwrap();
        std::fs::write(
            root.join("config/storage-settings.json"),
            serde_json::to_vec(&json!({"admin_database_encryption":{"enabled":enabled}})).unwrap(),
        )
        .unwrap();
    }
    /// Verify live administrator plaintext policy changes preserve authentication and never weaken other storage planes.
    #[tokio::test]
    async fn admin_plaintext_is_scoped_authenticated_and_backward_compatible() {
        let root = tempfile::tempdir().unwrap();
        let old = Store::open(root.path()).await.unwrap();
        let value = json!({"private":"readable admin fixture"});
        old.put("memory:old", &value).await.unwrap();
        configure(root.path(), false);
        let store = Store::open(root.path()).await.unwrap();
        assert_eq!(store.get("memory:old").await.unwrap(), Some(value.clone()));
        store.put("memory:new", &value).await.unwrap();
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='memory:new'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        let mut envelope: Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(envelope["value"], value);
        configure(root.path(), true);
        store.put("memory:live_encrypted", &value).await.unwrap();
        let live_encrypted: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='memory:live_encrypted'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert!(serde_json::from_slice::<Value>(&live_encrypted).is_err());
        configure(root.path(), false);
        store.put("memory:live_plaintext", &value).await.unwrap();
        let live_plaintext: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='memory:live_plaintext'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&live_plaintext).unwrap()["value"],
            value
        );
        envelope["value"]["private"] = json!("tampered");
        assert!(store
            .unseal(&serde_json::to_vec(&envelope).unwrap())
            .is_err());
        store.put("credential:fixture", &value).await.unwrap();
        let secret: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='credential:fixture'")
                .fetch_one(&store.models_pool)
                .await
                .unwrap();
        assert!(serde_json::from_slice::<Value>(&secret).is_err());
        store.put("agent:shared_default", &value).await.unwrap();
        let agent: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='agent:shared_default'")
                .fetch_one(&store.agent_pool)
                .await
                .unwrap();
        assert!(serde_json::from_slice::<Value>(&agent).is_err());
        let mut other = store.clone();
        other.user_id = "other".into();
        assert!(
            serde_json::from_slice::<Value>(&other.encode_user_record(&value).unwrap()).is_err()
        );
        assert!(serde_json::from_slice::<Value>(&store.seal(&value).unwrap()).is_err());
        configure(root.path(), true);
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            reopened.get("memory:new").await.unwrap(),
            Some(value.clone())
        );
        reopened
            .put("memory:encrypted_again", &value)
            .await
            .unwrap();
        let raw: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='memory:encrypted_again'")
                .fetch_one(&reopened.pool)
                .await
                .unwrap();
        assert!(serde_json::from_slice::<Value>(&raw).is_err());
    }
    /// Verify an invalid encryption-policy type prevents storage initialization.
    #[tokio::test]
    async fn invalid_admin_storage_policy_fails_closed() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("config")).unwrap();
        std::fs::write(
            root.path().join("config/storage-settings.json"),
            br#"{"admin_database_encryption":{"enabled":"false"}}"#,
        )
        .unwrap();
        assert!(Store::open(root.path()).await.is_err());
    }
}

#[cfg(test)]
mod core_private_namespace_tests {
    use super::*;
    #[tokio::test]
    async fn core_records_route_to_the_current_user_database() {
        let (_root, app) = crate::runtime_tests::fixture_uninitialized().await;
        let first = app
            .store
            .create_user_account("core-first", "fixture-password-hash-placeholder")
            .await
            .unwrap();
        let second = app
            .store
            .create_user_account("core-second", "fixture-password-hash-placeholder")
            .await
            .unwrap();
        let first = app
            .store
            .for_user(first["user_id"].as_str().unwrap())
            .await
            .unwrap();
        let second = app
            .store
            .for_user(second["user_id"].as_str().unwrap())
            .await
            .unwrap();
        for prefix in [
            "core_visual:",
            "core_vault:",
            "receipt:core_vault:",
            "receipt:core_image:",
            "core_tool:",
            "core_profile:",
            "core_rating:",
            "core_webhook:",
            "core_webhook_log:",
            "core_spawn_origin:",
            "base_tasks:",
            "base_component:",
            "receipt:base:",
        ] {
            let key = format!("{prefix}same-id");
            first.put(&key, &json!({"owner":"first"})).await.unwrap();
            assert_eq!(first.get(&key).await.unwrap().unwrap()["owner"], "first");
            assert!(second.get(&key).await.unwrap().is_none(), "{prefix}");
            assert_eq!(first.list(prefix).await.unwrap().len(), 1);
            assert!(second.list(prefix).await.unwrap().is_empty());
            let leaked: i64 = sqlx::query_scalar("SELECT count(*) FROM docs WHERE key=?")
                .bind(key)
                .fetch_one(&app.store.app_pool)
                .await
                .unwrap();
            assert_eq!(leaked, 0);
        }
    }
}

#[cfg(test)]
mod run_save_shared_read_tests;
