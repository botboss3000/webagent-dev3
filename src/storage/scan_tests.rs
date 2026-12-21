//! Tests of `webagent_storage_host::scan` that open the whole app's `Store`.
use super::*;
use std::collections::HashSet;
use std::time::{Duration, Instant, SystemTime};
use webagent_engine::due;
use webagent_storage_host::scan::{
    decide, moved, next_recheck, offset, record_pending, unix_now, with_deadlines, Decision, Idle,
    Need, WalMark, BUSY, IDLE, RECHECK, WINDOW, WRITTEN_WINDOW,
};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn idle(mark: WalMark, recheck_at: Instant) -> Idle {
        Idle {
            mark,
            db: None,
            kinds: 0,
            recheck_at,
            written_until: None,
        }
    }

    #[test]
    fn idle_account_is_skipped_until_written_or_revisited() {
        let now = Instant::now();
        let quiet = |_: &WalMark| false;
        assert!(matches!(
            decide(None, quiet, now),
            Decision::Evaluate {
                visit: true,
                written: false
            }
        ));
        let recheck = Duration::from_secs(RECHECK);
        let mut entry = idle(None, now + recheck);
        assert!(matches!(
            decide(Some(&mut entry), quiet, now),
            Decision::Skip
        ));
        assert!(matches!(
            decide(Some(&mut entry), |_: &WalMark| true, now),
            Decision::Evaluate {
                visit: true,
                written: true
            }
        ));
        // A write that left no work keeps the account visible for its window.
        entry.written_until = Some(now + WINDOW);
        assert!(matches!(
            decide(Some(&mut entry), quiet, now),
            Decision::Visit
        ));
        entry.written_until = None;
        // At its recheck the account is evaluated, and visited only if that finds work.
        assert!(matches!(
            decide(Some(&mut entry), quiet, now + recheck),
            Decision::Evaluate {
                visit: false,
                written: false
            }
        ));
    }

    #[test]
    fn a_checkpoint_is_not_a_write() {
        let t = SystemTime::now();
        assert!(!moved(&Some((10, t)), &None));
        assert!(!moved(&Some((10, t)), &Some((10, t))));
        assert!(moved(&Some((10, t)), &Some((20, t))));
        assert!(moved(&None, &Some((10, t))));
        assert!(moved(
            &Some((10, t)),
            &Some((10, t + Duration::from_millis(4)))
        ));
    }

    async fn rest(store: &Store, id: &str) {
        store.scan_user_ids().await.unwrap();
        tokio::time::sleep(WRITTEN_WINDOW + Duration::from_millis(50)).await;
        store.scan_user_ids().await.unwrap();
        assert!(!store
            .scan_user_ids()
            .await
            .unwrap()
            .contains(&id.to_owned()));
    }

    #[tokio::test]
    async fn idle_account_stays_closed_until_it_has_work() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let guest = store.create_guest_account().await.unwrap();
        let id = guest["user_id"].as_str().unwrap().to_owned();
        // First sight runs the real pending-work query against a new account database.
        assert!(store.scan_user_ids().await.unwrap().contains(&id));
        rest(&store, &id).await;
        let user = store.for_user(&id).await.unwrap();
        user.put("session_naming:s1", &json!({"session_id":"s1"}))
            .await
            .unwrap();
        // Written and busy: visited on every scan while the work remains.
        for _ in 0..3 {
            assert!(store.scan_user_ids().await.unwrap().contains(&id));
            tokio::time::sleep(WRITTEN_WINDOW).await;
        }
        user.delete("session_naming:s1").await.unwrap();
        // A finished background task record is not work: once its write is seen, it rests.
        user.put("background_task:t1", &json!({"status":"completed"}))
            .await
            .unwrap();
        assert!(store.scan_user_ids().await.unwrap().contains(&id));
        rest(&store, &id).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        let changed = store.changed_user_ids("test_scan").await.unwrap();
        assert!(changed.iter().any(|(user, _)| *user == id));
        StorageStore::mark_seen("test_scan", changed).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(store
            .changed_user_ids("test_scan")
            .await
            .unwrap()
            .is_empty());
        user.put("background_task:t2", &json!({"status":"queued"}))
            .await
            .unwrap();
        assert!(store
            .changed_user_ids("test_scan")
            .await
            .unwrap()
            .iter()
            .any(|(u, _)| *u == id));
    }

    async fn index_run(user: &Store, id: &str, status: &str) {
        sqlx::query("INSERT INTO run_index(id,session_id,status,updated_at) VALUES(?,'s',?,1) ON CONFLICT(id) DO UPDATE SET status=excluded.status")
            .bind(id)
            .bind(status)
            .execute(&user.pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn only_current_work_and_passed_deadlines_bring_an_account_back() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let guest = store.create_guest_account().await.unwrap();
        let id = guest["user_id"].as_str().unwrap().to_owned();
        let user = store.for_user(&id).await.unwrap();
        // Stopped, paused and stored recovery runs are nothing to do.
        for (run, status) in [("a", "stopped"), ("b", "paused"), ("c", "recovery")] {
            index_run(&user, run, status).await;
        }
        assert!(store.scan_user_ids().await.unwrap().contains(&id));
        rest(&store, &id).await;
        // A queued run is work now.
        index_run(&user, "d", "queued").await;
        for _ in 0..2 {
            assert!(store.scan_user_ids().await.unwrap().contains(&id));
            tokio::time::sleep(WRITTEN_WINDOW).await;
        }
        // Waiting for approval: work until the scheduler stores its expiry ...
        index_run(&user, "d", "waiting_approval").await;
        for _ in 0..2 {
            assert!(store.scan_user_ids().await.unwrap().contains(&id));
            tokio::time::sleep(WRITTEN_WINDOW).await;
        }
        let later = unix_now() + 3600;
        due::set(&store.app_pool, &id, due::APPROVAL, Some(later))
            .await
            .unwrap();
        index_run(&user, "d", "parked").await;
        rest(&store, &id).await;
        // ... and visited again the moment that deadline has passed.
        due::set(&store.app_pool, &id, due::APPROVAL, Some(unix_now()))
            .await
            .unwrap();
        assert!(store.scan_user_ids().await.unwrap().contains(&id));
        due::set(&store.app_pool, &id, due::APPROVAL, None)
            .await
            .unwrap();
        index_run(&user, "d", "completed").await;
        rest(&store, &id).await;
        // A live automation schedule waits for the automation service's stored next tick.
        let schedule = json!({"pending":[],"state":{"definitions":{"a":{"status":"active"}}}});
        user.put("module_state:automation", &schedule)
            .await
            .unwrap();
        for _ in 0..2 {
            assert!(store.scan_user_ids().await.unwrap().contains(&id));
            tokio::time::sleep(WRITTEN_WINDOW).await;
        }
        due::set(&store.app_pool, &id, due::AUTOMATION, Some(later))
            .await
            .unwrap();
        user.put("module_state:automation", &schedule)
            .await
            .unwrap();
        rest(&store, &id).await;
    }

    #[test]
    fn finished_records_do_not_keep_an_account_busy() {
        assert_eq!(
            record_pending("manager_review:r", &json!({"status":"acceptable"})),
            Need::Nothing
        );
        assert_eq!(
            record_pending("manager_review:r", &json!({"status":"reviewing"})),
            Need::Now
        );
        let done = json!({"entries":[{"status":"delivered"},{"review_status":"cancelled"}]});
        assert_eq!(record_pending("followup_queue:s", &done), Need::Nothing);
        assert_eq!(
            record_pending(
                "followup_queue:s",
                &json!({"entries":[{"status":"queued"}]})
            ),
            Need::Now
        );
        let quiet = json!({"pending":[],"admission_results":{},"state":{
            "definitions":{"a":{"status":"paused"}},"occurrences":{"o":{"status":"completed"}}}});
        assert_eq!(
            record_pending("module_state:automation", &quiet),
            Need::Nothing
        );
        let scheduled = json!({"pending":[],"state":{"definitions":{"a":{"status":"active"}}}});
        assert_eq!(
            record_pending("module_state:automation", &scheduled),
            Need::Schedule
        );
        assert_eq!(
            record_pending("module_state:outbound_notifications", &scheduled),
            Need::Now
        );
        assert_eq!(
            record_pending("module_state:x", &json!({"pending":[{"id":1}]})),
            Need::Now
        );
        let running = json!({"state":{"definitions":{"a":{"status":"active"}},
            "occurrences":{"o":{"status":"queued"}}}});
        assert_eq!(
            record_pending("module_state:automation", &running),
            Need::Now
        );
    }

    #[test]
    fn rechecks_are_spread_over_the_interval() {
        assert!(offset("guest_a") < RECHECK);
        assert_ne!(offset("guest_a"), offset("guest_b"));
        let now = Instant::now();
        for unix in [0, 1, 599, 600, 1_795_000_000] {
            let next = next_recheck("guest_a", now, unix);
            assert!(next > now && next <= now + Duration::from_secs(RECHECK));
            // The account's point comes round at the same place in every interval.
            let at = unix + (next - now).as_secs();
            assert_eq!((at + offset("guest_a")) % RECHECK, 0);
        }
        // 400 accounts land in many different seconds of the interval.
        let seconds: HashSet<u64> = (0..400).map(|i| offset(&format!("guest_{i}"))).collect();
        assert!(seconds.len() > 200);
    }

    #[test]
    fn passed_deadlines_join_a_shared_result() {
        let users = vec!["a".to_owned()];
        let deadlines = vec![
            ("b".to_owned(), 10),
            ("c".to_owned(), 20),
            ("a".to_owned(), 5),
        ];
        assert_eq!(with_deadlines(&users, &deadlines, 15), vec!["a", "b"]);
    }

    #[tokio::test]
    async fn the_account_list_is_read_again_only_when_an_account_is_added() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let before = store.account_ids().await.unwrap();
        assert_eq!(store.account_ids().await.unwrap(), before);
        let guest = store.create_guest_account().await.unwrap();
        let id = guest["user_id"].as_str().unwrap().to_owned();
        assert!(store.account_ids().await.unwrap().contains(&id));
    }

    /// Let go of the account's database (as the connected-account bound or the idle timeout
    /// does) and bring its recheck round now.
    async fn close_and_recheck(store: &Store, id: &str) {
        drop(store.user_states.write().await.remove(id));
        tokio::time::sleep(Duration::from_millis(200)).await;
        if let Some(entry) = IDLE.lock().unwrap().get_mut(id) {
            entry.recheck_at = Instant::now();
        }
    }

    #[tokio::test]
    async fn an_unchanged_idle_account_is_rechecked_without_opening_it() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let guest = store.create_guest_account().await.unwrap();
        let id = guest["user_id"].as_str().unwrap().to_owned();
        assert!(store.scan_user_ids_now().await.unwrap().0.contains(&id));
        assert!(!store.scan_user_ids_now().await.unwrap().0.contains(&id));
        // The first close may checkpoint the account's set-up into its file, which counts as
        // a change; after that an unchanged account is answered without opening it.
        close_and_recheck(&store, &id).await;
        assert!(!store.scan_user_ids_now().await.unwrap().0.contains(&id));
        close_and_recheck(&store, &id).await;
        assert!(!store.scan_user_ids_now().await.unwrap().0.contains(&id));
        assert!(
            !store.user_states.read().await.contains_key(&id),
            "an unchanged idle account is not opened for its recheck"
        );
        // Work written meanwhile is found at once (the log moved) ...
        let user = store.for_user(&id).await.unwrap();
        user.put("session_naming:s1", &json!({"session_id":"s1"}))
            .await
            .unwrap();
        assert!(store.scan_user_ids_now().await.unwrap().0.contains(&id));
        // ... and a busy account stays visited without being evaluated again.
        assert!(BUSY.lock().unwrap().contains_key(&id));
        assert!(store.scan_user_ids_now().await.unwrap().0.contains(&id));
        user.delete("session_naming:s1").await.unwrap();
        assert!(store.scan_user_ids_now().await.unwrap().0.contains(&id));
        tokio::time::sleep(WRITTEN_WINDOW + Duration::from_millis(50)).await;
        assert!(!store.scan_user_ids_now().await.unwrap().0.contains(&id));
        assert!(!BUSY.lock().unwrap().contains_key(&id));
    }

    #[tokio::test]
    async fn a_write_checkpointed_before_the_scan_is_found_at_the_recheck() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let guest = store.create_guest_account().await.unwrap();
        let id = guest["user_id"].as_str().unwrap().to_owned();
        store.scan_user_ids_now().await.unwrap();
        close_and_recheck(&store, &id).await;
        store.scan_user_ids_now().await.unwrap();
        // Work written and checkpointed into the file between two scans (its log is gone, so
        // the per-scan log check cannot see it) and no hint: the recheck sees the file change.
        let user = store.for_user(&id).await.unwrap();
        user.put("session_naming:s1", &json!({"session_id":"s1"}))
            .await
            .unwrap();
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&user.pool)
            .await
            .unwrap();
        drop(user);
        if let Some(entry) = IDLE.lock().unwrap().get_mut(&id) {
            entry.recheck_at = Instant::now() + Duration::from_secs(RECHECK);
        }
        assert!(!store.scan_user_ids_now().await.unwrap().0.contains(&id));
        close_and_recheck(&store, &id).await;
        assert!(store.scan_user_ids_now().await.unwrap().0.contains(&id));
    }

    #[tokio::test]
    async fn shared_scan_sees_new_work_after_a_wake_hint() {
        let share = Duration::from_secs(60);
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let guest = store.create_guest_account().await.unwrap();
        let id = guest["user_id"].as_str().unwrap().to_owned();
        assert!(store.shared_scan(share).await.unwrap().contains(&id));
        store.scan_user_ids_now().await.unwrap();
        assert!(!store.scan_user_ids_now().await.unwrap().0.contains(&id));
        // A shared result taken while the account rests (taken afresh: the first one above is
        // still shared, and only another test's scan used to replace it).
        assert!(!store
            .shared_scan(Duration::ZERO)
            .await
            .unwrap()
            .contains(&id));
        assert!(!store.shared_scan(share).await.unwrap().contains(&id));
        let user = store.for_user(&id).await.unwrap();
        user.put("session_naming:s1", &json!({"session_id":"s1"}))
            .await
            .unwrap();
        // Writers of new work send a hint, which makes the shared result stale at once.
        webagent_engine::wake::notify(root.path()).await;
        assert!(store.shared_scan(share).await.unwrap().contains(&id));
    }
}
