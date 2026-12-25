//! Tests of `webagent_chat_host_storage::task_list` that open the whole app's `Store`.
use super::*;
use webagent_chat_host_storage::task_list::TaskGate;
use webagent_chat_host_storage::TaskListStore;

#[cfg(test)]
mod tests {
    use super::*;

    /// A same-step write that opens a section and cites no new request: while it has not run,
    /// the gate waits rather than file on an older section (session b380d1b6); once it has
    /// run, the next call files the request on its section. A write replayed after it ran
    /// (session ca1ed93c) never makes the gate file on a section the stored list lacks.
    #[tokio::test]
    async fn the_gate_waits_for_a_section_its_step_is_opening() {
        let (_root, app) = crate::runtime_tests::fixture_uninitialized().await;
        let store = &app.store;
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active","created_at":1}),
            )
            .await
            .unwrap();
        store
            .put(
                "run:r",
                &json!({"id":"r","session_id":"s","agent_id":"shared_default",
                    "status":"running","generation":"g","lease_epoch":0,
                    "pending":{"id":"call-2","state":"requested"}}),
            )
            .await
            .unwrap();
        let record = |message: &'static str, text: &'static str| async move {
            let mut tx = store.pool.begin().await.unwrap();
            store
                .record_task_request(&mut tx, "s", message, text)
                .await
                .unwrap();
            tx.commit().await.unwrap();
        };
        record("user:a", "Fix the chat panel").await;
        let TaskGate::Filed(_) = store
            .task_list_gate("s", "r", "call-1", "g", &[], true)
            .await
            .unwrap()
        else {
            panic!("the first request is filed on a new section");
        };
        record("user:b", "Yes proceed").await;
        let arguments = json!({"section":{"title":"Resume without redraw","origin":"user",
            "requests":[]},"steps":[{"label":"Read the client","status":"in_progress"}]});
        // The write has not run: nothing is filed on the older section s1.
        assert!(matches!(
            store
                .task_list_gate(
                    "s",
                    "r",
                    "call-2",
                    "g",
                    std::slice::from_ref(&arguments),
                    true
                )
                .await
                .unwrap(),
            TaskGate::Pass
        ));
        let document = store.task_list_current("s").await.unwrap().unwrap();
        assert_eq!(document["list"]["sections"][0]["requests"], json!(["u1"]));
        // The write runs and opens s2.
        let list: webagent_chat::task_list::List =
            serde_json::from_value(document["list"].clone()).unwrap();
        let (saved, changes) = webagent_chat::task_list::apply(
            &list,
            serde_json::from_value(arguments.clone()).unwrap(),
            2,
        )
        .unwrap();
        let marks = webagent_chat::task_list::marks(&list, &saved);
        store
            .task_list_user_write(
                "s",
                "agent-write",
                list.revision,
                &json!(saved),
                &json!(changes),
                &marks,
            )
            .await
            .unwrap();
        // Replayed after it ran, the write would open a second copy: still nothing is filed.
        assert!(matches!(
            store
                .task_list_gate("s", "r", "call-3", "g", &[arguments], true)
                .await
                .unwrap(),
            TaskGate::Pass
        ));
        // The next call files the request on the section the write opened.
        assert!(matches!(
            store
                .task_list_gate("s", "r", "call-4", "g", &[], true)
                .await
                .unwrap(),
            TaskGate::Filed(_)
        ));
        let document = store.task_list_current("s").await.unwrap().unwrap();
        let sections = document["list"]["sections"].as_array().unwrap();
        assert_eq!(sections.len(), 2, "{sections:?}");
        assert_eq!(sections[0]["requests"], json!(["u1"]));
        assert_eq!(sections[1]["requests"], json!(["u2"]));
    }

    /// A list over its size limit gives up closed sections, never open ones; with nothing to
    /// file, the gate answers while another writer holds the account's write lock; a filing that
    /// cannot be saved lets the call run.
    #[tokio::test]
    async fn a_full_list_never_stops_a_tool_call() {
        let (_root, app) = crate::runtime_tests::fixture_uninitialized().await;
        let store = &app.store;
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active","created_at":1}),
            )
            .await
            .unwrap();
        store
            .put(
                "run:r",
                &json!({"id":"r","session_id":"s","agent_id":"shared_default",
                    "status":"running","generation":"g","lease_epoch":0,
                    "pending":{"id":"call-1","state":"requested"}}),
            )
            .await
            .unwrap();
        // Digests do not compress, so each section adds about 2 KiB.
        let noise = |seed: usize| -> String {
            (0..30)
                .map(|n| webagent_configuration::digest(&json!([seed, n])))
                .collect()
        };
        let section = |n: usize, status: &str| {
            json!({"id":format!("s{n}"),"title":format!("Work {n}"),"origin":"user",
                "status":status,"notes":noise(n),"summary":noise(1000 + n),"steps":[],
                "next_step":0})
        };
        let list = |revision: u64, sections: Vec<Value>| json!({"revision":revision,"next_section":sections.len(),"sections":sections});
        let mut sections: Vec<Value> = (1..=60).map(|n| section(n, "done")).collect();
        sections[0]["status"] = json!("open");
        let written = store
            .task_list_user_write(
                "s",
                "w1",
                0,
                &list(1, sections),
                &json!(["seed"]),
                &json!({}),
            )
            .await
            .unwrap();
        assert_eq!(
            written["changes"][1],
            "s2 left the list (oldest closed section)"
        );
        let saved = store.task_list_current("s").await.unwrap().unwrap();
        let kept = saved["list"]["sections"].as_array().unwrap();
        assert!(kept.len() < 60);
        assert_eq!(kept[0]["id"], "s1");
        assert_eq!(kept.last().unwrap()["id"], "s60");

        // Nothing to file: no write lock is needed.
        let lock = store.pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        assert!(matches!(
            store
                .task_list_gate("s", "r", "call-1", "g", &[], true)
                .await
                .unwrap(),
            TaskGate::Pass
        ));
        drop(lock);

        // All open and too large: the next filing cannot be saved, and the call still runs.
        let open: Vec<Value> = (1..=60).map(|n| section(n, "open")).collect();
        assert!(store
            .task_list_user_write("s", "w2", 1, &list(2, open), &json!(["seed"]), &json!({}))
            .await
            .is_err());
        store
            .put("base_tasks:s", &{
                let mut document = saved.clone();
                document["list"] =
                    list(1, (1..=60).map(|n| section(n, "open")).collect::<Vec<_>>());
                document
            })
            .await
            .unwrap();
        let mut tx = store.pool.begin().await.unwrap();
        store
            .record_task_request(&mut tx, "s", "user:a", "Fix the chat panel")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert!(matches!(
            store
                .task_list_gate("s", "r", "call-1", "g", &[], true)
                .await
                .unwrap(),
            TaskGate::Pass
        ));
        let after = store.task_list_current("s").await.unwrap().unwrap();
        assert_eq!(after["revision"], 1);
    }

    /// Another writer holding the account's write lock past the wait never stops a call with an
    /// unfiled request: a later call files it. A run that lost its authority is still refused.
    #[tokio::test]
    async fn a_held_write_lock_never_stops_a_tool_call() {
        let (_root, app) = crate::runtime_tests::fixture_uninitialized().await;
        let store = &app.store;
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active","created_at":1}),
            )
            .await
            .unwrap();
        store
            .put(
                "run:r",
                &json!({"id":"r","session_id":"s","agent_id":"shared_default",
                    "status":"running","generation":"g","lease_epoch":0,
                    "pending":{"id":"call-1","state":"requested"}}),
            )
            .await
            .unwrap();
        let mut tx = store.pool.begin().await.unwrap();
        store
            .record_task_request(&mut tx, "s", "user:a", "Fix the chat panel")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let gate = |call: &'static str, generation: &'static str| {
            store.task_list_gate("s", "r", call, generation, &[], true)
        };
        let lock = store.pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        assert!(matches!(gate("call-1", "g").await.unwrap(), TaskGate::Pass));
        lock.rollback().await.unwrap();
        assert!(store.task_list_current("s").await.unwrap().is_none());
        assert!(gate("call-1", "stale").await.is_err());
        assert!(matches!(
            gate("call-2", "g").await.unwrap(),
            TaskGate::Filed(1)
        ));
    }

    /// Requests get labels with their messages; the gate files them once (a retried call
    /// replays), never refuses, and delivers its filing to the agent once; the turn end sets
    /// aside what is still unfiled without telling the agent; a citation must name a counted
    /// request.
    #[tokio::test]
    async fn the_gate_files_requests_and_the_turn_end_settles_the_rest() {
        let (_root, app) = crate::runtime_tests::fixture_uninitialized().await;
        let store = &app.store;
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active","created_at":1}),
            )
            .await
            .unwrap();
        store
            .put(
                "run:r",
                &json!({"id":"r","session_id":"s","agent_id":"shared_default",
                    "status":"running","generation":"g","lease_epoch":0,
                    "pending":{"id":"call-1","state":"requested"}}),
            )
            .await
            .unwrap();
        let record = |message: &'static str, text: &'static str| async move {
            let mut tx = store.pool.begin().await.unwrap();
            store
                .record_task_request(&mut tx, "s", message, text)
                .await
                .unwrap();
            tx.commit().await.unwrap();
        };
        record("user:a", "Fix the login redirect").await;
        record("user:a", "Fix the login redirect").await;
        assert_eq!(store.task_requests("s").await.unwrap().items.len(), 1);
        // A model call before the gate fixes the snapshot at revision 0, as in a session;
        // unfiled requests add no guidance line.
        let (_, lines, _) = store.task_list_context("s", "basis").await.unwrap();
        assert!(lines.is_empty(), "{lines:?}");

        let TaskGate::Filed(revision) = store
            .task_list_gate("s", "r", "call-1", "g", &[], false)
            .await
            .unwrap()
        else {
            panic!("an unfiled request is filed");
        };
        assert_eq!(revision, 1);
        assert!(matches!(
            store
                .task_list_gate("s", "r", "call-1", "g", &[], false)
                .await
                .unwrap(),
            TaskGate::Filed(1)
        ));
        assert!(matches!(
            store
                .task_list_gate("s", "r", "call-2", "g", &[], false)
                .await
                .unwrap(),
            TaskGate::Pass
        ));
        let (_, _, updates) = store.task_list_context("s", "basis").await.unwrap();
        assert_eq!(updates.len(), 1);
        assert!(updates[0].1.contains("filed"), "{}", updates[0].1);

        // A follow-up is filed on the open section, never refused.
        record("user:b", "Also check mobile").await;
        assert!(matches!(
            store
                .task_list_gate("s", "r", "call-3", "g", &[], false)
                .await
                .unwrap(),
            TaskGate::Filed(2)
        ));
        let document = store.task_list_current("s").await.unwrap().unwrap();
        assert_eq!(
            document["list"]["sections"][0]["requests"],
            json!(["u1", "u2"])
        );

        // A thanks answered without tools is set aside at the turn end, silently.
        record("user:c", "Thanks").await;
        store.task_list_settle("s", "r", None).await.unwrap();
        store.task_list_settle("s", "r", None).await.unwrap();
        let document = store.task_list_current("s").await.unwrap().unwrap();
        assert_eq!(document["revision"], 3);
        assert_eq!(document["list"]["set_aside"][0]["request"], "u3");
        let (_, _, updates) = store.task_list_context("s", "basis").await.unwrap();
        assert_eq!(updates.len(), 1, "{updates:?}");

        // Citing a request that was never counted is refused at commit.
        let list: webagent_chat::task_list::List =
            serde_json::from_value(document["list"].clone()).unwrap();
        let write = |labels: serde_json::Value| -> webagent_chat::task_list::Write {
            serde_json::from_value(json!({"section":{"id":"s1","requests":labels}})).unwrap()
        };
        let (bad, changes) =
            webagent_chat::task_list::apply(&list, write(json!(["u9"])), 2).unwrap();
        let marks = webagent_chat::task_list::marks(&list, &bad);
        assert!(store
            .task_list_user_write("s", "bad-cite", 3, &json!(bad), &json!(changes), &marks)
            .await
            .is_err());
        let (good, changes) =
            webagent_chat::task_list::apply(&list, write(json!(["u3"])), 2).unwrap();
        let marks = webagent_chat::task_list::marks(&list, &good);
        store
            .task_list_user_write("s", "good-cite", 3, &json!(good), &json!(changes), &marks)
            .await
            .unwrap();
        assert!(matches!(
            store
                .task_list_gate("s", "r", "call-4", "g", &[], false)
                .await
                .unwrap(),
            TaskGate::Pass
        ));
    }

    /// A list write in the same model step counts as made, so the change in that step
    /// passes without the gate filing for it; a write naming an unknown request
    /// or refused by the rules counts as not made.
    #[tokio::test]
    async fn the_gate_counts_the_steps_own_list_write() {
        let (_root, app) = crate::runtime_tests::fixture_uninitialized().await;
        let store = &app.store;
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active","created_at":1}),
            )
            .await
            .unwrap();
        store
            .put(
                "run:r",
                &json!({"id":"r","session_id":"s","agent_id":"shared_default",
                    "status":"running","generation":"g","lease_epoch":0}),
            )
            .await
            .unwrap();
        let mut tx = store.pool.begin().await.unwrap();
        store
            .record_task_request(&mut tx, "s", "user:a", "Fix the login redirect")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let filing = json!({"expected_revision":0,"section":{"title":"Fix login","requests":["u1"]},
            "steps":[{"label":"Patch the cookie path","status":"in_progress"}]});
        assert!(matches!(
            store
                .task_list_gate("s", "r", "call-1", "g", &[filing], false)
                .await
                .unwrap(),
            TaskGate::Pass
        ));
        assert!(store.task_list_current("s").await.unwrap().is_none());
        let unknown = json!({"expected_revision":0,"section":{"title":"Fix login","requests":["u9"]},
            "steps":[{"label":"Patch the cookie path","status":"in_progress"}]});
        assert!(matches!(
            store
                .task_list_gate(
                    "s",
                    "r",
                    "call-2",
                    "g",
                    &[unknown, json!({"bad":true})],
                    false
                )
                .await
                .unwrap(),
            TaskGate::Filed(1)
        ));
    }

    #[tokio::test]
    async fn writes_are_revision_fenced_replayed_and_kept_per_revision() {
        let (_root, app) = crate::runtime_tests::fixture_uninitialized().await;
        let store = &app.store;
        for sid in ["owned", "foreign"] {
            store
                .put(
                    &format!("session:{sid}"),
                    &json!({"id":sid,"agent_id":"shared_default","status":"active",
                        "created_at":1}),
                )
                .await
                .unwrap();
        }
        store
            .put(
                "run:r",
                &json!({"id":"r","session_id":"owned","agent_id":"shared_default",
                    "status":"running","generation":"g","lease_epoch":0,
                    "pending":{"id":"call-1","state":"executing"}}),
            )
            .await
            .unwrap();
        let list = |revision: u64| json!({"revision":revision,"sections":[],"next_section":0});
        let changes = json!(["s1 added: Work"]);
        let first = store
            .task_list_write(
                "owned",
                "r",
                "call-1",
                "g",
                "tasks",
                0,
                &list(1),
                &changes,
                &json!({}),
            )
            .await
            .unwrap();
        assert_eq!(first["revision"], 1);
        // A retry of the same call replays its result; different input under it is refused.
        let replay = store
            .task_list_write(
                "owned",
                "r",
                "call-1",
                "g",
                "tasks",
                0,
                &list(1),
                &changes,
                &json!({}),
            )
            .await
            .unwrap();
        assert_eq!(replay, first);
        assert!(store
            .task_list_write(
                "owned",
                "r",
                "call-1",
                "g",
                "tasks",
                0,
                &list(1),
                &json!([]),
                &json!({})
            )
            .await
            .is_err());
        // Another call must build on the stored revision.
        store
            .put(
                "run:r",
                &json!({"id":"r","session_id":"owned","agent_id":"shared_default",
                    "status":"running","generation":"g","lease_epoch":0,
                    "pending":{"id":"call-2","state":"executing"}}),
            )
            .await
            .unwrap();
        let stale = store
            .task_list_write(
                "owned",
                "r",
                "call-2",
                "g",
                "tasks",
                0,
                &list(1),
                &changes,
                &json!({}),
            )
            .await
            .unwrap_err();
        assert!(stale.to_string().contains("now revision 1"), "{stale}");
        store
            .task_list_write(
                "owned",
                "r",
                "call-2",
                "g",
                "tasks",
                1,
                &list(2),
                &changes,
                &json!({}),
            )
            .await
            .unwrap();
        let current = store.task_list("owned", "r", None).await.unwrap().unwrap();
        assert_eq!(
            (current["revision"].clone(), current["session_id"].clone()),
            (json!(2), json!("owned"))
        );
        let old = store
            .task_list("owned", "r", Some(1))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(old["revision"], 1);
        assert!(store
            .task_list("owned", "r", Some(7))
            .await
            .unwrap()
            .is_none());
        // The run belongs to another session there.
        assert!(store.task_list("foreign", "r", None).await.is_err());
        // The snapshot stays as it was until the history basis changes.
        let (first, _, _) = store.task_list_context("owned", "b1").await.unwrap();
        assert_eq!(first[0].0, "session-tasks-2");
        store
            .put(
                "run:r",
                &json!({"id":"r","session_id":"owned","agent_id":"shared_default",
                    "status":"running","generation":"g","lease_epoch":0,
                    "pending":{"id":"call-3","state":"executing"}}),
            )
            .await
            .unwrap();
        store
            .task_list_write(
                "owned",
                "r",
                "call-3",
                "g",
                "tasks",
                2,
                &list(3),
                &changes,
                &json!({}),
            )
            .await
            .unwrap();
        let (same, _, _) = store.task_list_context("owned", "b1").await.unwrap();
        assert_eq!(same, first);
        let (rebuilt, _, _) = store.task_list_context("owned", "b2").await.unwrap();
        assert_eq!(rebuilt[0].0, "session-tasks-3");
        // A user edit is fenced like the agent's, kept in history and delivered once.
        assert!(store
            .task_list_user_write(
                "owned",
                "edit-1",
                2,
                &list(4),
                &json!(["s1.2 added"]),
                &json!({})
            )
            .await
            .is_err());
        let edit = store
            .task_list_user_write(
                "owned",
                "edit-1",
                3,
                &list(4),
                &json!(["s1.2 added"]),
                &json!({}),
            )
            .await
            .unwrap();
        assert_eq!(edit["revision"], 4);
        let (_, _, updates) = store.task_list_context("owned", "b2").await.unwrap();
        assert_eq!(updates.len(), 1);
        assert!(updates[0].1.ends_with("s1.2 added"), "{:?}", updates[0]);
        let (_, _, again) = store.task_list_context("owned", "b2").await.unwrap();
        assert!(again.is_empty());
        // A panel edit updates only a plan an agent run already saved.
        assert!(store
            .session_artifact_user_write("owned", "edit-1", "plan", "plan", &json!({}))
            .await
            .is_err());
        let history = store.task_list_history("owned").await.unwrap();
        assert_eq!(history[0]["revision"], 4);
        assert_eq!(history[0]["by"], "user");
        assert_eq!(history.last().unwrap()["revision"], 1);
        // Nothing is unfiled, so the turn end writes no revision.
        store.task_list_settle("owned", "r", None).await.unwrap();
        assert_eq!(
            store.task_list_current("owned").await.unwrap().unwrap()["revision"],
            4
        );
    }

    /// A task list write that reads before it writes must wait for a concurrent writer, not
    /// fail with "database is locked" when that writer commits between its read and write.
    #[tokio::test]
    async fn writes_wait_for_concurrent_writers_instead_of_failing() {
        let (_root, app) = crate::runtime_tests::fixture_uninitialized().await;
        let store = &app.store;
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active","created_at":1}),
            )
            .await
            .unwrap();
        let list = |revision: u64| json!({"revision":revision,"sections":[],"next_section":0});
        let done = std::sync::atomic::AtomicBool::new(false);
        let noise = async {
            let mut n = 0u64;
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                store
                    .put("session_usage:noise", &json!({"n":n}))
                    .await
                    .unwrap();
                n += 1;
                tokio::task::yield_now().await;
            }
        };
        let edits = async {
            for revision in 0..60u64 {
                let request = format!("edit-{revision}");
                store
                    .task_list_user_write(
                        "s",
                        &request,
                        revision,
                        &list(revision + 1),
                        &json!(["s1 added: Work"]),
                        &json!({}),
                    )
                    .await
                    .unwrap();
            }
            done.store(true, std::sync::atomic::Ordering::Relaxed);
        };
        tokio::join!(noise, edits);
    }

    /// A build audit message is stored as a user message but is never counted as the user's
    /// request: the next real message is u1.
    #[tokio::test]
    async fn a_build_audit_message_is_not_a_user_request() {
        let (_root, app) = crate::runtime_tests::fixture_uninitialized().await;
        let store = &app.store;
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active","created_at":1}),
            )
            .await
            .unwrap();
        let record = |message: &'static str, text: &'static str| async move {
            let mut tx = store.pool.begin().await.unwrap();
            store
                .record_task_request(&mut tx, "s", message, text)
                .await
                .unwrap();
            tx.commit().await.unwrap();
        };
        record(
            "user:note",
            "[From the build auditor, not the user. Build audit aud-1: fix finding 3]",
        )
        .await;
        assert!(store.task_requests("s").await.unwrap().items.is_empty());
        record("user:a", "Fix the login redirect").await;
        let requests = store.task_requests("s").await.unwrap();
        assert_eq!(requests.items.len(), 1);
        assert_eq!(requests.items[0].id, "u1");
    }
}
