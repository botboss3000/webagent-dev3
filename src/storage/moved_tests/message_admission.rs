//! Tests of `webagent_store_host::message_admission` that need the whole app (root split P2b kept them in the root).
#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use webagent_store_host::message_admission::*;
#[cfg(test)]
mod tests {
    use super::*;
    async fn submitted(store: &Store, sid: &str, id: &str) -> Value {
        if store.account_by_id("admin").await.unwrap().is_none() {
            store
                .create_admin_account("root", "long-hash-placeholder", "generation")
                .await
                .unwrap();
        }
        store
            .put(
                &format!("session:{sid}"),
                &json!({"id":sid,"agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        let run = json!({"id":id,"session_id":sid,"agent_id":"shared_default","status":"queued","generation":"","updated_at":0});
        let message = json!({"role":"user","content":"Rejected coding question","run_id":id});
        let record =
            json!({"id":id,"session_id":sid,"status":"pending_review","run":run,"message":message});
        store
            .atomic_docs_event(
                vec![
                    (format!("manager_review:{id}"), record),
                    (format!("manager_pending:{sid}"), json!({"id":id})),
                    (
                        format!("receipt:message:{sid}:{id}"),
                        json!({"digest":"fixture"}),
                    ),
                ],
                sid,
                "manager_submission",
                &message,
            )
            .await
            .unwrap();
        store.claim_manager_review(id).await.unwrap().unwrap()
    }
    #[tokio::test]
    async fn rejected_message_is_visible_but_never_context_or_run() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let record = submitted(&store, "session", "review").await;
        assert!(store.context("session").await.unwrap().is_empty());
        assert!(store.active_runs().await.unwrap().is_empty());
        assert!(store
            .claim_manager_review("review")
            .await
            .unwrap()
            .is_none());
        assert!(store
            .finish_manager_review(
                &record,
                "unacceptable",
                Some(crate::manager::Verdict::Unacceptable)
            )
            .await
            .unwrap());
        assert!(!store
            .finish_manager_review(
                &record,
                "acceptable",
                Some(crate::manager::Verdict::Acceptable)
            )
            .await
            .unwrap());
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(reopened.chat_snapshot("session").await.unwrap().0.len(), 1);
        assert!(reopened.context("session").await.unwrap().is_empty());
        assert!(reopened.get("run:review").await.unwrap().is_none());
        assert!(reopened
            .get("manager_pending:session")
            .await
            .unwrap()
            .is_none());
        // A later admitted turn cannot pull rejected text into its context.
        reopened
            .atomic_docs_event(
                vec![],
                "session",
                "message",
                &json!({"role":"user","run_id":"next","content":"What sizes do you have?"}),
            )
            .await
            .unwrap();
        let input = reopened.context("session").await.unwrap();
        assert_eq!(input.len(), 1);
        assert_eq!(input[0]["content"], "What sizes do you have?");
    }
    #[tokio::test]
    async fn acceptance_is_atomic_fenced_and_exactly_once() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let record = submitted(&store, "session", "review").await;
        let mut stale = record.clone();
        stale["generation"] = json!("stale");
        assert!(!store
            .finish_manager_review(
                &stale,
                "acceptable",
                Some(crate::manager::Verdict::Acceptable)
            )
            .await
            .unwrap());
        assert!(store
            .finish_manager_review(
                &record,
                "acceptable",
                Some(crate::manager::Verdict::Acceptable)
            )
            .await
            .unwrap());
        assert!(!store
            .finish_manager_review(
                &record,
                "acceptable",
                Some(crate::manager::Verdict::Acceptable)
            )
            .await
            .unwrap());
        assert_eq!(store.chat_snapshot("session").await.unwrap().0.len(), 1);
        assert_eq!(store.context("session").await.unwrap().len(), 1);
        assert_eq!(store.active_runs().await.unwrap().len(), 1);
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM loop_commands WHERE command_id='manager:review'",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(count, 1);
    }
    #[tokio::test]
    async fn review_error_does_not_admit_and_pending_blocks_archive() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let record = submitted(&store, "session", "review").await;
        assert!(store
            .finish_manager_review(&record, "review_error", None)
            .await
            .unwrap());
        assert!(store.context("session").await.unwrap().is_empty());
        assert!(store.get("run:review").await.unwrap().is_none());
    }
    #[tokio::test]
    async fn late_manager_verdict_abort_rolls_back_actual_owner_effects_and_preserves_submission() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let record = submitted(&store, "session", "review").await;
        let before_docs: Vec<(String, Vec<u8>)> =
            sqlx::query_as("SELECT key,value FROM docs ORDER BY key")
                .fetch_all(&store.pool)
                .await
                .unwrap();
        let before_events: Vec<(i64, String, String, Vec<u8>)> =
            sqlx::query_as("SELECT seq,session_id,kind,payload FROM events ORDER BY seq")
                .fetch_all(&store.pool)
                .await
                .unwrap();
        let notifications: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notification_stage")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TRIGGER reject_manager_verdict BEFORE INSERT ON events WHEN NEW.kind='manager_verdict' BEGIN SELECT RAISE(ABORT,'fixture late verdict abort'); END;").execute(&store.pool).await.unwrap();
        assert!(store
            .finish_manager_review(
                &record,
                "acceptable",
                Some(crate::manager::Verdict::Acceptable)
            )
            .await
            .is_err());
        let after_docs: Vec<(String, Vec<u8>)> =
            sqlx::query_as("SELECT key,value FROM docs ORDER BY key")
                .fetch_all(&store.pool)
                .await
                .unwrap();
        assert_eq!(after_docs, before_docs);
        let after_events: Vec<(i64, String, String, Vec<u8>)> =
            sqlx::query_as("SELECT seq,session_id,kind,payload FROM events ORDER BY seq")
                .fetch_all(&store.pool)
                .await
                .unwrap();
        assert_eq!(after_events, before_events);
        assert!(store.context("session").await.unwrap().is_empty());
        assert!(store.active_runs().await.unwrap().is_empty());
        let commands: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM loop_commands WHERE command_id='manager:review'",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(commands, 0);
        assert_eq!(store.chat_snapshot("session").await.unwrap().0.len(), 1);
        sqlx::query("DROP TRIGGER reject_manager_verdict")
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(store
            .finish_manager_review(
                &record,
                "acceptable",
                Some(crate::manager::Verdict::Acceptable)
            )
            .await
            .unwrap());
        assert!(!store
            .finish_manager_review(
                &record,
                "acceptable",
                Some(crate::manager::Verdict::Acceptable)
            )
            .await
            .unwrap());
        let after_notifications: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM notification_stage")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(
            after_notifications, notifications,
            "acceptance must not restage original message notification"
        );
    }
    /// A form the person answered in a message under review, with the panel notes and the stop
    /// reminder that message carried.
    async fn answered_in_review(store: &Store, id: &str) -> String {
        use webagent_person_requests::requests;
        let row = requests::form_row("session", "p1", 1);
        let outside = json!({"kind":"ask","connection_id":"c","way":"a2a"});
        let request = requests::NewRequest {
            id: &row,
            session_id: "session",
            run_id: "asked",
            call_id: "call",
            kind: "form",
            outside: &outside,
            expires_at: None,
            tool: "write_component",
            need: "Fill in the form in the chat.",
        };
        let mut tx = store.pool.begin().await.unwrap();
        requests::open_in(&mut tx, store, &request).await.unwrap();
        tx.commit().await.unwrap();
        for (key, value) in [
            ("panel_notes:session", json!({"notes":["closed since"]})),
            (
                "session_stopped:session",
                json!({"delivered":true,"runs":["x"]}),
            ),
            (
                "base_component:session:p1",
                json!({"id":"p1","session_id":"session","kind":"component","revision":2,
                    "artifact":{"type":"form","lifecycle":{"user_state":"answered",
                        "answer":{"a":1},"message_run_id":id}}}),
            ),
        ] {
            store.put(key, &value).await.unwrap();
        }
        let key = format!("manager_review:{id}");
        let mut review = store.get(&key).await.unwrap().unwrap();
        review["restores"] = json!({"panel":{"key":"base_component:session:p1","lifecycle":{"pinned":true}},
            "form":row,"notes":["closed before"],"stop":true});
        review["run"]["outside"] = outside;
        store.put(&key, &review).await.unwrap();
        row
    }
    async fn form_state(store: &Store, row: &str) -> Option<(String, Option<String>)> {
        sqlx::query_as("SELECT state,resume_run_id FROM person_requests WHERE id=?")
            .bind(row)
            .fetch_optional(&store.pool)
            .await
            .unwrap()
    }
    #[tokio::test]
    async fn a_refused_message_gives_back_the_panel_notes_and_stop_reminder() {
        use webagent_person_requests::requests;
        for (state, verdict) in [
            ("unacceptable", Some(crate::manager::Verdict::Unacceptable)),
            ("review_error", None),
        ] {
            let root = tempfile::tempdir().unwrap();
            let store = Store::open(root.path()).await.unwrap();
            let record = submitted(&store, "session", "review").await;
            let row = answered_in_review(&store, "review").await;
            assert!(store
                .finish_manager_review(&record, state, verdict)
                .await
                .unwrap());
            let get = |key: &'static str| {
                let store = store.clone();
                async move { store.get(key).await.unwrap().unwrap() }
            };
            let panel = get("base_component:session:p1").await;
            assert_eq!(panel["revision"], 3, "open chats redraw a higher revision");
            assert_eq!(panel["artifact"]["lifecycle"], json!({"pinned":true}));
            assert_eq!(
                get("panel_notes:session").await["notes"],
                json!(["closed before", "closed since"])
            );
            assert_eq!(get("session_stopped:session").await["delivered"], false);
            // The outside agent still waits, now for an answer to the panel as shown again.
            assert!(form_state(&store, &row).await.is_none());
            let shown = requests::form_row("session", "p1", 3);
            assert_eq!(
                form_state(&store, &shown).await,
                Some(("waiting".into(), None))
            );
        }
    }
    #[tokio::test]
    async fn a_refusal_leaves_a_panel_the_agent_drew_again() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let record = submitted(&store, "session", "review").await;
        let row = answered_in_review(&store, "review").await;
        let redrawn = json!({"id":"p1","session_id":"session","kind":"component","revision":3,
            "artifact":{"type":"form","lifecycle":{}}});
        store
            .put("base_component:session:p1", &redrawn)
            .await
            .unwrap();
        store
            .finish_manager_review(
                &record,
                "unacceptable",
                Some(crate::manager::Verdict::Unacceptable),
            )
            .await
            .unwrap();
        assert_eq!(
            store
                .get("base_component:session:p1")
                .await
                .unwrap()
                .unwrap(),
            redrawn
        );
        assert_eq!(form_state(&store, &row).await.unwrap().0, "replaced");
    }
    #[tokio::test]
    async fn only_an_accepted_message_settles_the_form_and_becomes_a_request() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let record = submitted(&store, "session", "review").await;
        assert!(store
            .task_requests("session")
            .await
            .unwrap()
            .items
            .is_empty());
        let row = answered_in_review(&store, "review").await;
        store
            .finish_manager_review(
                &record,
                "acceptable",
                Some(crate::manager::Verdict::Acceptable),
            )
            .await
            .unwrap();
        assert_eq!(
            form_state(&store, &row).await,
            Some(("completed".into(), Some("review".into())))
        );
        let run = store.get("run:review").await.unwrap().unwrap();
        assert_eq!(run["outside"]["connection_id"], "c");
        let panel = store
            .get("base_component:session:p1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(panel["artifact"]["lifecycle"]["user_state"], "answered");
        // Another test of this process may have switched the recording off for good.
        let recording =
            crate::store::RECORD_MESSAGE_REQUESTS.load(std::sync::atomic::Ordering::Relaxed);
        if recording {
            let requests = store.task_requests("session").await.unwrap().items;
            assert_eq!(requests.len(), 1);
            assert!(
                requests[0].automated,
                "an outside agent's run is not the person's own words"
            );
        }
    }
}
