//! Tests of `webagent_store_host::deleted_cleanup` that need the whole app's store.
use super::*;
use crate::store::session::{ChatSessionStoreExt, SessionLifecycle, SessionPatchOutcome};
use crate::EngineAppExt;
use std::time::Duration;
use webagent_storage::settings::DeletedCleanup;
use webagent_store_host::deleted_cleanup::{DeletedCleanupStoreExt, Leftovers};

const DAY: i64 = 86_400;

fn erasing() -> DeletedCleanup {
    DeletedCleanup {
        erase: true,
        retention_days: 30,
        erase_per_day: 200,
        erase_per_pass: 10,
        copy_days: 14,
        ..Default::default()
    }
}

async fn chat(store: &Store, sid: &str, extra: Value) {
    let mut session = json!({"id":sid,"title":"t"});
    for (key, value) in extra.as_object().unwrap() {
        session[key] = value.clone();
    }
    store
        .put(&format!("session:{sid}"), &session)
        .await
        .unwrap();
    leave_copy(store, sid).await;
}

/// The chat's copy of the Main Notes; after a deletion, as those before 2026-12-25 left it.
async fn leave_copy(store: &Store, sid: &str) {
    store
        .put(
            &format!("session_main_notes:{sid}"),
            &json!({"snapshot":"n"}),
        )
        .await
        .unwrap();
}

async fn has_copy(store: &Store, sid: &str) -> bool {
    store
        .get(&format!("session_main_notes:{sid}"))
        .await
        .unwrap()
        .is_some()
}

/// Archives and deletes `sid` under the delete request `request`, as the owner's app does.
async fn delete(store: &Store, sid: &str, request: &str) {
    let body = |request: &str, revision| SessionLifecycle {
        client_request_id: request.into(),
        expected_revision: revision,
    };
    let archived = store
        .lifecycle_session(sid, &body(&format!("archive-{sid}"), 0), false)
        .await
        .unwrap();
    assert!(matches!(archived, SessionPatchOutcome::Saved(_)));
    let deleted = store.delete_session(sid, &body(request, 1)).await.unwrap();
    assert!(matches!(deleted, SessionPatchOutcome::Saved(_)));
    assert!(!has_copy(store, sid).await, "a deletion takes the copy");
}

/// A chat deleted while deletions still left the copy behind.
async fn delete_leaving_copy(store: &Store, sid: &str, request: &str) {
    delete(store, sid, request).await;
    leave_copy(store, sid).await;
}

async fn deleted_at(store: &Store, sid: &str) -> i64 {
    let marker = store.get(&format!("session:{sid}")).await.unwrap().unwrap();
    assert_eq!(marker["status"], "deleted");
    marker["deleted_at"].as_i64().unwrap()
}

/// Every document with its sealed bytes.
async fn documents(store: &Store) -> Vec<(String, Vec<u8>)> {
    sqlx::query_as("SELECT key,value FROM docs ORDER BY key")
        .fetch_all(&store.pool)
        .await
        .unwrap()
}

async fn overwrite(store: &Store, key: &str, value: &Value) {
    sqlx::query("UPDATE docs SET value=? WHERE key=?")
        .bind(store.encode_user_record(value).unwrap())
        .bind(key)
        .execute(&store.pool)
        .await
        .unwrap();
}

/// Deleting a chat takes its People rows with it and, in the application database, who was in it
/// and its links.
#[tokio::test]
async fn deleting_a_chat_takes_its_people_and_links() {
    use crate::store::shared_chat::{PersonChange, SharedSessionStoreExt};
    use webagent_access::chat_people::PARTICIPANT;
    use webagent_chat::shared::NewLink;
    use webagent_chat_host_storage::SharedChatStore;
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    chat(&store, "shared", json!({})).await;
    store
        .register_shared_session("admin", "shared", "shared_default")
        .await
        .unwrap();
    let link = store
        .shared_invite_issue("shared", "admin", &NewLink::one_person("one", 3600))
        .await
        .unwrap();
    store
        .publish_shared_change(
            "shared",
            "bob",
            "Bob",
            PARTICIPANT,
            "Admin",
            PersonChange::JOINED_WHOLE,
        )
        .await
        .unwrap();
    store
        .shared_invite_redeem(link["token"].as_str().unwrap(), "bob")
        .await
        .unwrap();
    let mut connection = store.app_pool.acquire().await.unwrap();
    webagent_notifications::help_alerts::put(
        &mut connection,
        "shared",
        "sam",
        "request",
        "shared_default",
        "admin",
        1,
    )
    .await
    .unwrap();
    drop(connection);
    let rows = |pool: sqlx::SqlitePool, table: &'static str| async move {
        let statement = format!("SELECT COUNT(*) FROM {table}");
        let count: i64 = sqlx::query_scalar(&statement)
            .fetch_one(&pool)
            .await
            .unwrap();
        count
    };
    let owners = ["people_messages", "people_reads"];
    let app = [
        "shared_participants",
        "shared_invitations",
        "shared_invitation_uses",
        "help_alerts",
    ];
    for expected in [1, 0] {
        for table in owners {
            assert_eq!(rows(store.pool.clone(), table).await, expected, "{table}");
        }
        for table in app {
            assert_eq!(
                rows(store.app_pool.clone(), table).await,
                expected,
                "{table}"
            );
        }
        if expected == 1 {
            delete(&store, "shared", "request-1").await;
        }
    }
    assert!(store.shared_directory("shared").await.unwrap().is_some());
}

/// Only chats their owner deleted, past the retention time to the second, are due, and exactly
/// their copy of the Main Notes goes. Counting changes nothing and finds what erasing then takes.
#[tokio::test]
async fn only_owner_deleted_chats_past_the_retention_lose_their_notes_copy() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    for sid in [
        "gone", "agent", "guest", "child", "parent", "unsure", "archived", "active",
    ] {
        chat(&store, sid, json!({})).await;
    }
    chat(&store, "still", json!({"parent_session_id":"parent"})).await;
    store
        .put("action:kept", &json!({"session_id":"gone"}))
        .await
        .unwrap();
    delete_leaving_copy(&store, "gone", "request-1").await;
    delete_leaving_copy(&store, "agent", "agent-delete").await;
    delete_leaving_copy(&store, "guest", "storage-cleanup-delete-1").await;
    delete_leaving_copy(&store, "child", "cascade-1").await;
    delete_leaving_copy(&store, "parent", "request-2").await;
    delete_leaving_copy(&store, "unsure", "request-3").await;
    let mut marker = store.get("session:unsure").await.unwrap().unwrap();
    marker["uncertain_effects"] = json!([{"run_id":"r"}]);
    overwrite(&store, "session:unsure", &marker).await;
    // A record of the deleted chat that this clean-up does not name.
    store
        .put("session_usage:gone", &json!({"calls":1}))
        .await
        .unwrap();
    // Deleted today's way: nothing is left to clean up.
    chat(&store, "today", json!({})).await;
    delete(&store, "today", "request-4").await;

    let before = documents(&store).await;
    // The deletions may fall in different seconds; the latest decides for all.
    let mut last = 0;
    for sid in [
        "gone", "agent", "guest", "child", "parent", "unsure", "today",
    ] {
        last = last.max(deleted_at(&store, sid).await);
    }
    let due = last + 30 * DAY;
    // One second inside the time of the oldest: nothing is due.
    let inside = deleted_at(&store, "gone").await + 30 * DAY - 1;
    let early = store.count_deleted_leftovers(30, inside).await.unwrap();
    assert_eq!((early.deleted, early.due, early.not_due), (7, 0, 6));
    assert_eq!(
        store
            .erase_deleted_leftovers(erasing, inside)
            .await
            .unwrap(),
        0
    );
    let found = store.count_deleted_leftovers(30, due).await.unwrap();
    assert!(found.bytes > 0);
    assert_eq!(
        found,
        Leftovers {
            deleted: 7,
            due: 1,
            bytes: found.bytes,
            not_due: 0,
            unknown_effects: 1,
            parent_in_use: 1,
            with_parent: 1,
            not_by_owner: 2,
        }
    );
    // Switched off, nothing goes.
    let off = || DeletedCleanup {
        erase: false,
        ..erasing()
    };
    assert_eq!(store.erase_deleted_leftovers(off, due).await.unwrap(), 0);
    assert_eq!(documents(&store).await, before);

    assert_eq!(
        store.erase_deleted_leftovers(erasing, due).await.unwrap(),
        1
    );
    let after = documents(&store).await;
    let gone: Vec<&str> = before
        .iter()
        .filter(|row| !after.contains(row))
        .map(|(key, _)| key.as_str())
        .collect();
    assert_eq!(gone, ["session_main_notes:gone"]);
    assert_eq!(after.len() + 1, before.len());
    assert_eq!(
        store.erase_deleted_leftovers(erasing, due).await.unwrap(),
        0
    );

    // Erased or brought back, the chat stays deleted: a late write is refused and the same
    // delete request answers as before.
    let still_deleted = || async {
        deleted_at(&store, "gone").await;
        let late = json!({"id":"gone","title":"t","status":"active"});
        assert!(store.put("session:gone", &late).await.is_err());
        let again = SessionLifecycle {
            client_request_id: "request-1".into(),
            expected_revision: 1,
        };
        assert!(matches!(
            store.delete_session("gone", &again).await.unwrap(),
            SessionPatchOutcome::Saved(_)
        ));
    };
    still_deleted().await;
    // The record comes back byte for byte, once, also after a restart, and is due again.
    drop(store);
    let store = Store::open(root.path()).await.unwrap();
    assert_eq!(store.bring_back_deleted_leftovers().await.unwrap(), 1);
    assert_eq!(documents(&store).await, before);
    assert_eq!(store.bring_back_deleted_leftovers().await.unwrap(), 0);
    assert!(has_copy(&store, "gone").await);
    assert_eq!(store.count_deleted_leftovers(30, due).await.unwrap(), found);
}

/// The record itself decides, not the plain facts kept beside it: with facts that still say
/// "deleted long ago", a chat whose record is active stays whole.
#[tokio::test]
async fn a_chat_that_is_active_again_stays_whatever_the_stored_facts_say() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    chat(&store, "back", json!({})).await;
    delete_leaving_copy(&store, "back", "request-1").await;
    let due = deleted_at(&store, "back").await + 30 * DAY;
    assert_eq!(store.count_deleted_leftovers(30, due).await.unwrap().due, 1);
    overwrite(
        &store,
        "session:back",
        &json!({"id":"back","title":"t","status":"active"}),
    )
    .await;
    // Mark the old facts as read at the record's present counter.
    let forced = sqlx::query(
        "UPDATE session_index SET checked=(SELECT record FROM session_revisions
        WHERE session_revisions.session_id=session_index.session_id) WHERE status='deleted'",
    )
    .execute(&store.pool)
    .await
    .unwrap();
    assert_eq!(forced.rows_affected(), 1);
    let before = documents(&store).await;
    assert_eq!(store.count_deleted_leftovers(30, due).await.unwrap().due, 0);
    assert_eq!(
        store.erase_deleted_leftovers(erasing, due).await.unwrap(),
        0
    );
    assert_eq!(documents(&store).await, before);
}

/// An erase that fails half way leaves the chat's records, its copies and the day's count as
/// they were; the next pass takes it whole.
#[tokio::test]
async fn an_erase_stopped_half_way_leaves_nothing_half_done() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    chat(&store, "gone", json!({})).await;
    delete_leaving_copy(&store, "gone", "request-1").await;
    let due = deleted_at(&store, "gone").await + 30 * DAY;
    let before = documents(&store).await;
    sqlx::raw_sql(
        "CREATE TRIGGER stop_half_way BEFORE DELETE ON docs
        WHEN OLD.key='session_main_notes:gone' BEGIN SELECT RAISE(ABORT,'stopped'); END",
    )
    .execute(&store.pool)
    .await
    .unwrap();
    assert!(store.erase_deleted_leftovers(erasing, due).await.is_err());
    assert_eq!(documents(&store).await, before);
    let rows: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM deleted_chat_copies)+(SELECT COUNT(*) FROM deleted_chat_days)",
    )
    .fetch_one(&store.pool)
    .await
    .unwrap();
    assert_eq!(rows, 0);
    sqlx::raw_sql("DROP TRIGGER stop_half_way")
        .execute(&store.pool)
        .await
        .unwrap();
    assert_eq!(
        store.erase_deleted_leftovers(erasing, due).await.unwrap(),
        1
    );
    assert!(!has_copy(&store, "gone").await);
}

/// A copy written since the erase wins over the kept one.
#[tokio::test]
async fn bringing_back_never_replaces_a_newer_record() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    chat(&store, "gone", json!({})).await;
    delete_leaving_copy(&store, "gone", "request-1").await;
    let due = deleted_at(&store, "gone").await + 30 * DAY;
    assert_eq!(
        store.erase_deleted_leftovers(erasing, due).await.unwrap(),
        1
    );
    let newer = json!({"snapshot":"newer"});
    store.put("session_main_notes:gone", &newer).await.unwrap();
    assert_eq!(store.bring_back_deleted_leftovers().await.unwrap(), 0);
    let copy = store.get("session_main_notes:gone").await.unwrap();
    assert_eq!(copy, Some(newer));
}

/// The pass limit, the day limit and the switch each stop between two chats; copies run out.
#[tokio::test]
async fn limits_and_the_switch_stop_between_chats_and_copies_run_out() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    let chats = ["a", "b", "c", "d", "e"];
    for sid in chats {
        chat(&store, sid, json!({})).await;
        delete_leaving_copy(&store, sid, "request-1").await;
    }
    // The start of a day, so every pass below falls in the same one.
    let day = (deleted_at(&store, "e").await / DAY + 32) * DAY;
    let limited = || DeletedCleanup {
        erase_per_pass: 2,
        erase_per_day: 3,
        ..erasing()
    };
    assert_eq!(
        store.erase_deleted_leftovers(limited, day).await.unwrap(),
        2
    );
    assert_eq!(
        store
            .erase_deleted_leftovers(limited, day + 1)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        store
            .erase_deleted_leftovers(limited, day + 2)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        store
            .count_deleted_leftovers(30, day + 2)
            .await
            .unwrap()
            .due,
        2
    );
    // Read at the start and before the first chat, then switched off.
    let reads = std::sync::atomic::AtomicUsize::new(0);
    let switched = || DeletedCleanup {
        erase: reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 2,
        ..erasing()
    };
    assert_eq!(
        store
            .erase_deleted_leftovers(switched, day + DAY)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        store
            .count_deleted_leftovers(30, day + DAY)
            .await
            .unwrap()
            .due,
        1
    );
    // 15 days later only the chat erased in that pass still has copies.
    let later = day + 16 * DAY;
    assert_eq!(
        store.erase_deleted_leftovers(erasing, later).await.unwrap(),
        1
    );
    assert_eq!(store.bring_back_deleted_leftovers().await.unwrap(), 1);
}

/// #599: deleting a chat while old leftovers are counted and erased ends, and the account's
/// lock is free afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn deletions_and_the_clean_up_never_wait_for_each_other_for_ever() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    for index in 0..6 {
        chat(&store, &format!("old{index}"), json!({})).await;
        delete_leaving_copy(&store, &format!("old{index}"), "request-1").await;
        chat(&store, &format!("new{index}"), json!({})).await;
    }
    let due = deleted_at(&store, "old5").await + 30 * DAY;
    let cleaner = store.clone();
    // No pass limit may cut the old ones off.
    let all = || DeletedCleanup {
        erase_per_pass: 100,
        ..erasing()
    };
    tokio::time::timeout(Duration::from_secs(60), async {
        let clean = async {
            let counted = cleaner.count_deleted_leftovers(30, due).await.unwrap();
            assert!(counted.due >= 6);
            cleaner.erase_deleted_leftovers(all, due).await.unwrap()
        };
        let deletions = async {
            for index in 0..6 {
                delete(&store, &format!("new{index}"), "request-2").await;
            }
        };
        let (erased, ()) = tokio::join!(clean, deletions);
        assert_eq!(erased, 6);
        store
            .put("session:next", &json!({"id":"next","title":"t"}))
            .await
            .unwrap();
    })
    .await
    .expect("deleting and cleaning up both end");
    for index in 0..6 {
        assert!(!has_copy(&store, &format!("old{index}")).await);
    }
}

/// The background pass follows the account's settings file; without one, or with an invalid
/// value, it changes nothing.
#[tokio::test]
async fn without_valid_settings_the_pass_does_nothing() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    chat(&store, "gone", json!({})).await;
    delete_leaving_copy(&store, "gone", "request-1").await;
    let due = deleted_at(&store, "gone").await + 30 * DAY;
    let before = documents(&store).await;
    store.clean_deleted_chats_when_due(due).await.unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    let file = root.path().join("config/storage-settings.json");
    let on = r#"{"deleted_sessions":{"erase":true,"count":true}}"#;
    for invalid in [
        r#"{"deleted_sessions":{"erase":"true"}}"#,
        r#"{"deleted_sessions":{"erase":true,"retention_days":0}}"#,
        &on[..on.len() - 1],
    ] {
        std::fs::write(&file, invalid).unwrap();
        store.clean_deleted_chats_when_due(due).await.unwrap();
        assert_eq!(documents(&store).await, before, "{invalid}");
    }
    std::fs::write(&file, on).unwrap();
    store.clean_deleted_chats_when_due(due).await.unwrap();
    assert!(!has_copy(&store, "gone").await);
    // Bringing back wins over erasing.
    std::fs::write(
        &file,
        r#"{"deleted_sessions":{"erase":true,"bring_back":true}}"#,
    )
    .unwrap();
    store.clean_deleted_chats_when_due(due).await.unwrap();
    assert_eq!(documents(&store).await, before);
}

/// Within the interval an account is counted once; a count that failed is tried again on the
/// next pass.
#[tokio::test]
async fn an_account_is_counted_once_and_a_failed_count_is_tried_again() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/storage-settings.json"),
        r#"{"deleted_sessions":{"count":true}}"#,
    )
    .unwrap();
    chat(&store, "gone", json!({})).await;
    delete_leaving_copy(&store, "gone", "request-1").await;
    let due = deleted_at(&store, "gone").await + 30 * DAY;
    let marker: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='session:gone'")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    let write = |value: Vec<u8>| {
        sqlx::query("UPDATE docs SET value=? WHERE key='session:gone'")
            .bind(value)
            .execute(&store.pool)
    };
    write(b"unreadable".to_vec()).await.unwrap();
    assert!(store.clean_deleted_chats_when_due(due).await.is_err());
    write(marker).await.unwrap();
    let counted = store.clean_deleted_chats_when_due(due).await.unwrap();
    assert_eq!(counted.map(|found| found.due), Some(1));
    assert_eq!(store.clean_deleted_chats_when_due(due).await.unwrap(), None);
}

/// The clean-up worker visits an idle account, which the periodic scan skips, at its start and
/// once a day.
#[tokio::test]
async fn an_idle_account_is_visited_once_a_day() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    let guest = app.store.create_guest_account().await.unwrap();
    let id = guest["user_id"].as_str().unwrap().to_owned();
    // The scan returns an account once when it first sees it.
    app.store.scan_user_ids_now().await.unwrap();
    assert!(!app.store.scan_user_ids_now().await.unwrap().0.contains(&id));
    let engine = app.engine();
    let start = std::time::Instant::now();
    let mut visited = None;
    let mut visits = Vec::new();
    for hours in [0, 1, 23, 24, 25, 48] {
        let now = start + Duration::from_secs(hours * 3_600);
        let users = engine.cleanup_user_ids(&mut visited, now).await.unwrap();
        visits.push(users.contains(&id));
    }
    assert_eq!(visits, [true, false, false, true, false, true]);
}
