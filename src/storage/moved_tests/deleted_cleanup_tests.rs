//! Tests of `webagent_store_host::deleted_cleanup` that need the whole app's store.
use super::*;
use crate::store::session::{ChatSessionStoreExt, SessionLifecycle, SessionPatchOutcome};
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
    store
        .put(
            &format!("session_main_notes:{sid}"),
            &json!({"snapshot":"n"}),
        )
        .await
        .unwrap();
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

/// Only chats their owner deleted, past the retention time to the second, are due, and exactly
/// the three named records go. Counting changes nothing and finds what erasing then takes.
#[tokio::test]
async fn only_owner_deleted_chats_past_the_retention_lose_three_records() {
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
    delete(&store, "gone", "request-1").await;
    delete(&store, "agent", "agent-delete").await;
    delete(&store, "guest", "storage-cleanup-delete-1").await;
    delete(&store, "child", "cascade-1").await;
    delete(&store, "parent", "request-2").await;
    delete(&store, "unsure", "request-3").await;
    let mut marker = store.get("session:unsure").await.unwrap().unwrap();
    marker["uncertain_effects"] = json!([{"run_id":"r"}]);
    overwrite(&store, "session:unsure", &marker).await;
    // A record of the deleted chat that this clean-up does not name.
    store
        .put("session_usage:gone", &json!({"calls":1}))
        .await
        .unwrap();

    let before = documents(&store).await;
    // The deletions may fall in different seconds; the latest decides for all.
    let mut last = 0;
    for sid in ["gone", "agent", "guest", "child", "parent", "unsure"] {
        last = last.max(deleted_at(&store, sid).await);
    }
    let due = last + 30 * DAY;
    // One second inside the time of the oldest: nothing is due.
    let inside = deleted_at(&store, "gone").await + 30 * DAY - 1;
    let early = store.count_deleted_leftovers(30, inside).await.unwrap();
    assert_eq!((early.deleted, early.due, early.not_due), (6, 0, 6));
    assert_eq!(
        store
            .erase_deleted_leftovers(erasing, inside)
            .await
            .unwrap(),
        0
    );
    let found = store.count_deleted_leftovers(30, due).await.unwrap();
    assert!(found.bytes > 0 && found.other_bytes > 0);
    assert_eq!(
        found,
        Leftovers {
            deleted: 6,
            due: 1,
            receipts: 1,
            notes: 1,
            bytes: found.bytes,
            not_due: 0,
            unknown_effects: 1,
            parent_in_use: 1,
            with_parent: 1,
            not_by_owner: 2,
            other: 1,
            other_bytes: found.other_bytes,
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
    assert_eq!(
        gone,
        [
            "receipt:session:delete:gone:request-1",
            "session:gone",
            "session_main_notes:gone"
        ]
    );
    assert_eq!(after.len() + 3, before.len());
    assert_eq!(
        store.erase_deleted_leftovers(erasing, due).await.unwrap(),
        0
    );

    // The copies come back byte for byte, once.
    assert_eq!(store.bring_back_deleted_leftovers().await.unwrap(), 3);
    assert_eq!(documents(&store).await, before);
    assert_eq!(store.bring_back_deleted_leftovers().await.unwrap(), 0);
}

/// The record itself decides, not the plain facts kept beside it: with facts that still say
/// "deleted long ago", a chat whose record is active stays whole.
#[tokio::test]
async fn a_chat_that_is_active_again_stays_whatever_the_stored_facts_say() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    chat(&store, "back", json!({})).await;
    delete(&store, "back", "request-1").await;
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
    delete(&store, "gone", "request-1").await;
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
    assert!(store.get("session:gone").await.unwrap().is_none());
}

/// The pass limit, the day limit and the switch each stop between two chats; copies run out.
#[tokio::test]
async fn limits_and_the_switch_stop_between_chats_and_copies_run_out() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    let chats = ["a", "b", "c", "d", "e"];
    for sid in chats {
        chat(&store, sid, json!({})).await;
        delete(&store, sid, "request-1").await;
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
    assert_eq!(store.bring_back_deleted_leftovers().await.unwrap(), 3);
}

/// #599: deleting a chat while old leftovers are counted and erased ends, and the account's
/// lock is free afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn deletions_and_the_clean_up_never_wait_for_each_other_for_ever() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    for index in 0..6 {
        chat(&store, &format!("old{index}"), json!({})).await;
        delete(&store, &format!("old{index}"), "request-1").await;
        chat(&store, &format!("new{index}"), json!({})).await;
    }
    let due = deleted_at(&store, "old5").await + 30 * DAY;
    let cleaner = store.clone();
    // Chats deleted meanwhile may count as due too, so no pass limit may cut the old ones off.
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
        assert!(erased >= 6);
        store
            .put("session:next", &json!({"id":"next","title":"t"}))
            .await
            .unwrap();
    })
    .await
    .expect("deleting and cleaning up both end");
    for index in 0..6 {
        assert!(store
            .get(&format!("session:old{index}"))
            .await
            .unwrap()
            .is_none());
    }
}

/// The background pass follows the account's settings file; without one, or with an invalid
/// value, it changes nothing.
#[tokio::test]
async fn without_valid_settings_the_pass_does_nothing() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    chat(&store, "gone", json!({})).await;
    delete(&store, "gone", "request-1").await;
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
    assert!(store.get("session:gone").await.unwrap().is_none());
    // Bringing back wins over erasing.
    std::fs::write(
        &file,
        r#"{"deleted_sessions":{"erase":true,"bring_back":true}}"#,
    )
    .unwrap();
    store.clean_deleted_chats_when_due(due).await.unwrap();
    assert_eq!(documents(&store).await, before);
}
