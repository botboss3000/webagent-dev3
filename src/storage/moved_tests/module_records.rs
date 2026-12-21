//! Tests of `webagent_store_host::module_records` that need the whole app (root split P2b kept them in the root).
#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use webagent_store_host::module_records::*;
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn namespace_cas_is_encrypted_and_user_scoped() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .module_cas("automation", 0, &json!({"state":{"secret":"private"}}))
            .await
            .unwrap();
        assert!(store.module_cas("automation", 0, &json!({})).await.is_err());
        let raw: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='module_state:automation'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("private"));
        assert_eq!(
            store.module_state("automation").await.unwrap()["revision"],
            1
        );
        let other = store.create_guest_account().await.unwrap();
        assert_eq!(
            store
                .for_user(other["user_id"].as_str().unwrap())
                .await
                .unwrap()
                .module_state("automation")
                .await
                .unwrap()["revision"],
            0
        );
    }

    fn failed(rid: &str) -> Value {
        json!({"id":rid,"session_id":"retry-session","status":"failed","uncertain":false})
    }
    async fn interaction(store: &Store, rid: &str, step: &str, item: Value) {
        let mut tx = store.pool.begin().await.unwrap();
        store
            .insert_interaction(&mut tx, "retry-session", rid, step, &item)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    #[tokio::test]
    async fn retry_safe_requires_failed_certain_work_and_ignores_inherited_calls() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let mut run = failed("no-effects");
        assert!(store.module_retry_safe(&run).await.unwrap());
        run["input"] =
            json!([{"type":"function_call","name":"file_write","call_id":"previous-run"}]);
        assert!(
            store.module_retry_safe(&run).await.unwrap(),
            "inherited history is not current-run evidence"
        );
        for status in [
            "queued",
            "running",
            "completed",
            "cancelled",
            "waiting_approval",
            "recovery",
        ] {
            run["status"] = json!(status);
            assert!(!store.module_retry_safe(&run).await.unwrap(), "{status}");
        }
        run["status"] = json!("failed");
        run["uncertain"] = json!(true);
        assert!(!store.module_retry_safe(&run).await.unwrap());
        run["uncertain"] = json!(false);
        run["pending"] = json!({"name":"file_write"});
        assert!(!store.module_retry_safe(&run).await.unwrap());
        run["pending"] = json!({"name":"file_read"});
        assert!(store.module_retry_safe(&run).await.unwrap());
        assert!(!store
            .module_retry_safe(&json!({"id":"missing-session","status":"failed"}))
            .await
            .unwrap());
    }
    #[tokio::test]
    async fn retry_safe_accepts_current_run_read_pairs_and_interrupted_reads() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        interaction(
            &store,
            "read",
            "call",
            json!({"type":"function_call","name":"file_read","call_id":"read-1"}),
        )
        .await;
        assert!(store.module_retry_safe(&failed("read")).await.unwrap());
        interaction(
            &store,
            "read",
            "output",
            json!({"type":"function_call_output","call_id":"read-1","output":"Evidence"}),
        )
        .await;
        assert!(store.module_retry_safe(&failed("read")).await.unwrap());
        interaction(
            &store,
            "unrelated",
            "write",
            json!({"type":"function_call","name":"file_write","call_id":"write-1"}),
        )
        .await;
        assert!(
            store.module_retry_safe(&failed("read")).await.unwrap(),
            "another run's write cannot contaminate this retry"
        );
    }
    #[tokio::test]
    async fn retry_safe_rejects_consequential_unknown_and_ambiguous_calls() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        for (rid, item) in [
            (
                "write",
                json!({"type":"function_call","name":"file_write","call_id":"c"}),
            ),
            (
                "unknown",
                json!({"type":"function_call","name":"uninstalled_tool","call_id":"c"}),
            ),
            (
                "missing-name",
                json!({"type":"function_call","call_id":"c"}),
            ),
            (
                "missing-id",
                json!({"type":"function_call","name":"file_read"}),
            ),
            (
                "empty-id",
                json!({"type":"function_call","name":"file_read","call_id":""}),
            ),
            (
                "oversized-id",
                json!({"type":"function_call","name":"file_read","call_id":"x".repeat(257)}),
            ),
            (
                "orphan",
                json!({"type":"function_call_output","call_id":"unknown","output":"Possibly an effect"}),
            ),
        ] {
            interaction(&store, rid, "item", item).await;
            assert!(
                !store.module_retry_safe(&failed(rid)).await.unwrap(),
                "{rid}"
            );
        }
        interaction(
            &store,
            "mismatch",
            "call",
            json!({"type":"function_call","name":"file_read","call_id":"read"}),
        )
        .await;
        interaction(&store,"mismatch","output",json!({"type":"function_call_output","call_id":"different","output":"Ambiguous evidence"})).await;
        assert!(!store.module_retry_safe(&failed("mismatch")).await.unwrap());
        for rid in ["duplicate-call", "duplicate-output"] {
            interaction(
                &store,
                rid,
                "call",
                json!({"type":"function_call","name":"file_read","call_id":"same"}),
            )
            .await;
            interaction(
                &store,
                rid,
                "output",
                json!({"type":"function_call_output","call_id":"same","output":"First"}),
            )
            .await;
            let duplicate = if rid == "duplicate-call" {
                json!({"type":"function_call","name":"file_read","call_id":"same"})
            } else {
                json!({"type":"function_call_output","call_id":"same","output":"Second"})
            };
            interaction(&store, rid, "duplicate", duplicate).await;
            assert!(!store.module_retry_safe(&failed(rid)).await.unwrap());
        }
    }
    #[tokio::test]
    async fn retry_safe_rejects_wrong_session_oversized_and_excessive_evidence() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        interaction(
            &store,
            "wrong-session",
            "call",
            json!({"type":"function_call","name":"file_read","call_id":"c"}),
        )
        .await;
        sqlx::query(
            "UPDATE interactions SET session_id='different-session' WHERE run_id='wrong-session'",
        )
        .execute(&store.pool)
        .await
        .unwrap();
        assert!(!store
            .module_retry_safe(&failed("wrong-session"))
            .await
            .unwrap());
        interaction(
            &store,
            "oversized",
            "message",
            json!({"type":"message","content":"x".repeat(65536)}),
        )
        .await;
        assert!(!store.module_retry_safe(&failed("oversized")).await.unwrap());
        let mut tx = store.pool.begin().await.unwrap();
        for index in 0..513 {
            store
                .insert_interaction(
                    &mut tx,
                    "retry-session",
                    "too-many",
                    &format!("message:{index}"),
                    &json!({"type":"message","content":"Bounded"}),
                )
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        assert!(!store.module_retry_safe(&failed("too-many")).await.unwrap());
    }
    #[tokio::test]
    async fn retry_safe_propagates_authenticated_record_damage() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        interaction(
            &store,
            "damaged",
            "item",
            json!({"type":"message","content":"Evidence"}),
        )
        .await;
        sqlx::query("UPDATE interactions SET item=? WHERE run_id='damaged'")
            .bind(vec![0u8; 32])
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(
            store.module_retry_safe(&failed("damaged")).await.is_err(),
            "damaged evidence must not authorize a retry"
        );
    }
}
