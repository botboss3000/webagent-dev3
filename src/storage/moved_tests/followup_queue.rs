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
    /// The answer an outside agent waits for starts a run of its own, marked as that agent's; a
    /// message the person typed before it waits for the next step.
    #[tokio::test]
    async fn an_answer_for_an_outside_agent_starts_its_own_run() {
        use webagent_person_requests::requests;
        let (_root, s) = fixture().await;
        let outside = json!({"kind":"ask","connection_id":"c","way":"a2a"});
        let request = requests::NewRequest {
            id: "row",
            session_id: "s",
            run_id: "asked",
            call_id: "call",
            kind: "credential",
            outside: &outside,
            expires_at: None,
            tool: "request_credential",
            need: "Enter the credential example.",
        };
        let mut tx = s.pool.begin().await.unwrap();
        assert!(requests::open_in(&mut tx, &s, &request).await.unwrap());
        tx.commit().await.unwrap();
        submit(&s, "typed", "hello", "steer").await;
        let mut notice = entry("n", "stored", "steer");
        notice["platform_notice"] = json!({"label":"Background update","notices":[]});
        notice["request_rows"] = json!(["row"]);
        s.followup_submit("s", notice, vec![], "n", "n", &json!({"submission_id":"n"}))
            .await
            .unwrap();
        let mut r = run("goes-on");
        assert!(s.followup_consume("s", "next_run", &mut r).await.unwrap());
        assert_eq!(r["outside"], outside);
        let resumed: Option<String> =
            sqlx::query_scalar("SELECT resume_run_id FROM person_requests WHERE id='row'")
                .fetch_one(&s.pool)
                .await
                .unwrap();
        assert_eq!(resumed.as_deref(), Some("goes-on"));
        let q = s.followup_queue("s").await.unwrap();
        let waiting: Vec<&Value> = q["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["status"] == "pending")
            .collect();
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0]["id"], "typed");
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
    /// The person's answer to a request goes on with the steps of the run that asked, so asking
    /// again and again gets no more steps than one message has; a typed message starts afresh.
    #[tokio::test]
    async fn an_answered_request_goes_on_with_the_steps_of_the_run_that_asked() {
        for typed in [false, true] {
            let (_root, s) = fixture().await;
            let mut asked = run("asked");
            asked["status"] = json!("completed");
            asked["turns"] = json!(7);
            s.put("run:asked", &asked).await.unwrap();
            let mut notice = entry("n", "the person entered it", "steer");
            notice["platform_notice"] = json!({"label":"Background update","notices":[]});
            notice["asked_by_runs"] = json!(["asked", "gone", null]);
            s.followup_submit("s", notice, vec![], "n", "n", &json!({"submission_id":"n"}))
                .await
                .unwrap();
            if typed {
                submit(&s, "t", "and one more thing", "steer").await;
            }
            let mut r = run("next");
            r["turns"] = json!(0);
            assert!(s.followup_consume("s", "next_run", &mut r).await.unwrap());
            assert_eq!(r["turns"], if typed { 0 } else { 7 });
            assert_eq!(r["model_turn"], if typed { Value::Null } else { json!(0) });
        }
    }
    /// One run may leave many forms open: the runs their answers start share its steps, also when
    /// one of those runs asks again, and requests of an unknown run share one count.
    #[tokio::test]
    async fn answers_to_many_requests_share_the_steps_of_one_message() {
        let (_root, s) = fixture().await;
        let mut asked = run("asked");
        asked["status"] = json!("completed");
        asked["turns"] = json!(5);
        asked["clock_started"] = json!(100);
        asked["updated_at"] = json!(130);
        s.put("run:asked", &asked).await.unwrap();
        // (run that asked, steps the new run starts with); each new run then takes 10 steps.
        for (n, (by, start)) in [
            ("asked", 5),
            ("asked", 15),
            ("next1", 25),
            ("gone", 0),
            ("gone", 10),
            ("asked", 35),
        ]
        .into_iter()
        .enumerate()
        {
            let id = format!("n{n}");
            let mut notice = entry(&id, "closed", "steer");
            notice["platform_notice"] = json!({"label":"Background update","notices":[]});
            notice["asked_by_runs"] = json!([by]);
            s.followup_submit("s", notice, vec![], &id, &id, &json!({"submission_id":id}))
                .await
                .unwrap();
            let mut r = run(&format!("next{n}"));
            r["turns"] = json!(0);
            assert!(s.followup_consume("s", "next_run", &mut r).await.unwrap());
            assert_eq!(r["turns"], start, "request {n}");
            if n == 0 {
                let used = webagent_host_core::now() - r["clock_started"].as_u64().unwrap();
                assert!((30..60).contains(&used), "{used}");
            }
            r["turns"] = json!(start + 10);
            r["status"] = json!("completed");
            s.put(&format!("run:next{n}"), &r).await.unwrap();
            sqlx::query("UPDATE run_index SET status='completed' WHERE session_id='s'")
                .execute(&s.pool)
                .await
                .unwrap();
        }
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
    /// A queued message passed on without a review, and the reply to it, are not what a later
    /// review reads as approved; the next run's reply is.
    #[tokio::test]
    async fn a_reply_to_an_unreviewed_queued_message_is_not_approved_conversation() {
        let (_root, s) = fixture().await;
        for (id, unreviewed) in [("joke", true), ("shirts", false)] {
            let mut e = entry(id, id, "steer");
            e["review"] = json!({"not_reviewed":unreviewed});
            s.followup_submit("s", e, vec![], id, id, &json!({"submission_id":id}))
                .await
                .unwrap();
            let mut r = run(&format!("run-{id}"));
            // A run made from the one before it.
            r["read_unreviewed"] = json!(true);
            assert!(s.followup_consume("s", "next_run", &mut r).await.unwrap());
            let mut tx = s.pool.begin().await.unwrap();
            let reply = json!(format!("about {id}"));
            s.insert_chat(&mut tx, "s", &format!("run-{id}"), "assistant", &reply)
                .await
                .unwrap();
            tx.commit().await.unwrap();
            sqlx::query("UPDATE run_index SET status='completed' WHERE session_id='s'")
                .execute(&s.pool)
                .await
                .unwrap();
        }
        let seen = webagent_store_host::review_context::earlier(&s, "s", "new")
            .await
            .unwrap();
        let seen: Vec<_> = seen.iter().map(|turn| turn.text.as_str()).collect();
        assert_eq!(seen, ["shirts", "about shirts"]);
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
    /// A queued message whose review refuses it or fails ends there, gives its panel back, and the
    /// chat whose agent sent it is told, because no run ever starts to report.
    #[tokio::test]
    async fn a_refused_queued_message_ends_and_tells_its_sender() {
        for (review_status, told) in [
            ("unacceptable", "not_accepted"),
            ("review_error", "review_failed"),
        ] {
            let (_root, s) = fixture().await;
            let mut e = entry("a", "off topic", "steer");
            e["status"] = json!("reviewing");
            e["review_status"] = json!("pending_review");
            e["review"] = json!({"id":"a","status":"pending_review","restores":{
                "panel":{"key":"base_component:s:p1","lifecycle":null},"notes":null,"stop":false}});
            e["agent_message"] = json!({"source_session_id":"sender"});
            let answered = json!({"id":"p1","session_id":"s","kind":"component","revision":2,
                "artifact":{"lifecycle":{"user_state":"answered","message_run_id":"a"}}});
            s.followup_submit(
                "s",
                e.clone(),
                vec![("base_component:s:p1".into(), answered)],
                "a",
                "a",
                &json!({"submission_id":"a"}),
            )
            .await
            .unwrap();
            assert!(s.task_requests("s").await.unwrap().items.is_empty());
            let mut review = e["review"].clone();
            review["status"] = json!(review_status);
            assert!(s
                .followup_review_cas("s", "a", 0, "rejected", Some(&review))
                .await
                .unwrap());
            let panel = s.get("base_component:s:p1").await.unwrap().unwrap();
            assert!(panel["artifact"]["lifecycle"].is_null());
            assert_eq!(panel["revision"], 3);
            let notices = s
                .list(webagent_chat::messaging::NOTICE_PREFIX)
                .await
                .unwrap();
            assert_eq!(notices.len(), 1);
            assert_eq!(notices[0]["session_id"], "sender");
            assert_eq!(notices[0]["child_session_id"], "s");
            assert_eq!(notices[0]["status"], told);
            let q = s.followup_queue("s").await.unwrap();
            assert!(webagent_chat::followup::idle_ledger(&q));
        }
    }
    /// Cancelling a chat's whole queue (archive, deactivation, Stop and undo) gives back what a
    /// message still under review used up, and an accepted one's answer stands.
    #[tokio::test]
    async fn cancelling_the_queue_gives_back_only_undecided_messages() {
        for (status, given_back) in [("reviewing", true), ("acceptable", false)] {
            let (_root, s) = fixture().await;
            let mut e = entry("a", "answer", "steer");
            e["status"] = json!("reviewing");
            e["review_status"] = json!(status);
            e["review"] = json!({"id":"a","status":status,"restores":{
                "panel":{"key":"base_component:s:p1","lifecycle":null},"notes":["closed"],"stop":true}});
            let answered = json!({"id":"p1","session_id":"s","kind":"component","revision":2,
                "artifact":{"lifecycle":{"user_state":"answered","message_run_id":"a"}}});
            let docs = vec![
                ("base_component:s:p1".into(), answered),
                ("session_stopped:s".into(), json!({"delivered":true})),
            ];
            s.followup_submit("s", e, docs, "a", "a", &json!({"submission_id":"a"}))
                .await
                .unwrap();
            let mut tx = s.pool.begin().await.unwrap();
            s.cancel_session_followups(&mut tx, "s").await.unwrap();
            tx.commit().await.unwrap();
            let q = s.followup_queue("s").await.unwrap();
            assert_eq!(q["entries"][0]["status"], "cancelled");
            let panel = s.get("base_component:s:p1").await.unwrap().unwrap();
            assert_eq!(
                panel["artifact"]["lifecycle"]["user_state"].is_null(),
                given_back
            );
            let stop = s.get("session_stopped:s").await.unwrap().unwrap();
            assert_eq!(stop["delivered"] == false, given_back);
            assert_eq!(s.get("panel_notes:s").await.unwrap().is_some(), given_back);
        }
    }
}
