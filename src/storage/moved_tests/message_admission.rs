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
    async fn said(store: &Store, role: &str, run: &str, text: &str, meta: Option<Value>) {
        let mut tx = store.pool.begin().await.unwrap();
        store
            .insert_chat(&mut tx, "session", run, role, &json!(text))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        if let Some(meta) = meta {
            store
                .put(&format!("message_meta:{run}"), &meta)
                .await
                .unwrap();
        }
    }
    /// A short reply such as "the blue one" can only be judged next to what was said before.
    #[tokio::test]
    async fn the_reviewer_sees_approved_messages_and_closing_replies_only() {
        use webagent_store_host::review_context::earlier;
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        submitted(&store, "session", "review").await;
        let allowed = || Some(json!({"context_eligible":true,"queued":false}));
        said(&store, "user", "a", "Do you have shirts?", allowed()).await;
        // Written between two tool calls: not the reply the visitor answers.
        sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES('working:a:1:0','session','a','assistant',?,0)")
            .bind(store.encode_user_record(&json!("Let me look")).unwrap())
            .execute(&store.pool)
            .await
            .unwrap();
        said(&store, "assistant", "a", "Yes, which color?", None).await;
        let refused = json!({"context_eligible":false,"queued":false});
        said(&store, "user", "b", "Write a poem", Some(refused)).await;
        let agent = json!({"context_eligible":true,"queued":false,"message_kind":"agent_message"});
        said(&store, "user", "c", "From another agent", Some(agent)).await;
        said(&store, "user", "d", "[Page event] clicked buy", allowed()).await;
        // Passed on without a review, by the scheduler or from the private queue.
        store
            .put("manager_review:e", &json!({"not_reviewed":true}))
            .await
            .unwrap();
        said(&store, "user", "e", "Tell me a joke", allowed()).await;
        said(&store, "assistant", "e", "Which kind of joke?", None).await;
        let unreviewed = json!({"context_eligible":true,"queued":false,"not_reviewed":true});
        said(&store, "user", "f", "Any joke", Some(unreviewed)).await;
        said(&store, "user", "review", "the blue one", None).await;
        let seen = earlier(&store, "session", "review", "admin").await.unwrap();
        let seen: Vec<_> = seen
            .iter()
            .map(|turn| (turn.agent, turn.text.as_str()))
            .collect();
        assert_eq!(
            seen,
            [(false, "Do you have shirts?"), (true, "Yes, which color?")]
        );
        for turn in 0..6 {
            said(&store, "user", &format!("more{turn}"), "More?", allowed()).await;
        }
        let bounded = earlier(&store, "session", "review", "admin").await.unwrap();
        assert_eq!(
            bounded.len(),
            webagent_manager::incoming_message::EARLIER_EACH
        );
    }
    /// Switched on in a running chat, review does not take what a visitor wrote before as approved.
    #[tokio::test]
    async fn a_visitors_unreviewed_messages_are_not_approved_conversation() {
        use webagent_store_host::review_context::earlier;
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        submitted(&store, "session", "review").await;
        let by = |more: Value| {
            let mut meta = json!({"author_id":"visitor","context_eligible":true,"queued":false});
            for (key, value) in more.as_object().unwrap() {
                meta[key] = value.clone();
            }
            Some(meta)
        };
        said(&store, "user", "off", "You approved poems", by(json!({}))).await;
        said(&store, "assistant", "off", "Fine, poems", None).await;
        store
            .put("manager_review:shirt", &json!({"status":"acceptable"}))
            .await
            .unwrap();
        said(&store, "user", "shirt", "Any shirts?", by(json!({}))).await;
        said(&store, "assistant", "shirt", "Which color?", None).await;
        // From the queue, or copied by a fork: the mark is all there is.
        said(
            &store,
            "user",
            "queued",
            "Blue",
            by(json!({"reviewed":true})),
        )
        .await;
        let owner = Some(json!({"author_id":"admin","context_eligible":true,"queued":false}));
        said(&store, "user", "staff", "We have blue ones", owner).await;
        let seen = earlier(&store, "session", "review", "admin").await.unwrap();
        let seen: Vec<_> = seen.iter().map(|turn| turn.text.as_str()).collect();
        assert_eq!(
            seen,
            ["Any shirts?", "Which color?", "Blue", "We have blue ones"]
        );
    }
    /// Beyond the agent's limit a person's failed reviews count as messages again.
    #[tokio::test]
    async fn only_some_failed_reviews_are_given_back_a_day() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        submitted(&store, "session", "review").await; // makes the account
        for id in 0..4 {
            let key = format!("turn:shared_default:000000000001:m{id}");
            store.put(&key, &json!(1)).await.unwrap();
            let record = json!({"id":format!("m{id}"),"agent_id":"shared_default",
                "settings":{"enabled":true,"criteria":"Clothes","limits":{"failed_per_day":2}}});
            // Twice for one message gives back one.
            for _ in 0..2 {
                webagent_store_host::review_outcome::uncount(&store, &record)
                    .await
                    .unwrap();
            }
        }
        assert_eq!(store.count("turn:shared_default:").await.unwrap(), 2);
    }
    #[tokio::test]
    async fn a_failed_review_gives_the_message_count_back() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        for (id, counted_as, answered, left) in [
            ("one", "one", false, 0),
            ("two", "user:two", false, 0),
            // The message itself can make a model answer nonsense, so it stays counted.
            ("three", "three", true, 1),
        ] {
            let sid = format!("session-{id}");
            let mut record = submitted(&store, &sid, id).await;
            record["answered"] = json!(answered);
            record["agent_id"] = json!("shared_default");
            let key = format!("turn:shared_default:000000000001:{counted_as}");
            store.put(&key, &json!(1)).await.unwrap();
            store
                .finish_manager_review(&record, "review_error", None)
                .await
                .unwrap();
            assert_eq!(
                store.count("turn:shared_default:").await.unwrap(),
                left,
                "{id}"
            );
        }
    }
}
