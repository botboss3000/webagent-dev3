//! Tests of `webagent_store_host::followup_queue` that need the whole app (root split P2b kept them in the root).
#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use webagent_store_host::followup_queue::*;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::participation::ParticipationStoreExt;
    use crate::store::session::ChatSessionStoreExt;
    use crate::store::session::FollowupQueueStoreExt;
    async fn fixture() -> (tempfile::TempDir, Store) {
        let root = tempfile::tempdir().unwrap();
        let s = Store::open(root.path()).await.unwrap();
        s.create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        s.put(
            "session:s",
            &json!({"id":"s","agent_id":"shared_default","status":"active"}),
        )
        .await
        .unwrap();
        (root, s)
    }
    fn entry(id: &str, text: &str, choice: &str) -> Value {
        json!({"id":id,"message_id":format!("user:{id}"),"session_id":"s","agent_id":"shared_default","revision":0,"status":"pending","review_status":"acceptable","choice":choice,"content":text,"context_content":text,"attachments":[]})
    }
    async fn submit(s: &Store, id: &str, text: &str, choice: &str) {
        s.followup_submit(
            "s",
            entry(id, text, choice),
            vec![],
            id,
            id,
            &json!({"submission_id":id}),
        )
        .await
        .unwrap();
    }
    fn run(id: &str) -> Value {
        json!({"id":id,"session_id":"s","status":"queued","generation":"","input":[],"updated_at":1,"run_revision":0})
    }
    #[tokio::test]
    async fn combined_delivery_survives_reopen_without_duplicate_bubbles() {
        let (root, s) = fixture().await;
        submit(&s, "a", "first", "steer").await;
        submit(&s, "b", "second", "steer").await;
        let reopened = Store::open(root.path()).await.unwrap();
        let mut r = run("batch");
        assert!(reopened
            .followup_consume("s", "next_run", &mut r)
            .await
            .unwrap());
        assert!(!reopened
            .followup_consume("s", "next_run", &mut r)
            .await
            .unwrap());
        let context = reopened.context("s").await.unwrap();
        assert_eq!(context.len(), 1);
        assert_eq!(context[0]["content"], "first\n\nsecond");
        let (chat, _) = reopened.chat_snapshot("s").await.unwrap();
        assert_eq!(chat.len(), 2);
        let q = reopened.followup_queue("s").await.unwrap();
        assert!(q["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["consuming_run_id"] == "batch" && e["status"] == "delivered"));
    }
    #[tokio::test]
    async fn cancellation_cas_retry_and_request_conflicts() {
        let (_root, s) = fixture().await;
        submit(&s, "a", "first", "steer").await;
        let b = json!({"choice":"cancel"});
        let first = s
            .followup_choice("s", Some("a"), 0, "request", &b)
            .await
            .unwrap();
        assert_eq!(
            s.followup_choice("s", Some("a"), 0, "request", &b)
                .await
                .unwrap(),
            first
        );
        for retired in ["steer", "queue", "interrupt"] {
            assert!(s
                .followup_choice("s", Some("a"), 0, retired, &json!({"choice":retired}))
                .await
                .is_err());
        }
        let mut r = run("batch");
        assert!(!s.followup_consume("s", "next_run", &mut r).await.unwrap());
        assert!(s.context("s").await.unwrap().is_empty());
    }
    /// Auto-plus (docs/auto-plus.md): only a message the person typed starts a task; a
    /// background notice continues the current one, even when it starts a new run whose
    /// template was prepared as a typed message.
    #[tokio::test]
    async fn a_notice_starting_a_run_does_not_start_an_auto_plus_task() {
        let (_root, s) = fixture().await;
        let mut notice = entry("n", "build ended", "steer");
        notice["platform_notice"] = json!({"label":"Background update","notices":[]});
        s.followup_submit("s", notice, vec![], "n", "n", &json!({"submission_id":"n"}))
            .await
            .unwrap();
        let mut r = run("from-notice");
        r["auto_plus"] = json!({"typed_request":"from-notice","audit":true});
        assert!(s.followup_consume("s", "next_run", &mut r).await.unwrap());
        assert!(r["auto_plus"]["typed_request"].is_null());
        assert_eq!(r["auto_plus"]["audit"], true, "only the request changes");
    }
    #[tokio::test]
    async fn a_message_typed_while_a_run_works_starts_an_auto_plus_task() {
        let (_root, s) = fixture().await;
        let mut live = run("active");
        live["status"] = json!("running");
        live["auto_plus"] = json!({"typed_request":"m0"});
        s.put("run:active", &live).await.unwrap();
        submit(&s, "t", "also fix the docs", "steer").await;
        assert!(s.followup_consume("s", "steer", &mut live).await.unwrap());
        assert_eq!(live["auto_plus"]["typed_request"], "t");
    }
    #[tokio::test]
    async fn steering_fences_terminal_and_preserves_private_input() {
        let (_root, s) = fixture().await;
        let mut r = run("active");
        r["status"] = json!("running");
        s.put("run:active", &r).await.unwrap();
        submit(&s, "a", "steer", "steer").await;
        let mut completed = r.clone();
        completed["status"] = json!("completed");
        assert!(s
            .save_run(
                &mut completed,
                "model_output",
                &json!({"terminal_text":"late","output":[]})
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("Pending followup"));
        r["input"] = json!([{"role":"assistant","content":"private work"}]);
        assert!(s.followup_consume("s", "steer", &mut r).await.unwrap());
        assert_eq!(r["input"][0]["content"], "private work");
        let framed = r["input"][1]["content"].as_str().unwrap();
        assert!(framed.contains("while you were working") && framed.contains("\nsteer\n"));
        assert!(!s.followup_consume("s", "steer", &mut r).await.unwrap());
    }
    #[tokio::test]
    async fn send_now_marks_a_ready_steer_and_rejects_retired_choices() {
        let (_root, s) = fixture().await;
        submit(&s, "a", "now please", "steer").await;
        submit(&s, "b", "under review", "steer").await;
        assert!(s
            .followup_review_cas("s", "b", 0, "reviewing", None)
            .await
            .unwrap());
        let shown = s
            .followup_choice("s", Some("a"), 0, "now", &json!({"choice":"now"}))
            .await
            .unwrap();
        assert_eq!(shown["queue"][0]["send_now"], true);
        let q = s.followup_queue("s").await.unwrap();
        assert_eq!(
            (&q["entries"][0]["choice"], &q["entries"][0]["status"]),
            (&json!("steer"), &json!("pending"))
        );
        // Only a ready message can be forced; retired choices are refused outright.
        assert!(s
            .followup_choice("s", Some("b"), 1, "now-b", &json!({"choice":"now"}))
            .await
            .is_err());
        for retired in ["queue", "interrupt"] {
            assert!(s
                .followup_choice("s", Some("a"), 1, retired, &json!({"choice":retired}))
                .await
                .is_err());
        }
        // A forced steer still joins the running run at its next consumption.
        let mut live = run("live");
        live["status"] = json!("running");
        s.put("run:live", &live).await.unwrap();
        assert!(s.followup_consume("s", "steer", &mut live).await.unwrap());
        let framed = live["input"][0]["content"].as_str().unwrap();
        assert!(framed.contains("while you were working") && framed.contains("\nnow please\n"));
    }
    #[tokio::test]
    async fn releasing_a_hold_needs_its_own_reason() {
        let (_root, s) = fixture().await;
        s.followup_hold("s", "Recovery").await.unwrap();
        s.followup_release_hold("s", "Other").await.unwrap();
        assert_eq!(s.followup_queue("s").await.unwrap()["held"], true);
        s.followup_release_hold("s", "Recovery").await.unwrap();
        let q = s.followup_queue("s").await.unwrap();
        assert_eq!(
            (q["held"].clone(), q["reason"].clone()),
            (json!(false), Value::Null)
        );
    }
    #[tokio::test]
    async fn review_cancellation_wins_and_queue_is_encrypted() {
        let (root, s) = fixture().await;
        submit(&s, "a", "private fixture", "steer").await;
        s.followup_choice("s", Some("a"), 0, "cancel", &json!({"choice":"cancel"}))
            .await
            .unwrap();
        assert!(!s
            .followup_review_cas(
                "s",
                "a",
                1,
                "pending",
                Some(&json!({"status":"acceptable"}))
            )
            .await
            .unwrap());
        let raw: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='followup_queue:s'")
                .fetch_one(&s.pool)
                .await
                .unwrap();
        assert!(serde_json::from_slice::<Value>(&raw).is_err());
        assert_eq!(
            Store::open(root.path())
                .await
                .unwrap()
                .followup_queue("s")
                .await
                .unwrap()["entries"][0]["status"],
            "cancelled"
        );
    }
    #[tokio::test]
    async fn resume_records_terminal_parent_and_lease_takeover_rejects_steering() {
        let (_root, s) = fixture().await;
        let mut stopped = run("stopped");
        stopped["status"] = json!("cancelled");
        s.put("run:stopped", &stopped).await.unwrap();
        submit(&s, "a", "later", "steer").await;
        s.followup_hold("s", "Stopped").await.unwrap();
        let q = s.followup_queue("s").await.unwrap();
        s.followup_choice(
            "s",
            None,
            q["revision"].as_u64().unwrap(),
            "resume",
            &json!({}),
        )
        .await
        .unwrap();
        let q = s.followup_queue("s").await.unwrap();
        assert_eq!(q["held"], false);
        assert_eq!(q["resumed_after_run_id"], "stopped");
        let mut live = run("live");
        live["status"] = json!("running");
        live["lease_epoch"] = json!(1);
        live["lease_owner"] = json!("loop-one");
        s.put("run:live", &live).await.unwrap();
        submit(&s, "b", "steer", "steer").await;
        sqlx::query("UPDATE run_index SET lease_epoch=2,lease_owner='loop-two',lease_expires_at=strftime('%s','now')+30 WHERE id='live'").execute(&s.pool).await.unwrap();
        assert!(s.followup_consume("s", "steer", &mut live).await.is_err());
        assert_eq!(
            s.followup_queue("s").await.unwrap()["entries"][1]["status"],
            "pending"
        );
    }
    #[tokio::test]
    async fn followup_queue_lifecycle_cancels_choices_and_deletes_receipts() {
        let (root, s) = fixture().await;
        s.session_read_summary("s").await.unwrap();
        for id in ["queue", "steer", "later"] {
            submit(&s, id, id, "steer").await;
        }
        submit(&s, "review", "pending review", "steer").await;
        assert!(s
            .followup_review_cas("s", "review", 0, "reviewing", None)
            .await
            .unwrap());
        s.followup_hold("s", "Run stopped").await.unwrap();
        s.put("message_attachments:queue", &json!([{"id":"attachment"}]))
            .await
            .unwrap();
        s.followup_choice("s", Some("steer"), 0, "choose", &json!({"choice":"now"}))
            .await
            .unwrap();
        let metadata = s.session_read_summary("s").await.unwrap();
        let revision = metadata["metadata_revision"].as_u64().unwrap();
        let body = crate::store::session::SessionLifecycle {
            client_request_id: "delete".into(),
            expected_revision: revision,
        };
        assert!(matches!(
            s.lifecycle_session("s", &body, false).await.unwrap(),
            crate::store::session::SessionPatchOutcome::Saved(_)
        ));
        let reopened = Store::open(root.path()).await.unwrap();
        let q = reopened.followup_queue("s").await.unwrap();
        assert_eq!(q["held"], false);
        assert!(q["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["status"] == "cancelled" && e["choice"] == "cancel"));
        let body = crate::store::session::SessionLifecycle {
            client_request_id: "unarchive".into(),
            expected_revision: revision + 1,
        };
        reopened.lifecycle_session("s", &body, true).await.unwrap();
        assert!(!reopened
            .followup_review_cas(
                "s",
                "review",
                1,
                "pending",
                Some(&json!({"status":"acceptable"}))
            )
            .await
            .unwrap());
        assert!(reopened
            .followup_choice(
                "s",
                Some("queue"),
                0,
                "late-choice",
                &json!({"choice":"now"})
            )
            .await
            .is_err());
        let mut next = run("must-not-replay");
        assert!(!reopened
            .followup_consume("s", "next_run", &mut next)
            .await
            .unwrap());
        assert!(reopened.context("s").await.unwrap().is_empty());
        let body = crate::store::session::SessionLifecycle {
            client_request_id: "delete-again".into(),
            expected_revision: revision + 2,
        };
        reopened.lifecycle_session("s", &body, false).await.unwrap();
        let body = crate::store::session::SessionLifecycle {
            client_request_id: "delete".into(),
            expected_revision: revision + 3,
        };
        reopened.delete_session("s", &body).await.unwrap();
        assert!(reopened
            .get("receipt:queue:s:choose")
            .await
            .unwrap()
            .is_none());
        assert!(reopened
            .get("message_attachments:queue")
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn malformed_queue_fails_closed() {
        let (_root, s) = fixture().await;
        s.put(
            "followup_queue:s",
            &json!({"schema_version":2,"session_id":"s","entries":null}),
        )
        .await
        .unwrap();
        assert!(s
            .followup_queue("s")
            .await
            .unwrap_err()
            .to_string()
            .contains("unsupported"));
    }

    #[tokio::test]
    async fn private_queued_text_stays_excluded_after_deactivation_and_reactivation() {
        let (_root, s) = fixture().await;
        submit(&s, "private-sentinel", "PRIVATE-QUEUED-SENTINEL", "steer").await;
        assert!(!s
            .model_message_allowed("s", "private-sentinel")
            .await
            .unwrap());
        assert!(s.shared_model_context("s").await.unwrap().is_empty());
        s.set_participation("s", s.current_user_id(), false, 0, "off")
            .await
            .unwrap();
        assert_eq!(
            s.followup_queue("s").await.unwrap()["entries"][0]["status"],
            "cancelled"
        );
        s.set_participation("s", s.current_user_id(), true, 1, "on")
            .await
            .unwrap();
        assert!(!s
            .model_message_allowed("s", "private-sentinel")
            .await
            .unwrap());
        assert!(s.shared_model_context("s").await.unwrap().is_empty());
        assert!(s.model_chat_page("s", 0, 50).await.unwrap()["messages"][0]["content"].is_null());
        assert!(s.context("s").await.unwrap().is_empty());
    }
}
