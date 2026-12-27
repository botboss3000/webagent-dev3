//! Tests of `webagent_store_host::participation` that need the whole app (root split P2b kept them in the root).
#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use crate::State;
#[allow(unused_imports)]
use webagent_store_host::participation::*;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::participation::ParticipationStoreExt;
    async fn fixture() -> (tempfile::TempDir, Store) {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        for name in ["alice", "bob"] {
            let mut account = store
                .create_user_account(name, "long-hash-placeholder")
                .await
                .unwrap();
            account["user_id"] = json!(name);
            account["status"] = json!("active");
            sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES(?,?,?)")
                .bind(name)
                .bind(format!("alias_{name}"))
                .bind(store.seal(&account).unwrap())
                .execute(&store.app_pool)
                .await
                .unwrap();
            store.for_user(name).await.unwrap();
        }
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        (root, store)
    }
    fn envelope(id: &str, author: &str) -> (Vec<(String, Value)>, Value) {
        let message = json!({"role":"user","content":format!("sentinel-{id}"),"run_id":id,"author_id":author});
        let run = json!({"id":id,"session_id":"s","agent_id":"shared_default","requester_user_id":author,"status":"queued","generation":"","input":[],"context_hydration_pending":true});
        let docs = vec![
            (format!("run:{id}"), run),
            (
                format!("receipt:message:s:{author}:{id}"),
                json!({"digest":id,"result":{"run_id":id}}),
            ),
        ];
        (docs, message)
    }
    /// The person's answer to a form of an outside agent's run ends the request, and the run that
    /// reads it goes on for that agent, also when the answer first waits for its turn.
    #[tokio::test]
    async fn an_answered_form_goes_on_for_the_outside_agent_that_asked() {
        use webagent_person_requests::requests;
        for busy in [false, true] {
            let (_root, store) = fixture().await;
            if busy {
                let (docs, message) = envelope("before", "alice");
                store
                    .admit_shared_message(docs, "s", "message", &message)
                    .await
                    .unwrap();
            }
            let outside = json!({"kind":"ask","connection_id":"c","way":"a2a"});
            let row = requests::form_row("s", "p1", 1);
            let request = requests::NewRequest {
                id: &row,
                session_id: "s",
                run_id: "asked",
                call_id: "call",
                kind: "form",
                outside: &outside,
                expires_at: None,
                tool: "write_component",
                need: "Fill in the form in the chat.",
            };
            let mut tx = store.pool.begin().await.unwrap();
            requests::open_in(&mut tx, &store, &request).await.unwrap();
            tx.commit().await.unwrap();
            let panel = |revision: u64, user_state: Value| {
                json!({"id":"p1","session_id":"s","kind":"component","revision":revision,
                    "artifact":{"lifecycle":{"user_state":user_state}}})
            };
            store
                .put("base_component:s:p1", &panel(1, Value::Null))
                .await
                .unwrap();
            let (mut docs, message) = envelope("answer", "alice");
            docs.push(("base_component:s:p1".into(), panel(2, json!("answered"))));
            let result = store
                .admit_shared_message(docs, "s", "message", &message)
                .await
                .unwrap();
            assert_eq!(result["queued"] == true, busy);
            let (state, resumed): (String, Option<String>) =
                sqlx::query_as("SELECT state,resume_run_id FROM person_requests WHERE id=?")
                    .bind(&row)
                    .fetch_one(&store.pool)
                    .await
                    .unwrap();
            assert_eq!(state, "completed");
            assert_eq!(resumed.as_deref(), Some("answer"));
            let run = if busy {
                let session = store.get("session:s").await.unwrap().unwrap();
                session["message_queue"][0]["docs"][0][1].clone()
            } else {
                store.get("run:answer").await.unwrap().unwrap()
            };
            assert_eq!(run["outside"], outside);
        }
    }
    /// Models and tools may read a shared chat's message only after its review accepted it.
    #[tokio::test]
    async fn a_message_under_review_is_not_readable_yet() {
        let (_root, store) = fixture().await;
        let (docs, message) = envelope("asked", "alice");
        let run = docs[0].1.clone();
        let docs = vec![
            (
                "manager_review:asked".to_owned(),
                json!({"id":"asked","session_id":"s","status":"pending_review","run":run,"message":message}),
            ),
            ("manager_pending:s".to_owned(), json!({"id":"asked"})),
            docs[1].clone(),
        ];
        store
            .admit_shared_message(docs, "s", "manager_submission", &message)
            .await
            .unwrap();
        let readable = |store: Store| async move {
            store.get("message_meta:asked").await.unwrap().unwrap()["context_eligible"] == true
        };
        assert!(!readable(store.clone()).await);
        assert!(
            !json!(store.shared_model_context("s", "alice").await.unwrap())
                .to_string()
                .contains("sentinel-asked")
        );
        let record = store.claim_manager_review("asked").await.unwrap().unwrap();
        store
            .finish_manager_review(
                &record,
                "acceptable",
                Some(crate::manager::Verdict::Acceptable),
            )
            .await
            .unwrap();
        assert!(readable(store).await);
    }
    #[tokio::test]
    async fn eligible_attachment_context_is_shared() {
        let (_root, store) = fixture().await;
        let (docs, mut message) = envelope("attached", "alice");
        message["context_content"] = json!("public message with ACTIVE_ATTACHMENT_SENTINEL");
        store
            .admit_shared_message(docs, "s", "message", &message)
            .await
            .unwrap();
        assert!(
            json!(store.shared_model_context("s", "alice").await.unwrap())
                .to_string()
                .contains("ACTIVE_ATTACHMENT_SENTINEL")
        );
    }
    #[tokio::test]
    async fn participant_context_uses_public_history_without_owner_private_checkpoint() {
        let (_root, store) = fixture().await;
        let (docs, message) = envelope("public", "alice");
        store
            .admit_shared_message(docs, "s", "message", &message)
            .await
            .unwrap();
        let mut session = store.get("session:s").await.unwrap().unwrap();
        session["checkpoint_input"] =
            json!([{"role":"assistant","content":"private-owner-diagnostic-sentinel"}]);
        store.put("session:s", &session).await.unwrap();
        let public = json!(store.shared_model_context("s", "alice").await.unwrap()).to_string();
        assert!(public.contains("sentinel-public"));
        assert!(!public.contains("private-owner-diagnostic-sentinel"));
    }
    #[tokio::test]
    async fn a_message_not_for_the_agent_is_durable_but_never_context_or_recall() {
        let (root, store) = fixture().await;
        let (docs, message) = envelope("private", "alice");
        let result = store
            .admit_shared_message(docs, "s", "human_message", &message)
            .await
            .unwrap();
        assert!(result["run_id"].is_null());
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            reopened.chat_page("s", 0, 50).await.unwrap()["messages"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(reopened.context("s").await.unwrap().is_empty());
        let page = reopened.model_chat_page("s", 0, 50, "alice").await.unwrap();
        assert!(page["messages"][0]["content"].is_null());
        assert!(reopened.get("run:private").await.unwrap().is_none());
    }
    #[tokio::test]
    async fn queue_preserves_authors() {
        let (_root, store) = fixture().await;
        let (docs, message) = envelope("first", "alice");
        store
            .admit_shared_message(docs, "s", "message", &message)
            .await
            .unwrap();
        let (docs, message) = envelope("second", "bob");
        assert_eq!(
            store
                .admit_shared_message(docs, "s", "message", &message)
                .await
                .unwrap()["queued"],
            true
        );
        assert!(store.get("run:second").await.unwrap().is_none());
        assert!(!json!(store.context("s").await.unwrap())
            .to_string()
            .contains("second"));
        assert_eq!(
            store.get("message_meta:second").await.unwrap().unwrap()["author_id"],
            "bob"
        );
    }
    #[tokio::test]
    async fn queue_marker_lists_the_session_until_its_queue_drains() {
        let (_root, store) = fixture().await;
        let (docs, message) = envelope("first", "alice");
        store
            .admit_shared_message(docs, "s", "message", &message)
            .await
            .unwrap();
        let (docs, message) = envelope("second", "bob");
        store
            .admit_shared_message(docs, "s", "message", &message)
            .await
            .unwrap();
        assert!(store.get("message_queued:s").await.unwrap().is_some());
        // A marker whose session is gone is dropped instead of failing the pass.
        store.put("message_queued:gone", &json!({})).await.unwrap();
        // The first run is still going, so the queued message waits.
        store.drain_message_queues().await.unwrap();
        assert!(store.get("run:second").await.unwrap().is_none());
        assert!(store.get("message_queued:s").await.unwrap().is_some());
        assert!(store.get("message_queued:gone").await.unwrap().is_none());
        sqlx::query("UPDATE run_index SET status='completed' WHERE id='first'")
            .execute(&store.pool)
            .await
            .unwrap();
        store.drain_message_queues().await.unwrap();
        assert!(store.get("run:second").await.unwrap().is_some());
        assert!(store.get("message_queued:s").await.unwrap().is_none());
    }
    #[tokio::test]
    async fn first_pass_marks_a_queue_written_before_markers() {
        let (_root, store) = fixture().await;
        let mut session = store.get("session:s").await.unwrap().unwrap();
        session["message_queue"] =
            json!([{"docs":[],"message":{},"kind":"message","generation":99}]);
        store.put("session:s", &session).await.unwrap();
        store.drain_message_queues().await.unwrap();
        // The stale item was dropped and the queue emptied, so no marker is left behind.
        assert_eq!(
            store.get("session:s").await.unwrap().unwrap()["message_queue"],
            json!([])
        );
        assert!(store.get("message_queued:s").await.unwrap().is_none());
    }
    /// A message prepared under an older generation is refused, also in a chat that an older
    /// version left switched off.
    #[tokio::test]
    async fn preparation_generation_fences_admission() {
        let (_root, store) = fixture().await;
        let mut session = store.get("session:s").await.unwrap().unwrap();
        session["participation"] = json!({"active":false,"revision":2,"generation":2});
        store.put("session:s", &session).await.unwrap();
        for (id, author, kind) in [
            ("prepared-inactive", "alice", "human_message"),
            ("prepared-active", "bob", "message"),
        ] {
            let (docs, mut message) = envelope(id, author);
            message["participation_generation"] = json!(1);
            assert_eq!(
                store
                    .admit_shared_message(docs, "s", kind, &message)
                    .await
                    .unwrap_err()
                    .to_string(),
                "Participation revision changed"
            );
        }
        assert!(store.chat_page("s", 0, 50).await.unwrap()["messages"]
            .as_array()
            .unwrap()
            .is_empty());
        assert!(store.context("s").await.unwrap().is_empty());
        assert!(store
            .get("receipt:message:s:alice:prepared-inactive")
            .await
            .unwrap()
            .is_none());
        assert!(store
            .get("receipt:message:s:bob:prepared-active")
            .await
            .unwrap()
            .is_none());
        // A message that is not for the agent stays out of its context.
        let (docs, human) = envelope("legacy-human", "alice");
        assert!(store
            .admit_shared_message(docs, "s", "human_message", &human)
            .await
            .unwrap()["run_id"]
            .is_null());
        assert!(store.context("s").await.unwrap().is_empty());
        assert!(store
            .shared_model_context("s", "alice")
            .await
            .unwrap()
            .is_empty());
    }
    /// The agent answers in a chat an older version left switched off; the generation still
    /// fences a run from before.
    #[tokio::test]
    async fn a_chat_left_switched_off_is_active_and_keeps_its_fence() {
        let (_root, store) = fixture().await;
        let mut session = store.get("session:s").await.unwrap().unwrap();
        session["participation"] = json!({"active":false,"revision":1,"generation":1});
        store.put("session:s", &session).await.unwrap();
        assert_eq!(
            store.participation_state("s").await.unwrap(),
            json!({"active":true,"revision":1,"generation":1})
        );
        for (generation, allowed) in [(1, true), (0, false)] {
            let run = json!({"session_id":"s","participation_generation":generation});
            assert_eq!(store.participation_allows_run(&run).await.unwrap(), allowed);
        }
        let (docs, message) = envelope("answered", "alice");
        let result = store
            .admit_shared_message(docs, "s", "message", &message)
            .await
            .unwrap();
        assert_eq!(result["run_id"], "answered");
        assert!(store.get("run:answered").await.unwrap().is_some());
    }
    /// What a run of a joined person reads of a chat: all of it, the part from joining, or with
    /// an unreadable record only the message they wrote.
    #[tokio::test]
    async fn a_joined_persons_run_reads_only_their_part() {
        let (_root, store) = fixture().await;
        for (id, author) in [("before", "root"), ("theirs", "alice")] {
            let mut tx = store.pool.begin().await.unwrap();
            let text = json!(format!("sentinel-{id}"));
            store
                .insert_chat(&mut tx, "s", id, "user", &text)
                .await
                .unwrap();
            store
                .insert_chat(&mut tx, "s", id, "assistant", &json!(format!("reply-{id}")))
                .await
                .unwrap();
            tx.commit().await.unwrap();
            store
                .put(
                    &format!("message_meta:{id}"),
                    &json!({"author_id":author,"context_eligible":true,"queued":false}),
                )
                .await
                .unwrap();
        }
        let from: i64 = sqlx::query_scalar("SELECT MIN(seq) FROM chat WHERE run_id='theirs'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        let all = [
            "sentinel-before",
            "reply-before",
            "sentinel-theirs",
            "reply-theirs",
        ];
        for (history, context, page) in [
            (None, &all[..], &all[..]),
            (Some(json!({"seq":from,"at":1})), &all[2..], &all[2..]),
            (Some(json!("unreadable")), &all[2..3], &all[..0]),
        ] {
            let mut session = store.get("session:s").await.unwrap().unwrap();
            let mut alice = json!({"name":"Alice","role":"joined","state":"joined"});
            if let Some(history) = &history {
                alice["history_from"] = history.clone();
            }
            session["people"] = json!({"revision":1,"members":{"alice":alice}});
            store.put("session:s", &session).await.unwrap();
            let input = store.shared_model_context("s", "alice").await.unwrap();
            let input: Vec<_> = input.iter().map(|item| item["content"].as_str()).collect();
            assert_eq!(input, context.iter().copied().map(Some).collect::<Vec<_>>());
            let read = store.model_chat_page("s", 0, 50, "alice").await.unwrap();
            let rows = read["messages"].as_array().unwrap();
            assert_eq!(rows.len(), page.len(), "{history:?}");
            for (row, text) in rows.iter().zip(page) {
                assert!(row["content"].as_str().unwrap().contains(text), "{row}");
            }
            for (rid, shown) in [("before", page.len() == 4), ("theirs", !page.is_empty())] {
                let allowed = store.model_message_allowed("s", rid, "alice").await;
                assert_eq!(allowed.unwrap(), shown, "{rid} {history:?}");
            }
            // The owner reads the whole chat whatever others see.
            let owner = store
                .model_chat_page("s", 0, 50, store.current_user_id())
                .await
                .unwrap();
            assert_eq!(owner["messages"].as_array().unwrap().len(), 4);
        }
    }
}

#[cfg(test)]
mod dispatch_work_tests {
    use super::*;
    use crate::store::participation::ParticipationStoreExt;

    /// P1: the scheduler's plain read counts each record its follow-up tick and message-queue
    /// drain act on (a queued-message marker, a follow-up ledger, a staged background notice),
    /// and an account whose sessions this process has not yet scanned for queues older than
    /// markers; with none of them, and for a delivered notice's receipt, it finds nothing.
    #[tokio::test]
    async fn queued_messages_followup_ledgers_and_notices_are_dispatch_work() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        assert!(store.dispatch_work_pending().await.unwrap());
        store.drain_message_queues().await.unwrap();
        assert!(!store.dispatch_work_pending().await.unwrap());
        for key in [
            "message_queued:s",
            "followup_queue:s",
            "background_notice:s:tool:t",
        ] {
            store.put(key, &json!({})).await.unwrap();
            assert!(store.dispatch_work_pending().await.unwrap(), "{key}");
            store.delete(key).await.unwrap();
            assert!(!store.dispatch_work_pending().await.unwrap(), "{key}");
        }
        store
            .put("receipt:background_notice:tool:t", &json!({}))
            .await
            .unwrap();
        assert!(!store.dispatch_work_pending().await.unwrap());
    }
}

#[cfg(test)]
mod dispatch_work_table_tests {
    use super::*;
    use crate::store::session::FollowupQueueStoreExt;

    /// The storage crate's `dispatch_work` triggers name the same key prefixes the chat
    /// writers use.
    #[test]
    fn dispatch_work_prefixes_match_the_writers() {
        assert_eq!(webagent_storage::dispatch_work::MESSAGE_QUEUED, QUEUED);
        assert_eq!(
            webagent_storage::dispatch_work::NOTICE,
            webagent_chat::messaging::NOTICE_PREFIX
        );
        assert_eq!(
            webagent_storage::dispatch_work::LEDGER,
            webagent_chat::followup::LEDGER_PREFIX
        );
    }

    /// Every ledger write goes through the host's `queue_write_tx`, which keeps the ledger's
    /// row in the same transaction: present while an entry waits, gone once all are done.
    #[tokio::test]
    async fn the_ledger_writer_keeps_its_dispatch_work_row() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        let ledger_rows = || async {
            sqlx::query_scalar::<_, String>(
                "SELECT key FROM dispatch_work WHERE kind='followup' ORDER BY key",
            )
            .fetch_all(&store.pool)
            .await
            .unwrap()
        };
        for (status, expected) in [
            ("pending", vec!["followup_queue:s".to_owned()]),
            ("delivered", vec![]),
        ] {
            let mut q = json!({"schema_version":1,"session_id":"s","revision":0,"held":false,
                "entries":[{"id":"e","status":status}]});
            let mut tx = store.pool.begin().await.unwrap();
            store.queue_write_tx(&mut tx, &mut q).await.unwrap();
            tx.commit().await.unwrap();
            assert_eq!(ledger_rows().await, expected, "{status}");
        }
    }
}
