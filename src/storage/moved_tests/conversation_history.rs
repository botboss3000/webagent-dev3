//! Tests of `webagent_store_host::conversation_history` that need the whole app (root split P2b kept them in the root).
#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use webagent_store_host::conversation_history::*;
use webagent_store_host::session::SessionPatchOutcome;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::conversation_history::ConversationHistoryStoreExt;
    use crate::store::participation::ParticipationStoreExt;
    use crate::store::session::ChatSessionStoreExt;
    use crate::store::session::FollowupQueueStoreExt;
    /// Create two completed public/private exchanges in isolated encrypted storage for history lifecycle tests.
    async fn fixture() -> (tempfile::TempDir, Store) {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        store.put("session:s",&json!({"id":"s","title":"Original","agent_id":"shared_default","checkpoint_input":[],"checkpoint_through":0})).await.unwrap();
        for rid in ["r1", "r2"] {
            store.put(&format!("run:{rid}"),&json!({"id":rid,"session_id":"s","status":"completed","run_revision":0,"input":[]})).await.unwrap();
            let mut tx = store.pool.begin().await.unwrap();
            store
                .insert_chat(&mut tx, "s", rid, "user", &json!(format!("question {rid}")))
                .await
                .unwrap();
            store
                .insert_interaction(
                    &mut tx,
                    "s",
                    rid,
                    "user",
                    &json!({"role":"user","content":format!("question {rid}")}),
                )
                .await
                .unwrap();
            store
                .insert_interaction(
                    &mut tx,
                    "s",
                    rid,
                    "model:1:0",
                    &json!({"type":"message","role":"assistant","content":format!("answer {rid}")}),
                )
                .await
                .unwrap();
            store
                .insert_chat(
                    &mut tx,
                    "s",
                    rid,
                    "assistant",
                    &json!(format!("answer {rid}")),
                )
                .await
                .unwrap();
            tx.commit().await.unwrap();
        }
        (root, store)
    }
    /// Bind a history-test request to the current public-chat tail sequence.
    async fn request(store: &Store, id: &str, key: &str) -> HistoryRequest {
        HistoryRequest {
            message_id: id.into(),
            client_request_id: key.into(),
            expected_last_seq: store.chat_snapshot("s").await.unwrap().1,
            ..Default::default()
        }
    }
    /// Require a successful history outcome and return its payload to focused assertions.
    fn saved(outcome: SessionPatchOutcome) -> Value {
        match outcome {
            SessionPatchOutcome::Saved(v) => v,
            _ => panic!("expected saved outcome"),
        }
    }
    /// Verify fork preserves authorship and excludes inactive or formerly queued messages from every model-context view.
    #[tokio::test]
    async fn fork_preserves_inactive_and_queued_exclusions_with_authorship() {
        for queued in [false, true] {
            let (_root, store) = fixture().await;
            store
                .put(
                    "message_meta:r1",
                    &json!({"author_id":"alice","context_eligible":queued,"queued":queued}),
                )
                .await
                .unwrap();
            store.put("message_meta:user:r1",&json!({"author_id":"alice","author_name":"Alice","context_eligible":false,"queued":queued})).await.unwrap();
            let selected = request(&store, "assistant:r2", "fork-excluded").await;
            let child = json!({"id":"excluded-child","agent_id":"shared_default","title":"Fork","participation":{"revision":0,"generation":0}});
            saved(
                store
                    .conversation_history("s", &selected, Some((child, json!({}), 100)))
                    .await
                    .unwrap(),
            );
            // Discard warmed source/child caches and rebuild durable model inputs.
            store
                .context_cache
                .lock()
                .unwrap()
                .invalidate(&store.context_cache_key("excluded-child"));
            let public = store.chat_snapshot("excluded-child").await.unwrap().0;
            assert_eq!(public.len(), 4);
            let first = &public[0];
            let rid = first["run_id"].as_str().unwrap();
            let meta = store
                .get(&format!("message_meta:{rid}"))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(meta["author_id"], "alice");
            assert_eq!(meta["context_eligible"], false);
            assert_eq!(meta["queued"], false);
            let meta = store
                .get(&format!("message_meta:{}", first["id"].as_str().unwrap()))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(meta["author_name"], "Alice");
            let context = store.context("excluded-child").await.unwrap();
            assert!(!json!(context).to_string().contains("question r1"));
            assert!(!json!(context).to_string().contains("answer r1"));
            let shared = store
                .shared_model_context("excluded-child", "alice")
                .await
                .unwrap();
            assert!(!json!(shared).to_string().contains("question r1"));
            let page = store
                .model_chat_page("excluded-child", 0, 20, store.current_user_id())
                .await
                .unwrap();
            assert!(!page.to_string().contains("question r1"));
            assert!(!store
                .model_search_hit_allowed(
                    &json!({"session_id":"excluded-child","seq":first["seq"]})
                )
                .await
                .unwrap());
        }
    }
    /// Verify nested forks preserve legacy final boundaries and refuse ambiguous progress cutoffs.
    #[tokio::test]
    async fn nested_fork_preserves_legacy_final_cuts_and_rejects_unknown_progress() {
        for progress in [false, true] {
            let (_root, store) = fixture().await;
            sqlx::query("DELETE FROM chat_context_boundaries")
                .execute(&store.pool)
                .await
                .unwrap();
            if progress {
                sqlx::query("UPDATE chat SET id=? WHERE id=?")
                    .bind("legacy-progress")
                    .bind("assistant:r1")
                    .execute(&store.pool)
                    .await
                    .unwrap();
            }
            let selected = request(&store, "assistant:r2", "outer").await;
            saved(
                store
                    .conversation_history(
                        "s",
                        &selected,
                        Some((
                            json!({"id":"outer","agent_id":"shared_default"}),
                            json!({}),
                            100,
                        )),
                    )
                    .await
                    .unwrap(),
            );
            let (messages, last) = store.chat_snapshot("outer").await.unwrap();
            assert_eq!(store.context("outer").await.unwrap().len(), 4);
            let selected = HistoryRequest {
                client_request_id: "inner".into(),
                message_id: messages[1]["id"].as_str().unwrap().into(),
                expected_last_seq: last,
                ..Default::default()
            };
            let result = store
                .conversation_history(
                    "outer",
                    &selected,
                    Some((
                        json!({"id":"inner","agent_id":"shared_default"}),
                        json!({}),
                        100,
                    )),
                )
                .await
                .unwrap();
            if progress {
                assert!(matches!(result, SessionPatchOutcome::Conflict(_)));
                assert!(store.get("session:inner").await.unwrap().is_none());
            } else {
                saved(result);
                assert_eq!(store.chat_snapshot("inner").await.unwrap().0.len(), 2);
                let context = store.context("inner").await.unwrap();
                assert_eq!(context.len(), 2);
                assert!(!json!(context).to_string().contains("r2"));
            }
        }
    }
    /// Undo retains selections but resets layouts; a fork starts with no dynamic selections.
    #[tokio::test]
    async fn context_assets_survive_undo_without_being_inherited_by_fork() {
        for forking in [false, true] {
            let (_root, store) = fixture().await;
            let state = webagent_assets_contracts::State {
                revision: 3,
                selectors: vec![json!({"type":"tool","tool_name":"file_read"})],
                placements: vec![webagent_assets_contracts::Placement {
                    id: "main".into(),
                    after_input: 0,
                    anchor: None,
                }],
                schema_order: vec!["file_read".into()],
                history_basis: "before".into(),
                ..Default::default()
            };
            let mut scopes = serde_json::Map::new();
            scopes.insert(
                super::super::context_assets::scope_key("shared_default", store.current_user_id()),
                json!(state),
            );
            store
                .put(
                    "session_context_assets:s",
                    &json!({"version":1,"session_id":"s","scopes":scopes}),
                )
                .await
                .unwrap();
            if forking {
                let selected = request(&store, "assistant:r1", "assets-fork").await;
                saved(
                    store
                        .conversation_history(
                            "s",
                            &selected,
                            Some((
                                json!({"id":"assets-child","agent_id":"shared_default"}),
                                json!({}),
                                100,
                            )),
                        )
                        .await
                        .unwrap(),
                );
                assert!(store
                    .get("session_context_assets:assets-child")
                    .await
                    .unwrap()
                    .is_none());
                assert_eq!(
                    store
                        .context_assets("assets-child", "shared_default", store.current_user_id())
                        .await
                        .unwrap(),
                    webagent_assets_contracts::State::default()
                );
                assert_eq!(
                    store
                        .context_assets("s", "shared_default", store.current_user_id())
                        .await
                        .unwrap(),
                    state
                );
            } else {
                let selected = request(&store, "user:r2", "assets-undo").await;
                saved(
                    store
                        .conversation_history("s", &selected, None)
                        .await
                        .unwrap(),
                );
                let current = store
                    .context_assets("s", "shared_default", store.current_user_id())
                    .await
                    .unwrap();
                assert_eq!(current.revision, 4);
                assert_eq!(current.selectors, state.selectors);
                assert!(
                    current.placements.is_empty()
                        && current.schema_order.is_empty()
                        && current.history_basis.is_empty()
                );
            }
        }
    }

    /// Undo of a turn takes the issue reports it queued off the "Send this issue report?" list,
    /// so no card shows them and nothing is left to send; an earlier turn's report stays.
    #[tokio::test]
    async fn undo_removes_the_reports_its_turns_queued() {
        use webagent_issue_reporting::consent;
        let (_root, store) = fixture().await;
        let me = store.current_user_id().to_owned();
        let now = webagent_host_core::now() as i64;
        let args = |title: &str| webagent_issue_reporting::WriteArgs {
            action: "submit".into(),
            kind: Some("bug".into()),
            feature: Some("Files".into()),
            title: Some(title.into()),
            symptom: Some("It stops".into()),
            evidence: Some("At 99%".into()),
            ..Default::default()
        };
        let mut list = None;
        for (id, run) in [("a", "r1"), ("b", "r2")] {
            let item = consent::item(id, &me, now, run, "s", &args(id));
            list = consent::add(list, item, now).0;
        }
        store.put(&consent::key("s"), &list.unwrap()).await.unwrap();
        let selected = request(&store, "user:r2", "undo-issue-report").await;
        saved(
            store
                .conversation_history("s", &selected, None)
                .await
                .unwrap(),
        );
        let after = store.get(&consent::key("s")).await.unwrap();
        let shown = consent::for_requester(after.as_ref(), &me, now);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0]["id"], "a");
        assert!(consent::find(after.as_ref(), "b", &me).is_none());
    }

    /// Verify Undo revision fences prevent stale checkpoint restoration.
    #[tokio::test]
    async fn undo_fences_stale_session_checkpoints() {
        let (_root, store) = fixture().await;
        let mut stale = store.get("session:s").await.unwrap().unwrap();
        stale["checkpoint_input"] = json!([{"role":"user","content":"discarded r2 checkpoint"}]);
        stale["checkpoint_through"] = json!(999);
        store.put("session:s", &stale).await.unwrap();
        let selected = request(&store, "user:r2", "undo-stale-checkpoint").await;
        saved(
            store
                .conversation_history("s", &selected, None)
                .await
                .unwrap(),
        );
        let session = store.get("session:s").await.unwrap().unwrap();
        assert_eq!(session["history_revision"], 1);
        // The undo records where it cut, for readers still holding revision 0.
        let cuts = session["history_cuts"].clone();
        assert_eq!(cuts[0]["revision"], 1);
        assert!(webagent_chat::history::history_cut(&session, 0).is_some());
        store.put("session:s", &stale).await.unwrap();
        let session = store.get("session:s").await.unwrap().unwrap();
        assert_eq!(session["history_revision"], 1);
        assert_eq!(session["history_cuts"], cuts);
        assert_eq!(session["checkpoint_through"], 0);
        assert_eq!(store.context("s").await.unwrap().len(), 2);
    }
    /// #503: an undo removes the tool-result list's own record with the mark that names it, a
    /// snapshot from before the undo brings neither back, and a fork starts without a list.
    #[tokio::test]
    async fn undo_and_fork_leave_the_tool_result_list_behind() {
        use webagent_engine::context::projection::{has_record, mark, record_key, FIELD, MARK};
        let (_root, store) = fixture().await;
        let list = json!({"revision":7,"origins":{"undone":{"run_id":"r2"}}});
        let mut session = store.get("session:s").await.unwrap().unwrap();
        session[MARK] = mark(&list);
        session["history_revision"] = json!(1);
        store.put("session:s", &session).await.unwrap();
        let record = json!({"session_id":"s",FIELD:list,MARK:mark(&list)});
        store.put(&record_key("s"), &record).await.unwrap();
        let before = store.get("session:s").await.unwrap().unwrap();
        assert!(has_record(&before));

        let selected = request(&store, "assistant:r2", "fork-list").await;
        let child = json!({"id":"child","title":"Fork","agent_id":"shared_default","checkpoint_input":[],"checkpoint_through":0});
        saved(
            store
                .conversation_history(
                    "s",
                    &selected,
                    Some((child, json!({"execution_mode":"ask","revision":0}), 100)),
                )
                .await
                .unwrap(),
        );
        let child = store.get("session:child").await.unwrap().unwrap();
        assert!(!has_record(&child) && !child[FIELD].is_object());
        assert!(store.get(&record_key("child")).await.unwrap().is_none());
        assert_eq!(store.get(&record_key("s")).await.unwrap(), Some(record));

        let selected = request(&store, "user:r2", "undo-list").await;
        saved(
            store
                .conversation_history("s", &selected, None)
                .await
                .unwrap(),
        );
        for stale in [false, true] {
            if stale {
                store.put("session:s", &before).await.unwrap();
            }
            let session = store.get("session:s").await.unwrap().unwrap();
            assert_eq!(session["history_revision"], 2);
            assert!(!has_record(&session) && !session[FIELD].is_object());
            assert!(store.get(&record_key("s")).await.unwrap().is_none());
        }
    }
    /// Give session `s` a summary through r1, a mode, a model choice, a cache record, a
    /// keep-alive copy and two task list revisions (r1's and r2's), for the lineage tests.
    async fn lineage(store: &Store) -> i64 {
        let through: i64 = sqlx::query_scalar(
            "SELECT MAX(seq) FROM interactions WHERE session_id='s' AND run_id='r1'",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        let mut session = store.get("session:s").await.unwrap().unwrap();
        session["checkpoint_through"] = json!(through);
        session.as_object_mut().unwrap().remove("checkpoint_input");
        store.put("session:s", &session).await.unwrap();
        store
            .put(
                "session_checkpoint:s",
                &json!({"session_id":"s","checkpoint_through":through,
            "checkpoint_input":[{"role":"user","content":"summary of r1"}]}),
            )
            .await
            .unwrap();
        store
            .put(
                "session_mode:s",
                &json!({"execution_mode":"code","revision":3}),
            )
            .await
            .unwrap();
        store
            .put(
                "session_chat_controls:s",
                &json!({"entry_id":"e1","effort":"high","revision":2}),
            )
            .await
            .unwrap();
        store
            .put("model_cache:s", &json!({"model":"p/m","at":5}))
            .await
            .unwrap();
        store
            .put("keep_alive_request:s", &json!({"input":["undone"]}))
            .await
            .unwrap();
        store
            .put(
                "auto_plus:s",
                &json!({"schema_version":1,"request":"req:r1"}),
            )
            .await
            .unwrap();
        store
            .put(
                "base_tasks:s:labels",
                &json!({"schema_version":1,"session_id":"s","requests":{"next":2,"items":[
            {"id":"u1","message":"user:r1","text":"question r1","at":1},
            {"id":"u2","message":"user:r2","text":"question r2","at":9_999_999_999u64}]}}),
            )
            .await
            .unwrap();
        let list = |revision: u64, status: &str, step: &str, at_seq: i64| {
            json!({"schema_version":1,
            "session_id":"s","revision":revision,"updated_by":"user","updated_at":1,"at_seq":at_seq,
            "changes":[],"marks":{},"list":{"revision":revision,"next_section":2,"sections":[{"id":"s1",
            "title":"Work","origin":"user","status":status,"next_step":2,"requests":["u1"],
            "steps":[{"id":"s1.1","label":"Patch","status":step,"evidence":["e9"]}]}]}})
        };
        store
            .put(
                "base_tasks:s:r0000000001",
                &list(1, "in_progress", "open", 2),
            )
            .await
            .unwrap();
        store
            .put("base_tasks:s:r0000000002", &list(2, "done", "done", 4))
            .await
            .unwrap();
        store
            .put("base_tasks:s", &list(2, "done", "done", 4))
            .await
            .unwrap();
        through
    }
    /// Verify a fork from the newest reply keeps the original's mode, model choice, cache key,
    /// summary and task list, and marks its cache record as a fork.
    #[tokio::test]
    async fn fork_keeps_model_mode_summary_cache_key_and_task_list() {
        let (_root, store) = fixture().await;
        lineage(&store).await;
        let selected = request(&store, "assistant:r2", "fork-lineage").await;
        let child = json!({"id":"child","title":"Fork","agent_id":"shared_default","checkpoint_input":[],"checkpoint_through":0});
        saved(
            store
                .conversation_history(
                    "s",
                    &selected,
                    Some((child, json!({"execution_mode":"ask","revision":0}), 100)),
                )
                .await
                .unwrap(),
        );
        assert_eq!(
            store.get("session_mode:child").await.unwrap().unwrap()["execution_mode"],
            "code"
        );
        let controls = store
            .get("session_chat_controls:child")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (controls["entry_id"].as_str(), controls["revision"].as_u64()),
            (Some("e1"), Some(0))
        );
        let forked = store.get("session:child").await.unwrap().unwrap();
        assert_eq!(forked["cache_key"], "s");
        // Auto-plus starts afresh in a fork (docs/auto-plus.md).
        assert!(store.get("auto_plus:child").await.unwrap().is_none());
        assert!(forked["checkpoint_through"].as_i64().unwrap() > 0);
        assert_eq!(
            store.context("child").await.unwrap()[0]["content"],
            "summary of r1"
        );
        let cache = store.get("model_cache:child").await.unwrap().unwrap();
        assert_eq!(
            cache,
            json!({"model":"p/m","at":5,"history_change":"fork","checkpoint_reset":false,"at_latest":true})
        );
        let tasks = store.task_list_current("child").await.unwrap().unwrap();
        assert_eq!(tasks["revision"], 1);
        assert_eq!(tasks["list"]["sections"][0]["status"], "done");
        let labels = store.task_requests("child").await.unwrap();
        assert_eq!(labels.items.len(), 2);
        assert!(labels
            .items
            .iter()
            .all(|item| !item.message.ends_with(":r1") && !item.message.ends_with(":r2")));
    }
    /// Verify Undo keeps a summary that ends before the undone turn, marks its cache record,
    /// drops the keep-alive copy and the undone request, and restores the task list as it
    /// stood, noting work finished after the point.
    #[tokio::test]
    async fn undo_keeps_earlier_summary_and_restores_task_list_at_the_point() {
        let (_root, store) = fixture().await;
        let through = lineage(&store).await;
        let selected = request(&store, "user:r2", "undo-lineage").await;
        saved(
            store
                .conversation_history("s", &selected, None)
                .await
                .unwrap(),
        );
        let session = store.get("session:s").await.unwrap().unwrap();
        assert_eq!(session["checkpoint_through"], through);
        assert_eq!(
            store.context("s").await.unwrap()[0]["content"],
            "summary of r1"
        );
        let cache = store.get("model_cache:s").await.unwrap().unwrap();
        assert_eq!(
            (
                cache["history_change"].as_str(),
                cache["checkpoint_reset"].as_bool()
            ),
            (Some("undo"), Some(false))
        );
        assert!(store.get("keep_alive_request:s").await.unwrap().is_none());
        assert!(store.get("auto_plus:s").await.unwrap().is_none());
        let labels = store.task_requests("s").await.unwrap();
        assert_eq!(
            labels
                .items
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            ["u1"]
        );
        let tasks = store.task_list_current("s").await.unwrap().unwrap();
        assert_eq!(tasks["revision"], 3);
        let section = &tasks["list"]["sections"][0];
        assert_eq!(section["status"], "in_progress");
        let notes = section["notes"].as_str().unwrap();
        assert!(
            notes.contains("s1.1 \"Patch\" was done after this point (evidence e9)"),
            "{notes}"
        );
        assert!(notes.contains("Restored to the undo point"), "{notes}");
    }
    /// Verify Undo also removes later failed/private work without a public message anchor.
    #[tokio::test]
    async fn undo_also_removes_later_private_only_runs() {
        let (_root, store) = fixture().await;
        store
            .put(
                "run:private",
                &json!({"id":"private","session_id":"s","status":"failed"}),
            )
            .await
            .unwrap();
        let mut tx = store.pool.begin().await.unwrap();
        store
            .insert_interaction(
                &mut tx,
                "s",
                "private",
                "model:1:0",
                &json!({"type":"message","role":"assistant","content":"later private-only work"}),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let selected = request(&store, "user:r2", "rewind-private").await;
        saved(
            store
                .conversation_history("s", &selected, None)
                .await
                .unwrap(),
        );
        assert_eq!(store.context("s").await.unwrap().len(), 2);
        assert_eq!(
            store.get("run:private").await.unwrap().unwrap()["history_removed"],
            true
        );
    }
    /// Verify source delete removes archived recovery and receipts while preserving independent forked history.
    #[tokio::test]
    async fn delete_removes_undo_archive_and_fork_receipt_without_deleting_child() {
        let (_root, store) = fixture().await;
        let selected = request(&store, "assistant:r1", "fork-before-delete").await;
        let child = json!({"id":"child","agent_id":"shared_default","title":"Fork"});
        saved(
            store
                .conversation_history("s", &selected, Some((child, json!({}), 100)))
                .await
                .unwrap(),
        );
        store.put("run:r2", &json!({"id":"r2","session_id":"s","status":"completed","input":[{"role":"user","content":"private recovery"}]})).await.unwrap();
        let selected = request(&store, "user:r2", "undo-before-delete").await;
        saved(
            store
                .conversation_history("s", &selected, None)
                .await
                .unwrap(),
        );
        let session = store.get("session:s").await.unwrap().unwrap();
        let archive = super::super::session::SessionLifecycle {
            client_request_id: "archive".into(),
            expected_revision: session["metadata_revision"].as_u64().unwrap(),
        };
        saved(store.lifecycle_session("s", &archive, false).await.unwrap());
        let delete = super::super::session::SessionLifecycle {
            client_request_id: "delete".into(),
            expected_revision: archive.expected_revision + 1,
        };
        saved(store.delete_session("s", &delete).await.unwrap());
        assert!(store
            .get("receipt:session:history:s:undo-before-delete")
            .await
            .unwrap()
            .is_none());
        assert!(store
            .get("receipt:session:history:s:fork-before-delete")
            .await
            .unwrap()
            .is_none());
        assert!(store.get("run:r2").await.unwrap().is_none());
        assert_eq!(store.chat_snapshot("child").await.unwrap().0.len(), 2);
        let orphaned: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM chat_context_boundaries WHERE message_id NOT IN (SELECT id FROM chat)")
            .fetch_one(&store.pool).await.unwrap();
        assert_eq!(orphaned, 0);
        let recovery: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM recovery_input WHERE run_id=?")
                .bind("r2")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(recovery, 0);
    }
    /// Verify Undo archives removed interactions, fences removed runs and replays its exact receipt after reopen.
    #[tokio::test]
    async fn undo_rewinds_context_archives_and_fences_run_with_idempotent_retry() {
        let (root, store) = fixture().await;
        let request = request(&store, "user:r2", "undo").await;
        let _ = store.context("s").await.unwrap();
        store.put("session:s",&json!({"id":"s","checkpoint_input":[{"role":"user","content":"compacted r2"}],"checkpoint_through":999})).await.unwrap();
        let result = saved(
            store
                .conversation_history("s", &request, None)
                .await
                .unwrap(),
        );
        assert_eq!(result["text"], "question r2");
        assert_eq!(result["messages_removed"], 2);
        assert_eq!(store.chat_snapshot("s").await.unwrap().0.len(), 2);
        let context = store.context("s").await.unwrap();
        assert_eq!(context.len(), 2);
        assert!(!json!(context).to_string().contains("r2"));
        assert_eq!(
            store.get("run:r2").await.unwrap().unwrap()["history_removed"],
            true
        );
        assert_eq!(
            saved(
                store
                    .conversation_history("s", &request, None)
                    .await
                    .unwrap()
            ),
            result
        );
        let receipt = store
            .get("receipt:session:history:s:undo")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            receipt["archive"]["interactions"].as_array().unwrap().len(),
            2
        );
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(reopened.context("s").await.unwrap(), context);
        let next = request_for(&reopened, "user:r1", "undo-again").await;
        saved(
            reopened
                .conversation_history("s", &next, None)
                .await
                .unwrap(),
        );
        assert!(reopened.context("s").await.unwrap().is_empty());
    }
    /// Reuse the history request builder when assertions need a fresh post-operation cursor.
    async fn request_for(store: &Store, id: &str, key: &str) -> HistoryRequest {
        request(store, id, key).await
    }
    /// Verify forks copy only the selected prefix with remapped identities/attachments and no executable run state.
    #[tokio::test]
    async fn fork_copies_only_prefix_new_identifiers_attachments_and_no_executable_runs() {
        let (_root, store) = fixture().await;
        store.put("attachment:old",&json!({"id":"old","session_id":"s","run_id":"r1","name":"file.txt","text":"attachment evidence","bytes":19})).await.unwrap();
        store
            .put(
                "message_attachments:r1",
                &json!([{"id":"old","name":"file.txt"}]),
            )
            .await
            .unwrap();
        store
            .put("attachment_quota", &json!({"bytes":19}))
            .await
            .unwrap();
        let mut source = store.get("session:s").await.unwrap().unwrap();
        source["conversation_privacy"] = json!("private");
        store.put("session:s", &source).await.unwrap();
        let request = request(&store, "assistant:r1", "fork").await;
        let child = json!({"id":"child","title":"Fork","agent_id":"shared_default","checkpoint_input":[],"checkpoint_through":0,"conversation_privacy":"operator_reviewable","operator_joined":{"operator":true},"staff_closed":true});
        let result = saved(
            store
                .conversation_history(
                    "s",
                    &request,
                    Some((child.clone(), json!({"mode":"ask","revision":0}), 100)),
                )
                .await
                .unwrap(),
        );
        assert_eq!(result["title"], "Fork: Original");
        let forked = store.get("session:child").await.unwrap().unwrap();
        assert_eq!(forked["conversation_privacy"], "private");
        assert!(forked.get("operator_joined").is_none());
        assert!(forked.get("staff_closed").is_none());
        assert_eq!(
            store.get("attachment_quota").await.unwrap().unwrap()["bytes"],
            38
        );
        let (messages, _) = store.chat_snapshot("child").await.unwrap();
        assert_eq!(messages.len(), 2);
        assert_ne!(messages[0]["id"], "user:r1");
        assert_ne!(messages[0]["run_id"], "r1");
        assert_eq!(store.context("child").await.unwrap().len(), 2);
        assert!(store.recent_runs(Some("child")).await.unwrap().is_empty());
        assert!(store
            .get("session_ability_state:child")
            .await
            .unwrap()
            .is_none());
        let files = store
            .get(&format!(
                "message_attachments:{}",
                messages[0]["run_id"].as_str().unwrap()
            ))
            .await
            .unwrap()
            .unwrap();
        assert_ne!(files[0]["id"], "old");
        let record = store
            .get(&format!("attachment:{}", files[0]["id"].as_str().unwrap()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(record["session_id"], "child");
        let before = store.context("s").await.unwrap();
        let undo = request_for(&store, messages[0]["id"].as_str().unwrap(), "child-undo").await;
        let undo = HistoryRequest {
            expected_last_seq: store.chat_snapshot("child").await.unwrap().1,
            ..undo
        };
        saved(
            store
                .conversation_history("child", &undo, None)
                .await
                .unwrap(),
        );
        assert!(store.context("child").await.unwrap().is_empty());
        assert_eq!(store.context("s").await.unwrap(), before);
        assert_eq!(
            saved(
                store
                    .conversation_history("s", &request, Some((child, json!({}), 0)))
                    .await
                    .unwrap()
            ),
            result
        );
    }
    /// Verify history guards reject stale cursors, wrong message roles, missing sessions and unresolved runs without mutation.
    #[tokio::test]
    async fn rejects_stale_wrong_role_cross_session_and_unresolved_work() {
        let (_root, store) = fixture().await;
        let mut body = request(&store, "user:r2", "blocked").await;
        body.expected_last_seq -= 1;
        assert!(matches!(
            store.conversation_history("s", &body, None).await.unwrap(),
            SessionPatchOutcome::Conflict(_)
        ));
        body.expected_last_seq += 1;
        body.message_id = "assistant:r2".into();
        assert!(matches!(
            store.conversation_history("s", &body, None).await.unwrap(),
            SessionPatchOutcome::Invalid(_)
        ));
        body.message_id = "user:r2".into();
        assert!(matches!(
            store
                .conversation_history("missing", &body, None)
                .await
                .unwrap(),
            SessionPatchOutcome::NotFound
        ));
        sqlx::query("UPDATE run_index SET status='recovery' WHERE id='r2'")
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(matches!(
            store.conversation_history("s", &body, None).await.unwrap(),
            SessionPatchOutcome::Conflict(_)
        ));
        assert_eq!(store.chat_snapshot("s").await.unwrap().0.len(), 4);
    }
    /// Verify durable history revision invalidates another Store process context cache after Undo.
    #[tokio::test]
    async fn undo_invalidates_an_independent_process_cache_even_at_the_same_checkpoint() {
        let (root, store) = fixture().await;
        let observer = Store::open(root.path()).await.unwrap();
        assert_eq!(observer.context("s").await.unwrap().len(), 4);
        let body = request(&store, "user:r2", "remote-cache").await;
        saved(store.conversation_history("s", &body, None).await.unwrap());
        let remaining = observer.context("s").await.unwrap();
        assert_eq!(remaining.len(), 2);
        assert!(!json!(remaining).to_string().contains("r2"));
    }
    /// Verify progress forks exclude later interactions and outstanding tool dispatches.
    #[tokio::test]
    async fn progress_fork_has_exact_boundary_and_drops_unfinished_tool_calls() {
        let (_root, store) = fixture().await;
        let mut tx = store.pool.begin().await.unwrap();
        store
            .insert_interaction(
                &mut tx,
                "s",
                "r3",
                "user",
                &json!({"role":"user","content":"new question"}),
            )
            .await
            .unwrap();
        store.insert_interaction(&mut tx,"s","r3","model:1:0",&json!({"type":"function_call","call_id":"unanswered","name":"file_write","arguments":"{}"})).await.unwrap();
        store
            .insert_working_message(&mut tx, "s", "r3", "working:r3:progress", "Progress")
            .await
            .unwrap();
        store
            .insert_interaction(
                &mut tx,
                "s",
                "r3",
                "model:2:0",
                &json!({"type":"message","role":"assistant","content":"later hidden"}),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let body = request(&store, "working:r3:progress", "progress-fork").await;
        let child = json!({"id":"partial","title":"Fork","agent_id":"shared_default","checkpoint_input":[],"checkpoint_through":0});
        saved(
            store
                .conversation_history("s", &body, Some((child, json!({}), 100)))
                .await
                .unwrap(),
        );
        let context = store.context("partial").await.unwrap();
        assert!(!json!(context).to_string().contains("unanswered"));
        assert!(!json!(context).to_string().contains("later hidden"));
        assert_eq!(
            store
                .chat_snapshot("partial")
                .await
                .unwrap()
                .0
                .last()
                .unwrap()["content"],
            "Progress"
        );
    }
    /// Race independent Undo requests and verify one commit plus rejection of changed input under a winning receipt ID.
    #[tokio::test]
    async fn concurrent_undo_has_one_commit_and_rejects_changed_retry_input() {
        let (_root, store) = fixture().await;
        let first = request(&store, "user:r2", "first").await;
        let second = request(&store, "user:r2", "second").await;
        let (a, b) = tokio::join!(
            store.conversation_history("s", &first, None),
            store.conversation_history("s", &second, None)
        );
        assert_eq!(
            [a.unwrap(), b.unwrap()]
                .iter()
                .filter(|v| matches!(v, SessionPatchOutcome::Saved(_)))
                .count(),
            1
        );
        let mut body = request_for(&store, "user:r1", "first").await;
        // If the other writer won, use its exact receipt identity.
        if store
            .get("receipt:session:history:s:first")
            .await
            .unwrap()
            .is_none()
        {
            body.client_request_id = "second".into();
        }
        assert!(matches!(
            store.conversation_history("s", &body, None).await.unwrap(),
            SessionPatchOutcome::Conflict(_)
        ));
    }
    /// Inject receipt failure and verify chat, private context and removed-run flags roll back together.
    #[tokio::test]
    async fn failed_receipt_rolls_back_all_history_mutations() {
        let (_root, store) = fixture().await;
        let body = request(&store, "user:r2", "atomic").await;
        sqlx::query("CREATE TRIGGER reject_history BEFORE INSERT ON docs WHEN NEW.key LIKE 'receipt:session:history:%' BEGIN SELECT RAISE(ABORT,'fixture failure'); END").execute(&store.pool).await.unwrap();
        match store.conversation_history("s", &body, None).await {
            Err(error) => assert!(error.to_string().contains("fixture failure")),
            _ => panic!("expected the injected receipt failure"),
        }
        assert_eq!(store.chat_snapshot("s").await.unwrap().0.len(), 4);
        assert_eq!(store.context("s").await.unwrap().len(), 4);
        assert_ne!(
            store.get("run:r2").await.unwrap().unwrap()["history_removed"],
            true
        );
    }
    /// Submit a real queued followup with optional prepared attachment evidence for history tests.
    async fn queue_history_message(store: &Store, id: &str, text: &str, file: bool) -> Value {
        let attachments = if file {
            Some(
                json!([{"name":format!("{id}.txt"),"media_type":"text/plain","text":format!("evidence {id}")}]),
            )
        } else {
            None
        };
        let prepared = crate::attachments::prepare(attachments.as_ref(), "s", id).unwrap();
        let context = prepared.context_content(text).unwrap();
        let files = json!(prepared.metadata.clone());
        let entry = json!({"id":id,"message_id":format!("user:{id}"),"session_id":"s",
            "agent_id":"shared_default","revision":0,"choice":"steer","status":"pending",
            "review_status":"acceptable","content":text,"context_content":context,
            "attachments":files,"created_at":1,"consuming_run_id":null});
        let mut docs = prepared.records;
        docs.push((format!("message_attachments:{id}"), files));
        store
            .followup_submit("s", entry, docs, id, id, &json!({"submission_id":id}))
            .await
            .unwrap();
        store.followup_queue("s").await.unwrap()["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == id)
            .unwrap()
            .clone()
    }
    /// Build an unclaimed executable fixture for consuming queued history followups.
    fn queue_history_run(id: &str) -> Value {
        json!({"id":id,"session_id":"s","agent_id":"shared_default","status":"queued",
            "generation":"","run_revision":0,"input":[],"updated_at":1})
    }
    /// Verify every unresolved queue mode blocks Undo without changing history, queue or receipts.
    #[tokio::test]
    async fn undo_blocks_every_undelivered_followup_state_transactionally() {
        for state in ["pending", "held", "reviewing", "now"] {
            let (_root, store) = fixture().await;
            queue_history_message(&store, "followup", state, false).await;
            match state {
                "held" | "reviewing" => {
                    assert!(store
                        .followup_review_cas("s", "followup", 0, state, None)
                        .await
                        .unwrap());
                }
                "now" => {
                    store
                        .followup_choice(
                            "s",
                            Some("followup"),
                            0,
                            "now-choice",
                            &json!({"choice":"now"}),
                        )
                        .await
                        .unwrap();
                }
                _ => {}
            }
            let before_queue = store.followup_queue("s").await.unwrap();
            let before_chat = store.chat_snapshot("s").await.unwrap();
            let before_context = store.context("s").await.unwrap();
            let selected = request(&store, "user:r2", "blocked-undo").await;
            assert!(
                matches!(
                    store
                        .conversation_history("s", &selected, None)
                        .await
                        .unwrap(),
                    SessionPatchOutcome::Conflict(_)
                ),
                "{state}"
            );
            assert_eq!(store.followup_queue("s").await.unwrap(), before_queue);
            assert_eq!(store.chat_snapshot("s").await.unwrap(), before_chat);
            assert_eq!(store.context("s").await.unwrap(), before_context);
            assert!(store
                .get("receipt:session:history:s:blocked-undo")
                .await
                .unwrap()
                .is_none());
        }
    }
    /// "Stop and undo" cancels the waiting message in the undo's own transaction and undoes;
    /// a pending message review still refuses it.
    #[tokio::test]
    async fn stop_and_undo_cancels_queued_messages_but_not_a_pending_review() {
        let (_root, reviewed) = fixture().await;
        let mut selected = request(&reviewed, "user:r2", "stop-undo").await;
        selected.stop = true;
        reviewed
            .put("manager_pending:s", &json!({"session_id":"s"}))
            .await
            .unwrap();
        assert!(matches!(
            reviewed
                .conversation_history("s", &selected, None)
                .await
                .unwrap(),
            SessionPatchOutcome::Conflict("Decide the message review before undoing")
        ));
        let (_root, store) = fixture().await;
        queue_history_message(&store, "followup", "pending", false).await;
        let mut selected = request(&store, "user:r2", "stop-undo").await;
        selected.stop = true;
        saved(
            store
                .conversation_history("s", &selected, None)
                .await
                .unwrap(),
        );
        let queue = store.followup_queue("s").await.unwrap();
        assert!(queue["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["status"] == "cancelled"));
    }
    /// Verify a grouped steering bubble cannot be undone independently of its consuming run.
    #[tokio::test]
    async fn undo_of_delivered_steering_bubble_preserves_original_run_context() {
        let (_root, store) = fixture().await;
        let mut run = store.get("run:r2").await.unwrap().unwrap();
        run["status"] = json!("running");
        run["input"] = json!([{"role":"user","content":"original active run context"}]);
        store.put("run:r2", &run).await.unwrap();
        queue_history_message(&store, "steering", "new direction", false).await;
        store
            .followup_choice(
                "s",
                Some("steering"),
                0,
                "now-choice",
                &json!({"choice":"now"}),
            )
            .await
            .unwrap();
        assert!(store
            .followup_consume("s", "steer", &mut run)
            .await
            .unwrap());
        run["status"] = json!("completed");
        store.put("run:r2", &run).await.unwrap();
        let context = store.context("s").await.unwrap();
        assert!(json!(&context).to_string().contains("question r2"));
        assert!(json!(&context).to_string().contains("new direction"));
        let chat = store.chat_snapshot("s").await.unwrap();
        let selected = request(&store, "user:steering", "reject-grouped-undo").await;
        assert!(matches!(
            store
                .conversation_history("s", &selected, None)
                .await
                .unwrap(),
            SessionPatchOutcome::Conflict(_)
        ));
        assert_eq!(store.context("s").await.unwrap(), context);
        assert_eq!(store.chat_snapshot("s").await.unwrap(), chat);
        assert_eq!(
            store.followup_queue("s").await.unwrap()["entries"][0]["status"],
            "delivered"
        );
    }
    /// Verify Undo archives removed delivered followups and prevents their later redispatch after reopen.
    #[tokio::test]
    async fn ordinary_undo_archives_and_prunes_removed_terminal_followups() {
        let (root, store) = fixture().await;
        queue_history_message(&store, "after-r2", "completed followup", false).await;
        let mut run = queue_history_run("followup-run");
        assert!(store
            .followup_consume("s", "next_run", &mut run)
            .await
            .unwrap());
        run["status"] = json!("completed");
        store.put("run:followup-run", &run).await.unwrap();
        let selected = request(&store, "user:r2", "undo-original").await;
        saved(
            store
                .conversation_history("s", &selected, None)
                .await
                .unwrap(),
        );
        let reopened = Store::open(root.path()).await.unwrap();
        assert!(reopened.followup_queue("s").await.unwrap()["entries"]
            .as_array()
            .unwrap()
            .is_empty());
        assert_eq!(reopened.chat_snapshot("s").await.unwrap().0.len(), 2);
        assert_eq!(reopened.context("s").await.unwrap().len(), 2);
        let archive = reopened
            .get("receipt:session:history:s:undo-original")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(archive["archive"]["followups"][0]["id"], "after-r2");
        assert_eq!(archive["archive"]["followups"][0]["status"], "delivered");
        let mut retry = queue_history_run("must-not-deliver");
        assert!(!reopened
            .followup_consume("s", "next_run", &mut retry)
            .await
            .unwrap());
    }
    /// Verify an earlier fork cutoff excludes pending and subsequently admitted followups without changing the source queue.
    #[tokio::test]
    async fn fork_cutoff_omits_unconsumed_and_later_admitted_followups() {
        let (_root, store) = fixture().await;
        queue_history_message(&store, "later", "admitted after chosen reply", true).await;
        let mut tx = store.pool.begin().await.unwrap();
        store
            .insert_working_message(
                &mut tx,
                "s",
                "r2",
                "working:r2:fork-cutoff",
                "Earlier progress",
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let mut later_run = queue_history_run("later-run");
        assert!(store
            .followup_consume("s", "next_run", &mut later_run)
            .await
            .unwrap());
        queue_history_message(&store, "pending", "must remain queued only in source", true).await;
        let before = store.followup_queue("s").await.unwrap();
        let selected = request(&store, "working:r2:fork-cutoff", "fork-earlier").await;
        saved(
            store
                .conversation_history(
                    "s",
                    &selected,
                    Some((
                        json!({"id":"earlier-child","agent_id":"shared_default","title":"Fork"}),
                        json!({}),
                        100,
                    )),
                )
                .await
                .unwrap(),
        );
        assert_eq!(store.followup_queue("s").await.unwrap(), before);
        assert!(
            store.followup_queue("earlier-child").await.unwrap()["entries"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let chats = store.chat_snapshot("earlier-child").await.unwrap().0;
        assert_eq!(chats.len(), 5);
        assert!(!json!(chats).to_string().contains("must remain queued"));
        assert!(!json!(store.context("earlier-child").await.unwrap())
            .to_string()
            .contains("admitted after chosen reply"));
        let copied_attachments: i64 =
            sqlx::query_scalar("SELECT count(*) FROM docs WHERE key LIKE 'attachment:%'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(copied_attachments, 2);
    }
    /// Verify combined fork attachments are remapped everywhere while copied deliveries retain no executable queue authority.
    #[tokio::test]
    async fn fork_combined_attachments_remaps_every_section_without_queue_authority() {
        let (root, store) = fixture().await;
        let first = queue_history_message(&store, "first-file", "first input", true).await;
        let second = queue_history_message(&store, "second-file", "second input", true).await;
        let mut batch = queue_history_run("combined-run");
        assert!(store
            .followup_consume("s", "next_run", &mut batch)
            .await
            .unwrap());
        let mut tx = store.pool.begin().await.unwrap();
        store
            .insert_interaction(
                &mut tx,
                "s",
                "combined-run",
                "model:1:0",
                &json!({"type":"message","role":"assistant","content":"Combined answer"}),
            )
            .await
            .unwrap();
        store
            .insert_chat(
                &mut tx,
                "s",
                "combined-run",
                "assistant",
                &json!("Combined answer"),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        batch["status"] = json!("completed");
        store.put("run:combined-run", &batch).await.unwrap();
        let source_queue = store.followup_queue("s").await.unwrap();
        let selected = request(&store, "assistant:combined-run", "fork-combined").await;
        saved(
            store
                .conversation_history(
                    "s",
                    &selected,
                    Some((
                        json!({"id":"combined-child","agent_id":"shared_default","title":"Fork"}),
                        json!({}),
                        100,
                    )),
                )
                .await
                .unwrap(),
        );
        assert_eq!(store.followup_queue("s").await.unwrap(), source_queue);
        let reopened = Store::open(root.path()).await.unwrap();
        let q = reopened.followup_queue("combined-child").await.unwrap();
        assert_eq!(q["entries"].as_array().unwrap().len(), 2);
        let child_context = json!(reopened.context("combined-child").await.unwrap()).to_string();
        for old in [&first, &second] {
            assert!(!child_context.contains(old["attachments"][0]["id"].as_str().unwrap()));
        }
        for e in q["entries"].as_array().unwrap() {
            assert_eq!(e["status"], "delivered");
            for key in ["template", "review", "send_now"] {
                assert!(e.get(key).is_none(), "{key}");
            }
            let aid = e["attachments"][0]["id"].as_str().unwrap();
            assert!(child_context.contains(aid));
            assert!(e["context_content"].as_str().unwrap().contains(aid));
            let attachment = reopened
                .get(&format!("attachment:{aid}"))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(attachment["session_id"], "combined-child");
            assert_eq!(attachment["run_id"], e["id"]);
            assert!(reopened
                .followup_choice(
                    "combined-child",
                    e["id"].as_str(),
                    0,
                    "cannot-requeue",
                    &json!({"choice":"now"})
                )
                .await
                .is_err());
        }
        assert_eq!(
            reopened
                .chat_snapshot("combined-child")
                .await
                .unwrap()
                .0
                .len(),
            7
        );
        let mut forbidden =
            json!({"id":"must-not-run","session_id":"combined-child","status":"queued","input":[]});
        assert!(!reopened
            .followup_consume("combined-child", "next_run", &mut forbidden)
            .await
            .unwrap());
    }
}
