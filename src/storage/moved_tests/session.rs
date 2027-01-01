//! Tests of `webagent_store_host::session` that need the whole app (root split P2b kept them in the root).
#[allow(unused_imports)]
use super::*;
use webagent_store_host::naming::SessionNamingStoreExt;
#[allow(unused_imports)]
use webagent_store_host::session::*;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::session::ChatSessionStoreExt;

    /// Build a typed session metadata request with an explicit retry identity and expected revision.
    fn patch(
        request: &str,
        revision: u64,
        title: Option<&str>,
        pinned: Option<bool>,
    ) -> SessionPatch {
        SessionPatch {
            client_request_id: request.into(),
            expected_revision: revision,
            title: title.map(str::to_owned),
            pinned,
            settled: None,
            flag_dismissed: None,
            flag_run_id: None,
        }
    }

    /// Build a typed archive/unarchive/delete request for lifecycle assertions.
    fn lifecycle(request: &str, revision: u64) -> SessionLifecycle {
        SessionLifecycle {
            client_request_id: request.into(),
            expected_revision: revision,
        }
    }

    /// Archive then permanently delete `sid` through the user's lifecycle requests.
    async fn delete_through_lifecycle(store: &Store, sid: &str) {
        let archived = store
            .lifecycle_session(sid, &lifecycle(&format!("archive-{sid}"), 0), false)
            .await
            .unwrap();
        assert!(matches!(archived, SessionPatchOutcome::Saved(_)));
        let deleted = store
            .delete_session(sid, &lifecycle(&format!("delete-{sid}"), 1))
            .await
            .unwrap();
        assert!(matches!(deleted, SessionPatchOutcome::Saved(_)));
    }

    /// The decrypting count every caller used before B6 (`list("session:")`).
    async fn decrypting_count(store: &Store) -> usize {
        store
            .list("session:")
            .await
            .unwrap()
            .iter()
            // No agent "agent-b" is registered: its chats cannot be opened, so they don't count (#918).
            .filter(|s| s["status"] != "deleted" && s["agent_id"] != "agent-b")
            .count()
    }

    /// B6: the plain session facts give the same counts, drafts and sub-agent lists as the
    /// decrypted records, for active, archived, deleted, shared, Main Chat, silent and child
    /// sessions, also after the records change from another store (another process).
    #[tokio::test]
    async fn session_facts_answer_like_the_decrypted_records() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let other = Store::open(root.path()).await.unwrap();
        let session = |id: &str, extra: Value| {
            let mut value = json!({"id":id,"agent_id":"shared_default","title":"t","created_at":100,
                "auto_naming":{"stage":"awaiting_message"}});
            value
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            value
        };
        for (id, extra) in [
            ("a-draft-old", json!({"created_at":50})),
            ("b-draft-new", json!({"created_at":200})),
            ("c-draft-tie", json!({"created_at":200})),
            ("d-named", json!({"auto_naming":{"stage":"done"}})),
            (
                "e-main",
                json!({"main_chat":true,"main_chat_agent_id":"shared_default"}),
            ),
            ("f-silent", json!({"module_silent":true})),
            ("g-child", json!({"parent_session_id":"d-named"})),
            ("h-plain", json!({})),
            ("i-other-agent", json!({"agent_id":"agent-b"})),
            ("j-to-archive", json!({})),
            ("k-to-delete", json!({})),
        ] {
            store
                .put(&format!("session:{id}"), &session(id, extra))
                .await
                .unwrap();
        }
        // No `status` at all: counted, as before.
        store
            .put("session:l-bare", &json!({"id":"l-bare"}))
            .await
            .unwrap();
        store
            .lifecycle_session("j-to-archive", &lifecycle("archive-j", 0), false)
            .await
            .unwrap();
        delete_through_lifecycle(&store, "k-to-delete").await;

        let check = |label: &'static str| {
            let store = &store;
            async move {
                assert_eq!(
                    store.live_session_count().await.unwrap(),
                    decrypting_count(store).await,
                    "{label}"
                );
                for agent in ["shared_default", "agent-b", "nobody"] {
                    assert_eq!(
                        store.reusable_draft_session(agent).await.unwrap(),
                        store
                            .reusable_draft_session_decrypting(agent)
                            .await
                            .unwrap(),
                        "{label} {agent}"
                    );
                }
                let children = store.spawn_child_sessions("d-named").await.unwrap();
                let expected: Vec<Value> = store
                    .list("session:")
                    .await
                    .unwrap()
                    .into_iter()
                    .filter(|s| {
                        s["parent_session_id"] == "d-named"
                            && matches!(s["status"].as_str(), Some("active" | "archived"))
                    })
                    .collect();
                assert_eq!(children, expected, "{label}");
            }
        };
        check("first read").await;
        // Not counted: the deleted chat, and the chat of agent-b, which doesn't exist here.
        assert_eq!(store.live_session_count().await.unwrap(), 10);
        assert_eq!(
            store
                .reusable_draft_session("shared_default")
                .await
                .unwrap()
                .unwrap()["id"],
            "b-draft-new"
        );
        check("from stored facts").await;
        // Another process changes records: the stored facts are stale and read again.
        other
            .put(
                "session:b-draft-new",
                &session("b-draft-new", json!({"auto_naming":{"stage":"done"}})),
            )
            .await
            .unwrap();
        other
            .lifecycle_session("g-child", &lifecycle("archive-g", 0), false)
            .await
            .unwrap();
        delete_through_lifecycle(&other, "l-bare").await;
        check("after another process wrote").await;
        assert_eq!(store.live_session_count().await.unwrap(), 9);
        assert_eq!(
            store
                .reusable_draft_session("shared_default")
                .await
                .unwrap()
                .unwrap()["id"],
            "c-draft-tie"
        );
        // A message makes the draft used.
        let mut tx = store.pool.begin().await.unwrap();
        store
            .insert_chat(&mut tx, "c-draft-tie", "r1", "user", &json!("hi"))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        check("after a message").await;
    }

    /// Hidden Chat designer sessions (docs/designer-agent.md): never counted, listed or reused as a draft, and the
    /// expiry pass erases those 24 hours old, permanently, without touching the message counters.
    #[tokio::test]
    async fn hidden_sessions_stay_unlisted_and_expire_after_a_day_keeping_limits() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let now = 10 * 86_400_i64;
        // The hidden ones as the Chat designer makes them; "plain" is an ordinary chat.
        let session = |id: &str, created: i64, hidden: bool| {
            if hidden {
                json!({"id":id,"agent_id":"designer","status":"active","title":"t","created_at":created,
                    "auto_naming":{"stage":"awaiting_message"},"designer_hidden":true,
                    "designer_target":"mine","conversation_privacy":"private"})
            } else {
                json!({"id":id,"agent_id":"shared_default","status":"active","created_at":created})
            }
        };
        for (id, created, hidden) in [
            ("old-hidden", now - 86_400, true),
            ("new-hidden", now - 600, true),
            ("plain", now - 90_000, false),
        ] {
            store
                .put(&format!("session:{id}"), &session(id, created, hidden))
                .await
                .unwrap();
        }
        let mut tx = store.pool.begin().await.unwrap();
        for sid in ["old-hidden", "new-hidden", "plain"] {
            // One run per session: a run id names one run, so a second session reusing it stores nothing.
            store
                .insert_chat(&mut tx, sid, &format!("run-{sid}"), "user", &json!("hi"))
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        // A hidden session raises no notification (so no push, unread count or sound); an ordinary one does.
        let mut tx = store.pool.begin().await.unwrap();
        for sid in ["new-hidden", "plain"] {
            store
                .stage_notification(
                    &mut tx,
                    &format!("created:{sid}"),
                    "session.created",
                    sid,
                    None,
                    None,
                )
                .await
                .unwrap();
            let run = json!({"id": format!("run-{sid}"), "session_id": sid, "status": "failed"});
            store.stage_run_notification(&mut tx, &run).await.unwrap();
        }
        tx.commit().await.unwrap();
        store.relay_notifications().await.unwrap();
        let page = store.notification_page(0, 200).await.unwrap().to_string();
        assert!(
            page.contains("plain"),
            "the ordinary session is notified: {page}"
        );
        assert!(
            !page.contains("new-hidden"),
            "the hidden one is not: {page}"
        );
        // A hidden session is never named, so its first message queues no naming work.
        let mut tx = store.pool.begin().await.unwrap();
        store
            .begin_session_naming(
                &mut tx,
                "new-hidden",
                "run-new-hidden",
                &json!({"content": "make it blue"}),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let named = store.get("session:new-hidden").await.unwrap().unwrap();
        assert_eq!(
            named["auto_naming"]["stage"], "awaiting_message",
            "no naming is started"
        );
        assert_eq!(named["title"], "t", "the title stays as made");
        assert!(store
            .get("session_naming:new-hidden")
            .await
            .unwrap()
            .is_none());
        let turn = format!("turn:designer:{:012}:m1", now - 100);
        store.put(&turn, &json!(now - 100)).await.unwrap();

        assert_eq!(
            store.live_session_count().await.unwrap(),
            1,
            "hidden ones never count"
        );
        {
            use webagent_store_host::session_messaging::SessionMessagingStoreExt;
            let mut connection = store.pool.acquire().await.unwrap();
            assert_eq!(
                store.live_session_count_on(&mut connection).await.unwrap(),
                1,
                "nor in the count an agent-started session and a fork use"
            );
        }
        let listed: Vec<Value> = store.ordered_visible_sessions_status(false).await.unwrap();
        let ids: Vec<&str> = listed.iter().filter_map(|s| s["id"].as_str()).collect();
        assert_eq!(ids, vec!["plain"], "hidden ones are never listed");
        let all: Vec<Value> = store.ordered_sessions_status(false).await.unwrap();
        assert!(
            all.iter().all(|s| s["id"] == "plain"),
            "nor in the full list"
        );
        assert!(store
            .reusable_draft_session("designer")
            .await
            .unwrap()
            .is_none());

        let next = store.expire_hidden_sessions(now).await.unwrap();
        assert_eq!(
            next,
            Some(now - 600 + 86_400),
            "the next one is due a day after it was made"
        );
        assert!(
            store.get("session:old-hidden").await.unwrap().is_none(),
            "erased permanently"
        );
        assert!(store.get("session:new-hidden").await.unwrap().is_some());
        assert!(store.get("session:plain").await.unwrap().is_some());
        assert_eq!(
            store.get(&turn).await.unwrap(),
            Some(json!(now - 100)),
            "limits are not given back"
        );
        assert_eq!(
            store.expire_hidden_sessions(now + 86_400).await.unwrap(),
            None
        );
        assert!(store.get("session:new-hidden").await.unwrap().is_none());
    }

    /// B6: deletion decrypts each document once and then decides ownership from the recorded
    /// plain ids; a later deletion still removes a document recorded during an earlier one,
    /// and a document rewritten since is decrypted again.
    #[tokio::test]
    async fn deletion_uses_recorded_owners_and_rereads_changed_documents() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        for sid in ["x", "y", "z"] {
            store
                .put(&format!("session:{sid}"), &json!({"id":sid}))
                .await
                .unwrap();
        }
        store
            .put(
                "reply_attachments:rx",
                &json!({"session_id":"x","files":[]}),
            )
            .await
            .unwrap();
        store
            .put(
                "reply_attachments:rz",
                &json!({"session_id":"z","files":[]}),
            )
            .await
            .unwrap();
        store
            .put(
                "reply_attachments:ry",
                &json!({"result":{"session":{"id":"y"}}}),
            )
            .await
            .unwrap();
        store
            .put("reply_attachments:rn", &json!({"session_id":"nobody"}))
            .await
            .unwrap();
        delete_through_lifecycle(&store, "x").await;
        assert!(store.get("reply_attachments:rx").await.unwrap().is_none());
        let recorded: i64 = sqlx::query_scalar("SELECT count(*) FROM doc_owner WHERE key IN ('reply_attachments:rz','reply_attachments:ry','reply_attachments:rn')")
            .fetch_one(&store.pool).await.unwrap();
        let keys: Vec<String> = sqlx::query_scalar("SELECT key FROM doc_owner")
            .fetch_all(&store.pool)
            .await
            .unwrap();
        assert_eq!(recorded, 3, "{keys:?}");
        // Rewritten since the first deletion: the recorded owners are dropped and re-read.
        store
            .put(
                "reply_attachments:rz",
                &json!({"session_id":"y","files":[]}),
            )
            .await
            .unwrap();
        let recorded: i64 =
            sqlx::query_scalar("SELECT count(*) FROM doc_owner WHERE key='reply_attachments:rz'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(recorded, 0);
        delete_through_lifecycle(&store, "y").await;
        assert!(store.get("reply_attachments:ry").await.unwrap().is_none());
        assert!(store.get("reply_attachments:rz").await.unwrap().is_none());
        assert!(store.get("reply_attachments:rn").await.unwrap().is_some());
        assert_eq!(store.get("session:z").await.unwrap().unwrap()["id"], "z");
    }

    /// The owners are read before the deletion takes its locks. A record written after that is
    /// erased too, and so is a run that left the index, with its recovery input. A record that
    /// can't be read stops the deletion instead of being left behind.
    #[tokio::test]
    async fn deletion_erases_records_written_after_the_owners_were_read() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        for sid in ["x", "other"] {
            store
                .put(&format!("session:{sid}"), &json!({"id":sid}))
                .await
                .unwrap();
        }
        for (key, value) in [
            ("reply_attachments:early", json!({"session_id":"x"})),
            ("reply_attachments:moved", json!({"session_id":"other"})),
            ("reply_attachments:kept", json!({"session_id":"other"})),
            ("run:undone", json!({"id":"undone","session_id":"x"})),
            ("run:kept", json!({"id":"kept","session_id":"other"})),
        ] {
            store.put(key, &value).await.unwrap();
        }
        sqlx::query("DELETE FROM run_index WHERE id='undone'")
            .execute(&store.pool)
            .await
            .unwrap();
        for run in ["undone", "kept"] {
            sqlx::query("INSERT INTO recovery_input(run_id,ordinal,item) VALUES(?,99,x'00')")
                .bind(run)
                .execute(&store.pool)
                .await
                .unwrap();
        }
        store
            .lifecycle_session("x", &lifecycle("archive-x", 0), false)
            .await
            .unwrap();
        store.record_missing_owners().await.unwrap();
        let missing: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM docs WHERE key NOT IN (SELECT key FROM doc_owner)",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(missing, 0);
        // Another chat's run is not read again: this one can't be, and the deletion goes on.
        let mut connection = store.pool.acquire().await.unwrap();
        sqlx::query("UPDATE docs SET value=x'00' WHERE key='run:kept'")
            .execute(&mut *connection)
            .await
            .unwrap();
        webagent_storage::revisions::record_document_owners(
            &mut connection,
            "run:kept",
            r#"{"s":["other"]}"#,
        )
        .await
        .unwrap();
        drop(connection);
        // Written in between: a new record and one that now belongs to the chat.
        for key in ["reply_attachments:late", "reply_attachments:moved"] {
            store.put(key, &json!({"session_id":"x"})).await.unwrap();
        }
        // An unreadable record may be the chat's: nothing is deleted.
        sqlx::query("INSERT INTO docs(key,value) VALUES('reply_attachments:broken',x'00')")
            .execute(&store.pool)
            .await
            .unwrap();
        store.record_missing_owners().await.unwrap();
        assert!(store
            .delete_session("x", &lifecycle("delete-broken", 1))
            .await
            .is_err());
        assert!(store
            .get("reply_attachments:early")
            .await
            .unwrap()
            .is_some());
        sqlx::query("DELETE FROM docs WHERE key='reply_attachments:broken'")
            .execute(&store.pool)
            .await
            .unwrap();
        for key in ["reply_attachments:late", "reply_attachments:moved"] {
            store
                .put(key, &json!({"session_id":"x","again":true}))
                .await
                .unwrap();
        }
        assert!(matches!(
            store
                .delete_session("x", &lifecycle("delete-x", 1))
                .await
                .unwrap(),
            SessionPatchOutcome::Saved(_)
        ));
        let left: Vec<String> = sqlx::query_scalar(
            "SELECT key FROM docs WHERE key LIKE 'reply_attachments:%' OR key LIKE 'run:%' ORDER BY key",
        )
        .fetch_all(&store.pool)
        .await
        .unwrap();
        assert_eq!(left, ["reply_attachments:kept", "run:kept"]);
        let inputs: Vec<String> =
            sqlx::query_scalar("SELECT run_id FROM recovery_input WHERE ordinal=99")
                .fetch_all(&store.pool)
                .await
                .unwrap();
        assert_eq!(inputs, vec!["kept".to_owned()]);
    }

    /// #599: deleting a chat of an account that has a chat deleted longer ago than the
    /// retention time ends (it used to wait for the lock it held itself), and that older
    /// chat's leftovers stay.
    #[tokio::test]
    async fn deleting_a_chat_ends_when_an_old_deleted_chat_is_past_its_retention() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        for sid in ["old", "new"] {
            store
                .put(&format!("session:{sid}"), &json!({"id":sid,"title":"t"}))
                .await
                .unwrap();
        }
        delete_through_lifecycle(&store, "old").await;
        // Record its facts, then date the deletion far past any retention time.
        store.session_facts().await.unwrap();
        let dated =
            sqlx::query("UPDATE session_index SET deleted_since=1 WHERE deleted_since IS NOT NULL")
                .execute(&store.pool)
                .await
                .unwrap();
        assert_eq!(dated.rows_affected(), 1);
        tokio::time::timeout(
            std::time::Duration::from_secs(20),
            delete_through_lifecycle(&store, "new"),
        )
        .await
        .expect("the deletion ends");
        assert_eq!(
            store.get("session:old").await.unwrap().unwrap()["status"],
            "deleted"
        );
        // The account's lock is free again.
        tokio::time::timeout(
            std::time::Duration::from_secs(20),
            store.put("session:next", &json!({"id":"next","title":"t"})),
        )
        .await
        .expect("the account can write")
        .unwrap();
    }

    /// B6: a kept decrypted session record is never used after another process changed it:
    /// a removed record and the archive made by a second store are noticed by the next read, by
    /// the run's chat check and by the active-session check inside a write transaction, exactly
    /// as without the copy.
    #[tokio::test]
    async fn kept_session_records_notice_another_process_archive_and_removal() {
        let root = tempfile::tempdir().unwrap();
        let loop_store = Store::open(root.path()).await.unwrap();
        let api_store = Store::open(root.path()).await.unwrap();
        loop_store
            .put("session:s", &json!({"id":"s"}))
            .await
            .unwrap();
        // Read twice: the second read is answered from the kept copy.
        for _ in 0..2 {
            assert_eq!(
                loop_store.get("session:s").await.unwrap().unwrap()["status"],
                "active"
            );
        }
        let run = json!({"id":"r","session_id":"s"});
        let mut tx = loop_store.pool.begin().await.unwrap();
        webagent_chat::shared::require_chat_in(&loop_store, &mut tx, &run)
            .await
            .unwrap();
        tx.rollback().await.unwrap();
        // The other process removes the record.
        sqlx::query("DELETE FROM docs WHERE key='session:s'")
            .execute(&api_store.pool)
            .await
            .unwrap();
        let mut tx = loop_store.pool.begin().await.unwrap();
        assert!(
            webagent_chat::shared::require_chat_in(&loop_store, &mut tx, &run)
                .await
                .is_err()
        );
        tx.rollback().await.unwrap();
        // Then writes it again and archives it.
        api_store
            .put("session:s", &json!({"id":"s"}))
            .await
            .unwrap();
        api_store
            .lifecycle_session("s", &lifecycle("archive", 0), false)
            .await
            .unwrap();
        assert_eq!(
            loop_store.get("session:s").await.unwrap().unwrap()["status"],
            "archived"
        );
        let mut tx = loop_store.pool.begin().await.unwrap();
        assert!(loop_store
            .require_active_session(&mut tx, "s")
            .await
            .is_err());
        tx.rollback().await.unwrap();
        // A write inside a transaction that rolls back is never kept.
        let mut tx = loop_store.pool.begin().await.unwrap();
        loop_store
            .write_document(
                &mut tx,
                "session:s",
                &json!({"id":"s","b6_probe":"rolled back"}),
            )
            .await
            .unwrap();
        assert_eq!(
            loop_store
                .session_record_in(&mut tx, "s")
                .await
                .unwrap()
                .unwrap()["b6_probe"],
            "rolled back"
        );
        tx.rollback().await.unwrap();
        assert_ne!(
            loop_store.get("session:s").await.unwrap().unwrap()["b6_probe"],
            "rolled back"
        );
    }

    /// Verify statistics pagination omits private context while retaining unknown usage accounting.
    #[tokio::test]
    async fn session_statistics_are_bounded_private_and_preserve_unknown_usage() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:a",
                &json!({"id":"a","title":"First","checkpoint_input":["private"]}),
            )
            .await
            .unwrap();
        store
            .put("session:b", &json!({"id":"b","title":"Second"}))
            .await
            .unwrap();
        store.put("session_usage:a", &json!({"input_tokens":7,"output_tokens":3,"reported_calls":1,"unreported_calls":1,"known_cost_usd":0.0,"unknown_cost_calls":1,"private":"secret"})).await.unwrap();
        let mut tx = store.pool.begin().await.unwrap();
        store
            .insert_chat(&mut tx, "a", "r", "assistant", &json!("secret content"))
            .await
            .unwrap();
        store
            .insert_chat(&mut tx, "b", "r2", "user", &json!("other content"))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let (first, next) = store.session_statistics_page(false, 0, 1).await.unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(next, Some(1));
        assert_eq!(first[0]["id"], "a");
        assert_eq!(first[0]["message_count"], 1);
        assert!(first[0]["last_public_seq"].as_u64().unwrap() > 0);
        assert_eq!(first[0]["usage"]["input_tokens"], 7);
        assert_eq!(first[0]["usage"]["unknown_cost_calls"], 1);
        assert!(!serde_json::to_string(&first).unwrap().contains("secret"));
        assert!(first[0].get("checkpoint_input").is_none());
        let (second, next) = store.session_statistics_page(false, 1, 1).await.unwrap();
        assert_eq!(next, None);
        assert!(second[0]["usage"].is_null());
        assert_eq!(second[0]["message_count"], 1);
        assert!(store
            .session_statistics_page(true, 0, 100)
            .await
            .unwrap()
            .0
            .is_empty());
    }

    /// Verify untouched conversations stay out of the visible list while Main Chat remains.
    #[tokio::test]
    async fn visible_listing_omits_untouched_conversations() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        for (id, main) in [("empty", false), ("used", false), ("main", true)] {
            store
                .put(
                    &format!("session:{id}"),
                    &json!({"id":id,"agent_id":"a","main_chat":main,"main_chat_agent_id":"a"}),
                )
                .await
                .unwrap();
        }
        let mut tx = store.pool.begin().await.unwrap();
        store
            .insert_chat(&mut tx, "used", "r", "user", &json!("hello"))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        store
            .put(
                "session:archived-empty",
                &json!({"id":"archived-empty","status":"archived","agent_id":"a"}),
            )
            .await
            .unwrap();
        let listed = store.ordered_visible_sessions_status(false).await.unwrap();
        let ids: Vec<_> = listed.iter().map(|s| s["id"].as_str().unwrap()).collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&"used"));
        assert!(ids.contains(&"main"));
        let archived = store.ordered_visible_sessions_status(true).await.unwrap();
        assert!(archived.iter().any(|s| s["id"] == "archived-empty"));
    }

    /// Verify archive/unarchive preserves history and metadata and old receipts cannot repeat an effect after restart.
    #[tokio::test]
    async fn lifecycle_preserves_history_metadata_retries_and_restart() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store.put("session:s", &json!({"id":"s","title":"Keep me","pinned":true,"created_at":100,"checkpoint_input":["keep"],"checkpoint_through":42})).await.unwrap();
        let mut tx = store.pool.begin().await.unwrap();
        store
            .insert_chat(&mut tx, "s", "r", "assistant", &json!("history"))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let history = store.chat_snapshot("s").await.unwrap();
        let stale = store.get("session:s").await.unwrap().unwrap();
        let SessionPatchOutcome::Saved(result) = store
            .lifecycle_session("s", &lifecycle("delete", 0), false)
            .await
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(result["session"]["status"], "archived");
        assert_eq!(result["session"]["metadata_revision"], 1);
        assert!(store.ordered_sessions().await.unwrap().is_empty());
        assert_eq!(store.ordered_sessions_status(true).await.unwrap().len(), 1);
        assert_eq!(store.chat_snapshot("s").await.unwrap(), history);
        store.put("session:s", &stale).await.unwrap();
        assert_eq!(
            store.get("session:s").await.unwrap().unwrap()["status"],
            "archived"
        );
        let SessionPatchOutcome::Saved(retry) = store
            .lifecycle_session("s", &lifecycle("delete", 0), false)
            .await
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(result, retry);
        assert!(matches!(
            store
                .lifecycle_session("s", &lifecycle("delete", 0), true)
                .await
                .unwrap(),
            SessionPatchOutcome::Conflict(_)
        ));
        assert!(matches!(
            store
                .lifecycle_session("s", &lifecycle("unarchive-stale", 0), true)
                .await
                .unwrap(),
            SessionPatchOutcome::Conflict(_)
        ));
        assert!(matches!(
            store
                .lifecycle_session("missing", &lifecycle("missing", 0), false)
                .await
                .unwrap(),
            SessionPatchOutcome::NotFound
        ));
        assert!(matches!(
            store
                .lifecycle_session("s", &lifecycle(" ", 1), true)
                .await
                .unwrap(),
            SessionPatchOutcome::Invalid(_)
        ));
        let resumed = Store::open(root.path()).await.unwrap();
        let SessionPatchOutcome::Saved(unarchived) = resumed
            .lifecycle_session("s", &lifecycle("unarchive", 1), true)
            .await
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(unarchived["session"]["status"], "active");
        assert!(unarchived["session"]["archived_at"].is_null());
        for field in ["title", "pinned", "last_active_at", "created_at"] {
            assert_eq!(unarchived["session"][field], stale[field]);
        }
        let saved = resumed.get("session:s").await.unwrap().unwrap();
        assert_eq!(saved["checkpoint_input"], stale["checkpoint_input"]);
        assert_eq!(saved["checkpoint_through"], 42);
        assert_eq!(resumed.chat_snapshot("s").await.unwrap(), history);
        let raw: Vec<u8> = sqlx::query_scalar(
            "SELECT value FROM docs WHERE key='receipt:session:lifecycle:s:delete'",
        )
        .fetch_one(&resumed.pool)
        .await
        .unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("Keep me"));
        // Retrying an old delete after unarchive returns its receipt, not a new deletion.
        resumed
            .lifecycle_session("s", &lifecycle("delete", 0), false)
            .await
            .unwrap();
        assert_eq!(
            resumed.get("session:s").await.unwrap().unwrap()["status"],
            "active"
        );
    }

    /// Verify delete removes conversation-owned private records and selections without touching another session or reviving work.
    #[tokio::test]
    async fn delete_erases_private_data_without_reviving_work_or_other_sessions() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","title":"Private title"}),
            )
            .await
            .unwrap();
        store
            .put("session:other", &json!({"id":"other"}))
            .await
            .unwrap();
        store.put("run:r",&json!({"id":"r","session_id":"s","status":"queued","input":[{"role":"user","content":"private"}]})).await.unwrap();
        store
            .put(
                "attachment:a",
                &json!({"id":"a","session_id":"s","bytes":3}),
            )
            .await
            .unwrap();
        store
            .put("attachment_quota", &json!({"bytes":8}))
            .await
            .unwrap();
        store
            .put(
                "reply_attachments:r",
                &json!({"session_id":"s","files":[{"id":"a"}]}),
            )
            .await
            .unwrap();
        store
            .put(
                "reply_attachments:other-run",
                &json!({"session_id":"other","files":[]}),
            )
            .await
            .unwrap();
        store
            .put(
                "session_context_assets:s",
                &json!({"version":1,"session_id":"s","scopes":{}}),
            )
            .await
            .unwrap();
        let mut tx = store.pool.begin().await.unwrap();
        store
            .write_document(
                &mut tx,
                "receipt:base:s:r:call",
                &json!({"output":{"artifact":"private checkpoint"}}),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert!(matches!(
            store
                .delete_session("s", &lifecycle("delete", 0))
                .await
                .unwrap(),
            SessionPatchOutcome::Conflict(_)
        ));
        store
            .lifecycle_session("s", &lifecycle("archive", 0), false)
            .await
            .unwrap();
        assert!(store
            .get("session_context_assets:s")
            .await
            .unwrap()
            .is_some());
        let receipt = lifecycle("delete", 1);
        assert!(matches!(
            store.delete_session("s", &receipt).await.unwrap(),
            SessionPatchOutcome::Saved(_)
        ));
        assert!(matches!(
            store.delete_session("s", &receipt).await.unwrap(),
            SessionPatchOutcome::Saved(_)
        ));
        assert!(matches!(
            store
                .lifecycle_session("s", &lifecycle("unarchive", 2), true)
                .await
                .unwrap(),
            SessionPatchOutcome::NotFound
        ));
        assert!(store.get("run:r").await.unwrap().is_none());
        assert!(store.get("attachment:a").await.unwrap().is_none());
        assert!(store.get("reply_attachments:r").await.unwrap().is_none());
        assert!(store
            .get("reply_attachments:other-run")
            .await
            .unwrap()
            .is_some());
        assert!(store
            .get("session_context_assets:s")
            .await
            .unwrap()
            .is_none());
        let base_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key='receipt:base:s:r:call'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(base_count, 0);
        assert_eq!(
            store.get("attachment_quota").await.unwrap().unwrap()["bytes"],
            5
        );
        assert_eq!(
            store.get("session:other").await.unwrap().unwrap()["status"],
            "active"
        );
        assert!(store
            .ordered_sessions_status(true)
            .await
            .unwrap()
            .is_empty());
        let tombstone = store.get("session:s").await.unwrap().unwrap();
        assert_eq!(tombstone["status"], "deleted");
        assert!(!tombstone.to_string().contains("Private title"));
        assert!(store
            .put("session:s", &json!({"id":"s","status":"active"}))
            .await
            .is_err());
        assert!(store
            .put(
                "run:late",
                &json!({"id":"late","session_id":"s","status":"queued"})
            )
            .await
            .is_err());
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM recovery_input WHERE run_id='r'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(count, 0);
        let reopened = Store::open(root.path()).await.unwrap();
        assert!(!reopened.session_available("s").await.unwrap());
    }

    /// Verify archive cancels session runs/tasks/reviews and rejects late publication even after unarchive.
    #[tokio::test]
    async fn archive_cancels_owned_work_and_fences_late_writers() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        store.put("session:s", &json!({"id":"s"})).await.unwrap();
        store
            .put("session:other", &json!({"id":"other"}))
            .await
            .unwrap();
        store.put("run:r",&json!({"id":"r","session_id":"s","status":"queued","generation":"","lease_epoch":0,"run_revision":0})).await.unwrap();
        let mut run = store.get("run:r").await.unwrap().unwrap();
        assert!(store
            .claim_run(&mut run, "owner", "generation")
            .await
            .unwrap());
        store
            .put(
                "run:other",
                &json!({"id":"other","session_id":"other","status":"queued"}),
            )
            .await
            .unwrap();
        let task =
            json!({"id":"bg","user_id":"admin","session_id":"s","status":"running","revision":0});
        assert!(store.background_cas(&task, None).await.unwrap());
        store
            .put(
                "manager_review:review",
                &json!({"id":"review","session_id":"s","status":"reviewing","generation":"before"}),
            )
            .await
            .unwrap();
        store
            .put("manager_pending:s", &json!({"id":"review"}))
            .await
            .unwrap();
        assert!(matches!(
            store
                .lifecycle_session("s", &lifecycle("delete", 0), false)
                .await
                .unwrap(),
            SessionPatchOutcome::Saved(_)
        ));
        assert_eq!(
            store.get("run:r").await.unwrap().unwrap()["status"],
            "cancelled"
        );
        assert_eq!(
            store.get("run:other").await.unwrap().unwrap()["status"],
            "queued"
        );
        assert_eq!(
            store.background_get("bg").await.unwrap().unwrap()["status"],
            "cancelled"
        );
        assert!(store.get("manager_pending:s").await.unwrap().is_none());
        assert_eq!(
            store.get("manager_review:review").await.unwrap().unwrap()["status"],
            "cancelled"
        );
        assert!(!store
            .renew_run_lease("r", "generation", "owner", 1)
            .await
            .unwrap());
        run["status"] = json!("completed");
        assert!(store
            .save_run(
                &mut run,
                "model_output",
                &json!({"output":[],"terminal_text":"late"})
            )
            .await
            .is_err());
        store
            .lifecycle_session("s", &lifecycle("unarchive", 1), true)
            .await
            .unwrap();
        assert!(store
            .active_runs()
            .await
            .unwrap()
            .iter()
            .all(|r| r["session_id"] != "s"));
        assert!(!store.background_cas(&task, Some(0)).await.unwrap());
    }

    /// Verify lifecycle cancellation handles unknown future nonterminal states and receipt failure rolls back all effects.
    #[tokio::test]
    async fn lifecycle_cancels_all_nonterminal_states_and_rolls_back_receipt_failure() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store.put("session:s", &json!({"id":"s"})).await.unwrap();
        for (i, status) in [
            "queued",
            "running",
            "waiting_approval",
            "waiting_recovery",
            "stopped",
            "unknown_future_state",
        ]
        .iter()
        .enumerate()
        {
            let sid = format!("state-{i}");
            let rid = format!("state-run-{i}");
            store
                .put(&format!("session:{sid}"), &json!({"id":sid}))
                .await
                .unwrap();
            store
                .put(
                    &format!("run:{rid}"),
                    &json!({"id":rid,"session_id":sid,"status":status}),
                )
                .await
                .unwrap();
            assert!(
                matches!(
                    store
                        .lifecycle_session(&sid, &lifecycle("delete", 0), false)
                        .await
                        .unwrap(),
                    SessionPatchOutcome::Saved(_)
                ),
                "{status}"
            );
            assert_eq!(
                store.get(&format!("run:{rid}")).await.unwrap().unwrap()["status"],
                "cancelled"
            );
        }
        store
            .put(
                "run:r",
                &json!({"id":"r","session_id":"s","status":"completed"}),
            )
            .await
            .unwrap();
        sqlx::query("CREATE TRIGGER reject_lifecycle BEFORE INSERT ON docs WHEN NEW.key LIKE 'receipt:session:lifecycle:%' BEGIN SELECT RAISE(ABORT,'receipt failure'); END").execute(&store.pool).await.unwrap();
        assert!(store
            .lifecycle_session("s", &lifecycle("delete", 0), false)
            .await
            .is_err());
        assert_eq!(
            store.get("session:s").await.unwrap().unwrap()["status"],
            "active"
        );
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM events WHERE kind='session_archived' AND session_id='s'",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(count, 0);
        sqlx::query("DROP TRIGGER reject_lifecycle")
            .execute(&store.pool)
            .await
            .unwrap();
        store
            .lifecycle_session("s", &lifecycle("delete", 0), false)
            .await
            .unwrap();
        assert!(store
            .put(
                "run:new",
                &json!({"id":"new","session_id":"s","status":"queued"})
            )
            .await
            .unwrap_err()
            .downcast_ref::<ArchivedSession>()
            .is_some());
        let mut run = store.get("run:r").await.unwrap().unwrap();
        run["status"] = json!("queued");
        assert!(store
            .save_run_override(&mut run, "resumed", &json!({}))
            .await
            .unwrap_err()
            .downcast_ref::<ArchivedSession>()
            .is_some());
        assert!(store
            .atomic_docs_event(
                vec![],
                "s",
                "message",
                &json!({"role":"user","run_id":"new","content":"blocked"})
            )
            .await
            .unwrap_err()
            .downcast_ref::<ArchivedSession>()
            .is_some());
        assert!(store.chat_snapshot("s").await.unwrap().0.is_empty());
    }

    /// Verify the one-time conversion renames former recycling-bin status, timestamp and events.
    #[tokio::test]
    async fn legacy_recycled_sessions_convert_to_archived_once() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        // Legacy documents bypass put, which rejects the retired status.
        let legacy = |key: &'static str, value: Value| {
            let store = store.clone();
            async move {
                sqlx::query("INSERT OR REPLACE INTO docs(key,value) VALUES(?,?)")
                    .bind(key)
                    .bind(store.encode_user_record(&value).unwrap())
                    .execute(&store.pool)
                    .await
                    .unwrap();
            }
        };
        legacy(
            "session:old",
            json!({"id":"old","status":"recycled","recycled_at":5}),
        )
        .await;
        legacy(
            "session:live",
            json!({"id":"live","status":"active","recycled_at":null}),
        )
        .await;
        sqlx::query(
            "INSERT INTO events(session_id,kind,payload) VALUES('old','session_recycled',x'')",
        )
        .execute(&store.pool)
        .await
        .unwrap();
        sqlx::query("DELETE FROM docs WHERE key='migration:session_archived_status'")
            .execute(&store.pool)
            .await
            .unwrap();
        store.migrate_archived_status().await.unwrap();
        let old = store.get("session:old").await.unwrap().unwrap();
        assert_eq!(
            (
                old["status"].as_str(),
                old["archived_at"].as_i64(),
                old.get("recycled_at")
            ),
            (Some("archived"), Some(5), None)
        );
        let live = store.get("session:live").await.unwrap().unwrap();
        assert_eq!(
            (live["status"].as_str(), live.get("recycled_at")),
            (Some("active"), None)
        );
        let kind: String = sqlx::query_scalar("SELECT kind FROM events WHERE session_id='old'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(kind, "session_archived");
        legacy("session:late", json!({"id":"late","status":"recycled"})).await;
        store.migrate_archived_status().await.unwrap();
        assert_eq!(
            store.get("session:late").await.unwrap().unwrap()["status"],
            "recycled",
            "the marker runs it once"
        );
    }

    /// Verify lifecycle no-ops produce no new revision/event and claims cannot revive archived sessions.
    #[tokio::test]
    async fn lifecycle_noops_and_scheduler_claim_do_not_revive_archived_sessions() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store.put("session:s", &json!({"id":"s"})).await.unwrap();
        store
            .lifecycle_session("s", &lifecycle("already-active", 0), true)
            .await
            .unwrap();
        assert_eq!(
            store.get("session:s").await.unwrap().unwrap()["metadata_revision"],
            0
        );
        store.put("run:r",&json!({"id":"r","session_id":"s","status":"queued","generation":"","lease_epoch":0,"run_revision":0})).await.unwrap();
        // A legacy inconsistent fixture must not bypass scheduler admission.
        let mut session = store.get("session:s").await.unwrap().unwrap();
        session["status"] = json!("archived");
        session["metadata_revision"] = json!(1);
        session["archived_at"] = json!(1);
        store.put("session:s", &session).await.unwrap();
        let mut run = store.get("run:r").await.unwrap().unwrap();
        assert!(store
            .claim_run(&mut run, "test-owner", "test-generation")
            .await
            .unwrap_err()
            .downcast_ref::<ArchivedSession>()
            .is_some());
        assert_eq!(
            store.get("run:r").await.unwrap().unwrap()["status"],
            "queued"
        );
        store
            .lifecycle_session("s", &lifecycle("already-archived", 1), false)
            .await
            .unwrap();
        assert_eq!(
            store.get("session:s").await.unwrap().unwrap()["metadata_revision"],
            1
        );
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM events WHERE kind IN ('session_archived','session_unarchived')",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(count, 0);
    }

    /// Race message admission against archive and verify admitted work is cancelled or never committed.
    #[tokio::test]
    async fn lifecycle_and_admission_race_across_independent_stores() {
        let root = tempfile::tempdir().unwrap();
        let a = Store::open(root.path()).await.unwrap();
        let b = Store::open(root.path()).await.unwrap();
        for i in 0..12 {
            let sid = format!("race-{i}");
            a.put(&format!("session:{sid}"), &json!({"id":sid}))
                .await
                .unwrap();
            let request = lifecycle("delete", 0);
            let docs = vec![(
                format!("run:r-{i}"),
                json!({"id":format!("r-{i}"),"session_id":sid,"status":"queued"}),
            )];
            let payload = json!({"role":"user","content":"hello","run_id":format!("r-{i}")});
            let (deleted, admitted) = tokio::join!(
                a.lifecycle_session(&sid, &request, false),
                b.atomic_docs_event(docs, &sid, "message", &payload)
            );
            let deleted = matches!(deleted.unwrap(), SessionPatchOutcome::Saved(_));
            assert!(deleted);
            assert_eq!(
                a.get(&format!("session:{sid}")).await.unwrap().unwrap()["status"],
                "archived"
            );
            if admitted.is_ok() {
                assert_eq!(
                    a.get(&format!("run:r-{i}")).await.unwrap().unwrap()["status"],
                    "cancelled"
                );
            } else {
                assert!(a.get(&format!("run:r-{i}")).await.unwrap().is_none());
            }
        }
    }

    /// Verify public publication advances activity that survives stale session snapshots.
    #[tokio::test]
    async fn publication_activity_and_checkpoint_preservation() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","created_at":100,"last_active_at":100}),
            )
            .await
            .unwrap();
        store
            .put("session:other", &json!({"id":"other","created_at":100}))
            .await
            .unwrap();
        let stale = store.get("session:s").await.unwrap().unwrap();
        let mut tx = store.pool.begin().await.unwrap();
        store
            .insert_chat(&mut tx, "s", "r1", "user", &json!("hello"))
            .await
            .unwrap();
        store
            .insert_chat(&mut tx, "s", "r1", "assistant", &json!("reply"))
            .await
            .unwrap();
        store
            .insert_chat(&mut tx, "other", "r2", "assistant", &json!("elsewhere"))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let (messages, _) = store.chat_snapshot("s").await.unwrap();
        let summary = store.session_read_summary("s").await.unwrap();
        assert_eq!(summary["last_active_at"], messages[1]["created_at"]);
        assert_eq!(summary["metadata_revision"], 0);
        store.put("session:s", &stale).await.unwrap();
        let after = store.session_read_summary("s").await.unwrap();
        assert_eq!(after["last_active_at"], summary["last_active_at"]);
        assert_eq!(after["metadata_revision"], 0);
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(reopened.session_read_summary("s").await.unwrap(), after);
    }

    /// Verify publication activity rolls back with its failed transaction.
    #[tokio::test]
    async fn activity_failure_rolls_back() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put("session:s", &json!({"id":"s","created_at":1}))
            .await
            .unwrap();
        let mut tx = store.pool.begin().await.unwrap();
        store
            .insert_chat(&mut tx, "s", "r", "assistant", &json!("reply"))
            .await
            .unwrap();
        tx.rollback().await.unwrap();
        assert_eq!(store.chat_snapshot("s").await.unwrap().0.len(), 0);
        assert_eq!(
            store.session_read_summary("s").await.unwrap()["last_active_at"],
            1
        );
    }

    /// Exercise title/identity bounds and reject model-selected authority fields in session patches.
    #[test]
    fn session_patch_validation() {
        for title in ["", "   ", "bad\nname", &"é".repeat(101)] {
            assert!(patch("r", 0, Some(title), None).validate().is_err());
        }
        assert!(patch("r", 0, Some(&"é".repeat(100)), None)
            .validate()
            .is_ok());
        assert!(patch("r", 0, None, Some(false)).validate().is_ok());
        assert!(patch("r", 0, None, None).validate().is_err());
        assert!(patch(" r", 0, None, Some(true)).validate().is_err());
        assert!(
            serde_json::from_value::<SessionPatch>(json!({"client_request_id":"r",
            "expected_revision":0,"pinned":true,"agent_id":"other"}))
            .is_err()
        );
    }

    /// Mark Dismissed / Mark Active toggle only the named run's flag; a stale run is refused.
    #[tokio::test]
    async fn session_flag_dismissal_names_its_run() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","title":"T","created_at":100,"flag":"needs_input",
                "flag_source":"agent","notification":"Pick a plan","flag_run_id":"r2",
                "flag_set_at":120,"flag_dismissed":false}),
            )
            .await
            .unwrap();
        let flag = |request: &str, revision: u64, run: &str, dismissed: bool| SessionPatch {
            flag_dismissed: Some(dismissed),
            flag_run_id: Some(run.into()),
            ..patch(request, revision, None, None)
        };
        assert!(flag("a", 0, "r2", true).validate().is_ok());
        let missing_run = SessionPatch {
            flag_dismissed: Some(true),
            ..patch("b", 0, None, None)
        };
        assert!(missing_run.validate().is_err());
        assert!(matches!(
            store
                .patch_session("s", &flag("stale", 0, "r1", true))
                .await
                .unwrap(),
            SessionPatchOutcome::Conflict("Session flag changed")
        ));
        let SessionPatchOutcome::Saved(dismissed) = store
            .patch_session("s", &flag("dismiss", 0, "r2", true))
            .await
            .unwrap()
        else {
            panic!("dismiss failed")
        };
        assert_eq!(dismissed["session"]["flag_dismissed"], true);
        assert_eq!(dismissed["session"]["flag"], "needs_input");
        assert_eq!(dismissed["session"]["notification"], "Pick a plan");
        let SessionPatchOutcome::Saved(active) = store
            .patch_session("s", &flag("active", 1, "r2", false))
            .await
            .unwrap()
        else {
            panic!("mark active failed")
        };
        assert_eq!(active["session"]["flag_dismissed"], false);
        assert_eq!(active["session"]["metadata_revision"], 2);
    }

    /// Settling is a normal metadata patch with expected-revision checks; Main Chat refuses it.
    #[tokio::test]
    async fn session_settled_mark_patches_and_main_chat_refuses() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","title":"T","created_at":100}),
            )
            .await
            .unwrap();
        let settled = |request: &str, revision: u64, value: bool| SessionPatch {
            settled: Some(value),
            ..patch(request, revision, None, None)
        };
        assert!(settled("v", 0, true).validate().is_ok());
        assert!(SessionPatch {
            settled: None,
            ..patch("empty", 0, None, None)
        }
        .validate()
        .is_err());
        assert_eq!(
            store.session_read_summary("s").await.unwrap()["settled"],
            false
        );
        let SessionPatchOutcome::Saved(marked) = store
            .patch_session("s", &settled("settle", 0, true))
            .await
            .unwrap()
        else {
            panic!("settle failed")
        };
        assert_eq!(marked["session"]["settled"], true);
        assert_eq!(marked["session"]["metadata_revision"], 1);
        assert!(matches!(
            store
                .patch_session("s", &settled("stale", 0, false))
                .await
                .unwrap(),
            SessionPatchOutcome::Conflict("Session metadata revision changed")
        ));
        let SessionPatchOutcome::Saved(open) = store
            .patch_session("s", &settled("unsettle", 1, false))
            .await
            .unwrap()
        else {
            panic!("un-settle failed")
        };
        assert_eq!(open["session"]["settled"], false);
        assert_eq!(open["session"]["metadata_revision"], 2);
        store
            .put(
                "session:main",
                &json!({"id":"main","agent_id":"shared_default","title":"Main Chat",
                    "created_at":100,"main_chat":true,"main_chat_agent_id":"shared_default"}),
            )
            .await
            .unwrap();
        assert!(matches!(
            store
                .patch_session("main", &settled("main", 0, true))
                .await
                .unwrap(),
            SessionPatchOutcome::Conflict("Main Chat cannot be settled")
        ));
        assert_eq!(
            store.session_read_summary("main").await.unwrap()["settled"],
            false
        );
    }

    /// Archived sessions accept only the settled mark; un-archiving keeps the mark.
    #[tokio::test]
    async fn archived_session_accepts_only_the_settled_patch() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","title":"T","created_at":100}),
            )
            .await
            .unwrap();
        let SessionPatchOutcome::Saved(archived) = store
            .lifecycle_session("s", &lifecycle("archive", 0), false)
            .await
            .unwrap()
        else {
            panic!("archive failed")
        };
        assert_eq!(archived["session"]["status"], "archived");
        assert_eq!(archived["session"]["settled"], false);
        let settled = |request: &str, revision: u64, value: bool| SessionPatch {
            settled: Some(value),
            ..patch(request, revision, None, None)
        };
        assert!(settled("settled-only", 1, true).settled_only());
        assert!(!patch("title", 1, Some("Renamed"), None).settled_only());
        let dismissed = SessionPatch {
            flag_dismissed: Some(true),
            flag_run_id: Some("run-1".into()),
            ..patch("flag", 1, None, None)
        };
        assert!(!dismissed.settled_only());
        for request in [
            patch("archived-title", 1, Some("Renamed"), None),
            patch("archived-pin", 1, None, Some(true)),
            dismissed,
        ] {
            assert!(matches!(
                store.patch_session("s", &request).await.unwrap(),
                SessionPatchOutcome::Conflict("Session is archived")
            ));
        }
        let SessionPatchOutcome::Saved(marked) = store
            .patch_session("s", &settled("settle", 1, true))
            .await
            .unwrap()
        else {
            panic!("settling an archived session failed")
        };
        assert_eq!(marked["session"]["status"], "archived");
        assert_eq!(marked["session"]["settled"], true);
        assert_eq!(marked["session"]["metadata_revision"], 2);
        let SessionPatchOutcome::Saved(unsettled) = store
            .patch_session("s", &settled("unsettle", 2, false))
            .await
            .unwrap()
        else {
            panic!("un-settling an archived session failed")
        };
        assert_eq!(unsettled["session"]["status"], "archived");
        assert_eq!(unsettled["session"]["settled"], false);
        let SessionPatchOutcome::Saved(_) = store
            .patch_session("s", &settled("settle-again", 3, true))
            .await
            .unwrap()
        else {
            panic!("settling an archived session failed")
        };
        let SessionPatchOutcome::Saved(restored) = store
            .lifecycle_session("s", &lifecycle("unarchive", 4), true)
            .await
            .unwrap()
        else {
            panic!("unarchive failed")
        };
        assert_eq!(restored["session"]["status"], "active");
        assert_eq!(restored["session"]["settled"], true);
        assert_eq!(restored["session"]["metadata_revision"], 5);
    }

    #[tokio::test]
    async fn an_audit_pass_posts_one_notice_and_completes_only_a_settled_flag() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        for (sid, flag) in [("done", "unverified"), ("ask", "needs_input")] {
            store
                .put(
                    &format!("session:{sid}"),
                    &json!({"id":sid,"title":"T","created_at":100,"status":"active",
                    "flag":flag,"flag_source":"agent","flag_run_id":"r1"}),
                )
                .await
                .unwrap();
        }
        assert!(store
            .post_audit_pass("done", "audit-pass-v1", "Passed")
            .await
            .unwrap());
        assert!(!store
            .post_audit_pass("done", "audit-pass-v1", "Passed")
            .await
            .unwrap());
        assert!(store
            .post_audit_pass("ask", "audit-pass-v2", "Passed")
            .await
            .unwrap());
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT session_id, role FROM chat ORDER BY seq")
                .fetch_all(&store.pool)
                .await
                .unwrap();
        assert_eq!(
            rows,
            vec![
                ("done".into(), "notice".into()),
                ("ask".into(), "notice".into())
            ]
        );
        let done = store.session_read_summary("done").await.unwrap();
        assert_eq!(done["flag"], "complete");
        assert_eq!(done["notification"], "Build audit passed");
        let ask = store.session_read_summary("ask").await.unwrap();
        assert_eq!(ask["flag"], "needs_input");
    }

    /// Verify metadata patch receipt replay and stale-checkpoint writes preserve newer user metadata.
    #[tokio::test]
    async fn session_patch_atomic_retry_and_stale_checkpoint() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","title":"Old","created_at":100,
            "last_active_at":150,"checkpoint_through":42}),
            )
            .await
            .unwrap();
        let mut stale = store.get("session:s").await.unwrap().unwrap();
        let request = patch("request", 0, Some("  Private renamed title  "), Some(true));
        let SessionPatchOutcome::Saved(result) = store.patch_session("s", &request).await.unwrap()
        else {
            panic!("patch failed")
        };
        assert_eq!(result["session"]["title"], "Private renamed title");
        assert_eq!(result["session"]["metadata_revision"], 1);
        assert_eq!(result["session"]["last_active_at"], 150);
        assert!(result["session"].get("checkpoint_through").is_none());
        let SessionPatchOutcome::Saved(retry) = store.patch_session("s", &request).await.unwrap()
        else {
            panic!("retry failed")
        };
        assert_eq!(retry, result);
        assert!(matches!(
            store
                .patch_session("s", &patch("request", 0, Some("Different"), None))
                .await
                .unwrap(),
            SessionPatchOutcome::Conflict(_)
        ));
        assert!(matches!(
            store
                .patch_session("s", &patch("stale", 0, None, Some(false)))
                .await
                .unwrap(),
            SessionPatchOutcome::Conflict(_)
        ));
        stale["checkpoint_through"] = json!(99);
        store.put("session:s", &stale).await.unwrap();
        let saved = store.get("session:s").await.unwrap().unwrap();
        assert_eq!(saved["title"], "Private renamed title");
        assert_eq!(saved["pinned"], true);
        assert_eq!(saved["metadata_revision"], 1);
        assert_eq!(saved["checkpoint_through"], 99);
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM events WHERE kind='session_updated'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(count, 1);
        // A no-op is receipted but creates no new revision/event.
        assert!(matches!(
            store
                .patch_session("s", &patch("noop", 1, None, Some(true)))
                .await
                .unwrap(),
            SessionPatchOutcome::Saved(_)
        ));
        assert_eq!(
            store.get("session:s").await.unwrap().unwrap()["metadata_revision"],
            1
        );
        let raws: Vec<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs")
            .fetch_all(&store.pool)
            .await
            .unwrap();
        assert!(raws
            .iter()
            .all(|raw| !String::from_utf8_lossy(raw).contains("Private renamed title")));
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(reopened.get("session:s").await.unwrap().unwrap(), saved);
        assert!(matches!(
            reopened.patch_session("missing", &request).await.unwrap(),
            SessionPatchOutcome::NotFound
        ));
    }

    /// Verify session ordering, account isolation and single-winner revision CAS across independent Stores.
    #[tokio::test]
    async fn session_patch_ordering_isolation_and_cross_process_conflict() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        for (id, pinned, active) in [
            ("a", false, 200),
            ("b", false, 200),
            ("p", true, 100),
            ("new", false, 300),
        ] {
            store
                .put(
                    &format!("session:{id}"),
                    &json!({"id":id,"pinned":pinned,"created_at":100,
                "last_active_at":active,"checkpoint_input":["secret"]}),
                )
                .await
                .unwrap();
        }
        store
            .put(
                "session:archived",
                &json!({"id":"archived","status":"archived","pinned":true}),
            )
            .await
            .unwrap();
        let list = store.ordered_sessions().await.unwrap();
        assert_eq!(
            list.iter()
                .map(|s| s["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["p", "new", "a", "b"]
        );
        assert!(list.iter().all(|s| s.get("checkpoint_input").is_none()));
        assert!(matches!(
            store
                .patch_session("archived", &patch("r", 0, None, Some(false)))
                .await
                .unwrap(),
            SessionPatchOutcome::Conflict(_)
        ));
        sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES('other','other',?)")
            .bind(
                store
                    .seal_account(&json!({"user_id":"other","username":"other"}))
                    .unwrap(),
            )
            .execute(&store.accounts_pool)
            .await
            .unwrap();
        let other = store.for_user("other").await.unwrap();
        assert!(other.ordered_sessions().await.unwrap().is_empty());
        assert!(matches!(
            other
                .patch_session("a", &patch("r", 0, None, Some(true)))
                .await
                .unwrap(),
            SessionPatchOutcome::NotFound
        ));
        // Independently opened Store instances do not share the in-process gate.
        let independent = Store::open(root.path()).await.unwrap();
        let first = patch("one", 0, Some("Winner one"), None);
        let second = patch("two", 0, Some("Winner two"), None);
        let (one, two) = tokio::join!(
            store.patch_session("a", &first),
            independent.patch_session("a", &second)
        );
        let outcomes = [one.unwrap(), two.unwrap()];
        assert_eq!(
            outcomes
                .iter()
                .filter(|o| matches!(o, SessionPatchOutcome::Saved(_)))
                .count(),
            1
        );
        assert_eq!(
            outcomes
                .iter()
                .filter(|o| matches!(o, SessionPatchOutcome::Conflict(_)))
                .count(),
            1
        );
        assert_eq!(
            store.get("session:a").await.unwrap().unwrap()["metadata_revision"],
            1
        );
    }

    /// Inject retry-receipt failure and verify metadata and event writes roll back before a successful retry.
    #[tokio::test]
    async fn session_patch_receipt_failure_rolls_back_everything() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put("session:s", &json!({"id":"s","title":"Original"}))
            .await
            .unwrap();
        let original = store.get("session:s").await.unwrap().unwrap();
        sqlx::query("CREATE TRIGGER reject_patch_receipt BEFORE INSERT ON docs WHEN NEW.key LIKE 'receipt:session:patch:%' BEGIN SELECT RAISE(ABORT,'fixture receipt failure'); END")
            .execute(&store.pool).await.unwrap();
        let request = patch("atomic", 0, Some("Changed"), Some(true));
        assert!(store.patch_session("s", &request).await.is_err());
        assert_eq!(store.get("session:s").await.unwrap().unwrap(), original);
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM events WHERE kind='session_updated'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(count, 0);
        sqlx::query("DROP TRIGGER reject_patch_receipt")
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(matches!(
            store.patch_session("s", &request).await.unwrap(),
            SessionPatchOutcome::Saved(_)
        ));
    }

    /// Verify missing legacy metadata receives defaults without replacing saved fields or accepting invalid values.
    #[test]
    fn session_metadata_defaults_and_preservation() {
        let original = json!({"id":"s", "agent_id":"a", "title":"Original",
            "created_at":100, "checkpoint_input":[{"text":"keep"}], "checkpoint_through":42});
        let upgraded = with_session_metadata(&original, Some(150)).unwrap();
        assert_eq!(upgraded["last_active_at"], 150);
        assert_eq!(upgraded["pinned"], false);
        assert_eq!(upgraded["status"], "active");
        for key in [
            "id",
            "agent_id",
            "title",
            "created_at",
            "checkpoint_input",
            "checkpoint_through",
        ] {
            assert_eq!(original[key], upgraded[key]);
        }
        assert_eq!(
            with_session_metadata(&upgraded, Some(999)).unwrap(),
            upgraded
        );
        let mut edited = upgraded.clone();
        edited["pinned"] = json!(true);
        edited["status"] = json!("archived");
        edited["archived_at"] = json!(200);
        edited["metadata_revision"] = json!(3);
        assert_eq!(with_session_metadata(&edited, None).unwrap(), edited);
        assert_eq!(
            with_session_metadata(&original, None).unwrap()["last_active_at"],
            100
        );
        let mut invalid = original;
        invalid["pinned"] = json!("yes");
        assert!(with_session_metadata(&invalid, None).is_err());
    }

    /// Verify partial checkpoint writes preserve newer lifecycle and user metadata.
    #[tokio::test]
    async fn session_metadata_partial_writes_preserve_existing_values() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let original = json!({"id":"s", "title":"Keep title", "created_at":100,
            "pinned":true, "status":"archived", "archived_at":160,
            "last_active_at":150, "metadata_revision":3});
        store.put("session:s", &original).await.unwrap();
        store.put("session:s", &json!({"id":"s", "checkpoint_input":[{"text":"updated"}], "checkpoint_through":42}))
            .await.unwrap();
        let saved = store.get("session:s").await.unwrap().unwrap();
        for field in [
            "title",
            "created_at",
            "pinned",
            "status",
            "archived_at",
            "last_active_at",
            "metadata_revision",
        ] {
            assert_eq!(saved[field], original[field]);
        }
        assert_eq!(saved["checkpoint_through"], 42);
    }

    /// Verify per-user metadata migration rolls back all upgrades and its marker if any document is invalid.
    #[tokio::test]
    async fn session_metadata_migration_is_user_scoped_and_rolls_back() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES('other','other',?)")
            .bind(
                store
                    .seal_account(&json!({"user_id":"other", "username":"other"}))
                    .unwrap(),
            )
            .execute(&store.accounts_pool)
            .await
            .unwrap();
        let other = store.for_user("other").await.unwrap();
        let app_marker: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key=?")
            .bind(MIGRATION_KEY)
            .fetch_one(&store.app_pool)
            .await
            .unwrap();
        assert_eq!(app_marker, 0);
        sqlx::query("DELETE FROM docs WHERE key=?")
            .bind(MIGRATION_KEY)
            .execute(&other.pool)
            .await
            .unwrap();
        let valid = json!({"id":"a", "created_at":100, "title":"Untouched until commit"});
        let invalid = json!({"id":"z", "created_at":100, "pinned":"invalid"});
        for (key, value) in [("session:a", &valid), ("session:z", &invalid)] {
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                .bind(key)
                .bind(store.seal(value).unwrap())
                .execute(&other.pool)
                .await
                .unwrap();
        }
        assert!(other.migrate_session_metadata().await.is_err());
        assert_eq!(other.get("session:a").await.unwrap().unwrap(), valid);
        let marker: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key=?")
            .bind(MIGRATION_KEY)
            .fetch_one(&other.pool)
            .await
            .unwrap();
        assert_eq!(marker, 0);
        sqlx::query("DELETE FROM docs WHERE key='session:z'")
            .execute(&other.pool)
            .await
            .unwrap();
        other.migrate_session_metadata().await.unwrap();
        assert_eq!(
            other.get("session:a").await.unwrap().unwrap()["last_active_at"],
            100
        );
        assert!(store.get("session:a").await.unwrap().is_none());
    }

    /// The first user message is read alone, skipping earlier assistant rows and later turns.
    #[tokio::test]
    async fn first_user_message_returns_the_starting_prompt_only() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        assert!(store.first_user_message("s", 0).await.unwrap().is_none());
        for (id, role, text, at) in [
            ("a", "assistant", "Welcome", 10),
            ("u1", "user", "You are tasked with checking", 20),
            ("u2", "user", "Later turn", 30),
        ] {
            sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,'s','r',?,?,?)")
                .bind(id).bind(role).bind(store.seal(&json!(text)).unwrap()).bind(at)
                .execute(&store.pool).await.unwrap();
        }
        assert_eq!(
            store.first_user_message("s", 0).await.unwrap(),
            Some((json!("You are tasked with checking"), 20))
        );
    }

    /// Verify legacy metadata backfill is durable/idempotent and newly admitted sessions get canonical metadata immediately.
    #[tokio::test]
    async fn session_metadata_migration_persistence_and_atomic_creation() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        // Seed an old document through SQL only in this disposable test database.
        let original = json!({"id":"old", "agent_id":"a", "title":"Secret legacy title",
            "created_at":100, "checkpoint_input":[], "checkpoint_through":7});
        sqlx::query("DELETE FROM docs WHERE key=?")
            .bind(MIGRATION_KEY)
            .execute(&store.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO docs(key,value) VALUES('session:old',?)")
            .bind(store.seal(&original).unwrap())
            .execute(&store.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES('m','old','r','assistant',?,150)")
            .bind(store.seal(&json!("Secret message")).unwrap()).execute(&store.pool).await.unwrap();
        let (_, cursor) = store.chat_snapshot("old").await.unwrap();
        store.migrate_session_metadata().await.unwrap();
        let migrated = store.get("session:old").await.unwrap().unwrap();
        assert_eq!(migrated["last_active_at"], 150);
        assert_eq!(migrated["checkpoint_through"], 7);
        assert_eq!(store.chat_snapshot("old").await.unwrap().1, cursor);
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='session:old'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("Secret legacy title"));
        store.migrate_session_metadata().await.unwrap();
        let again: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='session:old'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(raw, again);
        store
            .atomic_docs_event(
                vec![(
                    "session:new".into(),
                    json!({"id":"new", "title":"New", "created_at":200}),
                )],
                "new",
                "session_created",
                &json!({}),
            )
            .await
            .unwrap();
        assert_eq!(
            store.get("session:new").await.unwrap().unwrap()["metadata_revision"],
            0
        );
        store
            .put("session:put", &json!({"id":"put", "created_at":300}))
            .await
            .unwrap();
        assert_eq!(
            store.get("session:put").await.unwrap().unwrap()["last_active_at"],
            300
        );
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            reopened.get("session:old").await.unwrap().unwrap(),
            migrated
        );
    }
}
