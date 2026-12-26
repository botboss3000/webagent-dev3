//! Store adapters for the Actions ledger: the requester's user plane and the agent receipt
//! plane are handed to `webagent_actions` with the Store codec. SQLite, not a process mutex,
//! owns claims; see `webagent_actions::repository`.
#[cfg(test)]
use super::Store;
#[cfg(test)]
use crate::store::StoreRootExt;
#[cfg(test)]
use serde_json::Value;
#[cfg(test)]
use webagent_actions_host_storage::ActionStore;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use webagent_accounts_host::AccountsStore;
    fn candidate(id: &str, seq: i64) -> Value {
        json!({"schema_version":1,"id":id,"requester":"admin","tool":"edit_own_prompt","resource":"agent:shared_default",
            "agent_id":"shared_default","session_id":"s","run_id":"r","pending_id":id,
            "arguments_digest":"original-arguments","intent_key":"same-intent","created_at":1,
            "origin":{"storage_owner":"admin","message_id":format!("user-{seq}"),"seq":seq,"created_at":1}})
    }
    #[tokio::test]
    async fn only_an_uncertain_action_can_be_marked_done_or_failed() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .action_prepare(&candidate("a", 1), None)
            .await
            .unwrap();
        // A prepared action is not uncertain: nothing to resolve.
        assert!(store
            .action_resolve("a", "completed", "admin")
            .await
            .unwrap()
            .is_none());
        store.action_claim("a", false).await.unwrap();
        store.action_interrupt("a").await.unwrap();
        assert!(store.action_resolve("a", "started", "admin").await.is_err());
        let failed = store
            .action_resolve("a", "confirmed_failed", "admin")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(failed["state"], "confirmed_failed");
        assert_eq!(failed["retry_safe"], true);
        assert_eq!(failed["resolved_by"], "admin");
        assert!(store
            .action_resolve("a", "completed", "admin")
            .await
            .unwrap()
            .is_none());
        assert_eq!(store.action_recent(10).await.unwrap()[0]["id"], "a");
    }
    #[tokio::test]
    async fn requester_and_actual_resource_boundaries_keep_separate_actions() {
        let root = tempfile::tempdir().unwrap();
        let first = Store::open(root.path()).await.unwrap();
        first
            .action_prepare(&candidate("same-id", 1), None)
            .await
            .unwrap();
        let account = first
            .create_user_account("other_action_owner", "fixture-only-password-hash")
            .await
            .unwrap();
        let second = first
            .for_user(account["user_id"].as_str().unwrap())
            .await
            .unwrap();
        assert!(second.action_get("same-id").await.unwrap().is_none());
        let mut other = candidate("same-id", 1);
        other["requester"] = json!(second.current_user_id());
        assert!(first.action_prepare(&other, None).await.is_err());
        assert_eq!(
            second.action_prepare(&other, None).await.unwrap()["kind"],
            "created"
        );
        let mut resource = candidate("different-resource", 1);
        resource["resource"] = json!("agent:other");
        resource["agent_id"] = json!("other");
        assert_eq!(
            first.action_prepare(&resource, None).await.unwrap()["kind"],
            "created"
        );
        assert_eq!(
            first
                .action_list("agent:shared_default")
                .await
                .unwrap()
                .len(),
            1
        );
    }
    #[tokio::test]
    async fn independent_connections_different_ids_and_claims_execute_once() {
        let root = tempfile::tempdir().unwrap();
        let first = Store::open(root.path()).await.unwrap();
        let second = Store::open(root.path()).await.unwrap();
        let ca = candidate("a", 1);
        let cb = candidate("b", 1);
        let (a, b) = tokio::join!(
            first.action_prepare(&ca, None),
            second.action_prepare(&cb, None)
        );
        let a = a.unwrap();
        let b = b.unwrap();
        assert_ne!(a["kind"], b["kind"]);
        let winner = if a["kind"] == "created" {
            a["action"].clone()
        } else {
            b["action"].clone()
        };
        let id = winner["id"].as_str().unwrap();
        let (a, b) = tokio::join!(
            first.action_claim(id, false),
            second.action_claim(id, false)
        );
        let a = a.unwrap();
        let b = b.unwrap();
        assert_ne!(a["claimed"], b["claimed"]);
        assert_eq!(first.action_get(id).await.unwrap().unwrap()["attempt"], 1);
    }
    #[tokio::test]
    async fn durable_success_conflict_uncertainty_safe_retry_and_late_fence() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .action_prepare(&candidate("a", 1), None)
            .await
            .unwrap();
        let first = store.action_claim("a", false).await.unwrap()["action"].clone();
        store
            .action_finish(
                "a",
                first["claim"].as_str().unwrap(),
                "confirmed_failed",
                &json!({"status":"denied"}),
                &Value::Null,
                true,
            )
            .await
            .unwrap();
        let next = store.action_claim("a", false).await.unwrap()["action"].clone();
        assert_eq!(next["attempt"], 2);
        assert!(!store
            .action_finish(
                "a",
                first["claim"].as_str().unwrap(),
                "completed",
                &json!({}),
                &Value::Null,
                false
            )
            .await
            .unwrap());
        store.action_interrupt("a").await.unwrap();
        assert_eq!(
            store.action_claim("a", true).await.unwrap()["claimed"],
            false
        );
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            reopened.action_get("a").await.unwrap().unwrap()["state"],
            "uncertain"
        );
        reopened
            .action_finish(
                "a",
                next["claim"].as_str().unwrap(),
                "completed",
                &json!({"status":"success","output":"saved-result"}),
                &json!({"external_id":"receipt-1"}),
                false,
            )
            .await
            .unwrap();
        let replay = reopened
            .action_prepare(&candidate("a", 1), None)
            .await
            .unwrap();
        assert_eq!(
            crate::actions::response(&replay["action"])["output"],
            "saved-result"
        );
        let mut changed = candidate("a", 1);
        changed["arguments_digest"] = json!("different");
        assert_eq!(
            reopened.action_prepare(&changed, None).await.unwrap()["kind"],
            "conflict"
        );
        assert_eq!(
            reopened
                .action_prepare(&candidate("new-id", 1), None)
                .await
                .unwrap()["kind"],
            "duplicate"
        );
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='action:a'")
            .fetch_one(&reopened.pool)
            .await
            .unwrap();
        assert!(serde_json::from_slice::<Value>(&raw).is_err());
    }
    #[tokio::test]
    async fn separate_intent_requires_new_source_and_specific_approval() {
        let root = tempfile::tempdir().unwrap();
        let s = Store::open(root.path()).await.unwrap();
        s.action_prepare(&candidate("a", 1), None).await.unwrap();
        let claim = s.action_claim("a", false).await.unwrap()["action"].clone();
        assert_eq!(
            s.action_prepare(&candidate("b", 2), Some("a"))
                .await
                .unwrap()["kind"],
            "duplicate"
        );
        s.action_finish(
            "a",
            claim["claim"].as_str().unwrap(),
            "completed",
            &json!({"status":"success"}),
            &Value::Null,
            false,
        )
        .await
        .unwrap();
        assert_eq!(
            s.action_prepare(&candidate("b", 1), Some("a"))
                .await
                .unwrap()["kind"],
            "duplicate"
        );
        let b = s
            .action_prepare(&candidate("b", 2), Some("a"))
            .await
            .unwrap();
        assert_eq!(b["kind"], "created");
        assert_eq!(b["action"]["requires_new_intent_approval"], true);
        assert_eq!(s.action_claim("b", false).await.unwrap()["claimed"], false);
        assert_eq!(s.action_claim("b", true).await.unwrap()["claimed"], true);
        let mut different = candidate("different-effect", 1);
        different["intent_key"] = json!("different-intent");
        assert_eq!(
            s.action_prepare(&different, None).await.unwrap()["kind"],
            "created"
        );
    }
    #[tokio::test]
    async fn native_prompt_receipt_is_atomic_and_survives_delete_and_reopen() {
        let root = tempfile::tempdir().unwrap();
        let s = Store::open(root.path()).await.unwrap();
        let receipt = "agent:shared_default:action_prompt:write";
        let slot = s
            .upsert_prompt_slot_receipted(
                "notes",
                "once",
                None,
                None,
                None,
                0,
                Some((receipt, "hash")),
            )
            .await
            .unwrap();
        assert_eq!(
            s.upsert_prompt_slot_receipted(
                "notes",
                "once",
                None,
                None,
                None,
                0,
                Some((receipt, "hash"))
            )
            .await
            .unwrap(),
            slot
        );
        assert!(s
            .upsert_prompt_slot_receipted(
                "notes",
                "changed",
                None,
                None,
                None,
                0,
                Some((receipt, "other"))
            )
            .await
            .is_err());
        let receipt = "agent:shared_default:action_prompt:delete";
        assert!(s
            .delete_prompt_slot_receipted("notes", 1, Some((receipt, "delete-hash")))
            .await
            .unwrap());
        let reopened = Store::open(root.path()).await.unwrap();
        assert!(reopened
            .delete_prompt_slot_receipted("notes", 1, Some((receipt, "delete-hash")))
            .await
            .unwrap());
        assert!(reopened.get_prompt_slot("notes").await.unwrap().is_none());
        let record = reopened
            .action_agent_receipt("shared_default", "prompt_slot_write", "delete")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(record["result"]["output"]["deleted"], true);
    }
}

#[cfg(test)]
mod module_origin_tests {
    use super::*;
    use serde_json::json;
    #[tokio::test]
    async fn automatic_prompt_is_not_new_human_authorization() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES('m','s','r','user',?,1)")
            .bind(store.seal(&json!("A human command")).unwrap()).execute(&store.pool).await.unwrap();
        assert!(!store.action_origin("s", "r").await.unwrap().is_null());
        store
            .put(
                "run:r",
                &json!({"id":"r","session_id":"s","module_binding":{"id":"automation"}}),
            )
            .await
            .unwrap();
        assert!(store.action_origin("s", "r").await.unwrap().is_null());
    }

    /// What an automation put into the chat never speaks for the person; its prompt does, as
    /// `task`, only in its own run and only when the person wrote or accepted it.
    #[tokio::test]
    async fn the_guard_reads_only_words_the_person_wrote_or_accepted() {
        use webagent_chat_host_storage::TaskListStore;
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        let mut tx = store.pool.begin().await.unwrap();
        for (rid, text) in [("typed", "Send Dana the report"), ("old", "Delete it all")] {
            store
                .record_task_request(&mut tx, "s", &format!("user:{rid}"), text)
                .await
                .unwrap();
            sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,'s',?,'user',?,1)")
                .bind(format!("user:{rid}")).bind(rid).bind(store.seal(&json!(text)).unwrap())
                .execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
        for endorsed in [false, true] {
            store
                .put(
                    "run:old",
                    &json!({"id":"old","session_id":"s",
                        "module_binding":{"id":"automation","endorsed":endorsed}}),
                )
                .await
                .unwrap();
            let typed = ("u1".to_owned(), "Send Dana the report".to_owned());
            assert_eq!(
                store.guard_messages("s", "typed", 12).await.unwrap(),
                [typed.clone()]
            );
            // The task comes first: what the person typed may take it back.
            let mut own = vec![typed];
            if endorsed {
                own.insert(0, ("task".to_owned(), "Delete it all".to_owned()));
            }
            assert_eq!(store.guard_messages("s", "old", 12).await.unwrap(), own);
        }
        // An agent's message joining the person's run does not take their words away; a silent
        // automation, with no chat row, is read from its run.
        for (key, run) in [
            (
                "run:typed",
                json!({"id":"typed","session_id":"s","received_agent_message":true}),
            ),
            (
                "run:silent",
                json!({"id":"silent","session_id":"s","module_binding":
                    {"id":"automation","endorsed":true,"prompt":"Water the plants"}}),
            ),
        ] {
            store.put(key, &run).await.unwrap();
        }
        assert_eq!(
            store.guard_messages("s", "silent", 12).await.unwrap(),
            [
                ("task".to_owned(), "Water the plants".to_owned()),
                ("u1".to_owned(), "Send Dana the report".to_owned())
            ]
        );
        // Only what was typed since the prompt was accepted bears on it, and one more than the
        // limit shows that some of it is left out.
        let mut tx = store.pool.begin().await.unwrap();
        store
            .record_task_request(&mut tx, "s", "user:later", "Stop sending these")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let labels = |found: Vec<(String, String)>| -> Vec<String> {
            found.into_iter().map(|(label, _)| label).collect()
        };
        let now = webagent_host_core::now();
        for (accepted, shown) in [
            (now - 60, &["task", "u1", "u3"][..]),
            (now + 60, &["task"][..]),
        ] {
            store
                .put(
                    "run:silent",
                    &json!({"id":"silent","session_id":"s","module_binding":{"id":"automation",
                        "endorsed":true,"endorsed_ms":accepted * 1000,"prompt":"Water the plants"}}),
                )
                .await
                .unwrap();
            let found = store.guard_messages("s", "silent", 1).await.unwrap();
            assert_eq!(labels(found), shown);
        }
    }

    /// In a shared chat only the words of the person a run is for confirm its action: neither the
    /// owner's for someone else's nor the reverse. A message without a recorded author is the
    /// owner's.
    #[tokio::test]
    async fn the_guard_reads_only_the_words_of_who_the_run_is_for() {
        use webagent_chat_host_storage::TaskListStore;
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:s",
                &json!({"id":"s","agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        let mut tx = store.pool.begin().await.unwrap();
        for (rid, text) in [("own", "Send it"), ("theirs", "Delete it")] {
            store
                .record_task_request(&mut tx, "s", &format!("user:{rid}"), text)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        store
            .put("message_meta:theirs", &json!({"author_id":"bob"}))
            .await
            .unwrap();
        for (requester, said) in [("bob", "Delete it"), ("admin", "Send it")] {
            store
                .put(
                    "run:r",
                    &json!({"id":"r","session_id":"s","requester_user_id":requester}),
                )
                .await
                .unwrap();
            let found = store.guard_messages("s", "r", 12).await.unwrap();
            let texts: Vec<&str> = found.iter().map(|(_, text)| text.as_str()).collect();
            assert_eq!(texts, [said], "{requester}");
        }
    }
}
