//! Tests of `webagent_store_host::history_retention` that need the whole app (root split P2b kept them in the root).
#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use webagent_store_host::history_retention::*;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::storage_limits::HistoryRetentionStoreExt;

    async fn insert(store: &Store, run: &str, step: &str, item: Value) {
        let mut tx = store.pool.begin().await.unwrap();
        store
            .insert_interaction(&mut tx, "s", run, step, &item)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    async fn items(store: &Store) -> Vec<Value> {
        let rows = sqlx::query("SELECT item FROM interactions WHERE session_id='s' ORDER BY seq")
            .fetch_all(&store.pool)
            .await
            .unwrap();
        rows.iter()
            .map(|row| store.unseal(&row.get::<Vec<u8>, _>("item")).unwrap())
            .collect()
    }

    fn call(id: &str, name: &str, arguments: Value) -> Value {
        json!({"type":"function_call","call_id":id,"name":name,"arguments":arguments.to_string()})
    }

    fn output(id: &str, body: Value) -> Value {
        json!({"type":"function_call_output","call_id":id,"output":body.to_string()})
    }

    #[tokio::test]
    async fn rows_behind_the_fold_and_idle_sessions_are_trimmed_once() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let long = "line\n".repeat(400);
        // file_list is disposable in its tool.json; an unknown tool keeps everything.
        insert(
            &store,
            "r1",
            "a",
            call("c1", "file_list", json!({"path":"/code"})),
        )
        .await;
        insert(
            &store,
            "r1",
            "b",
            output("c1", json!({"status":"ok","output":long})),
        )
        .await;
        insert(&store, "r1", "c", call("c2", "no_such_tool", json!({}))).await;
        insert(
            &store,
            "r1",
            "d",
            output("c2", json!({"status":"ok","output":long})),
        )
        .await;
        insert(
            &store,
            "r2",
            "a",
            call("c3", "file_list", json!({"path":"/code"})),
        )
        .await;
        insert(
            &store,
            "r2",
            "b",
            output("c3", json!({"status":"ok","output":long})),
        )
        .await;
        store
            .put(
                "session:s",
                &json!({"id":"s","checkpoint_input":[],"checkpoint_through":4}),
            )
            .await
            .unwrap();
        let now = webagent_host_core::now() as i64;
        // Active session: only the rows behind the fold.
        assert_eq!(store.trim_history(7, now).await.unwrap(), 1);
        let saved = items(&store).await;
        let first: Value = serde_json::from_str(saved[1]["output"].as_str().unwrap()).unwrap();
        assert_eq!(first["status"], "ok");
        assert!(first.get("output").is_none() && first["retention"].is_string());
        assert!(saved[3]["output"].as_str().unwrap().len() > 2_000);
        assert!(saved[5]["output"].as_str().unwrap().len() > 2_000);
        // A later pass reads nothing new; an idle session is trimmed to its last row.
        assert_eq!(store.trim_history(7, now).await.unwrap(), 0);
        assert_eq!(
            store.trim_history(7, now + 8 * DAY_SECONDS).await.unwrap(),
            1
        );
        let saved = items(&store).await;
        assert!(saved[5]["output"].as_str().unwrap().len() < 400);
        assert_eq!(
            store.trim_history(7, now + 8 * DAY_SECONDS).await.unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn calls_the_compacted_conversation_still_carries_stay_whole() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let long = "line\n".repeat(400);
        for (run, id) in [("r1", "c1"), ("r1", "c2")] {
            insert(
                &store,
                run,
                &format!("{id}a"),
                call(id, "file_list", json!({"path":"/code"})),
            )
            .await;
            insert(
                &store,
                run,
                &format!("{id}b"),
                output(id, json!({"status":"ok","output":long})),
            )
            .await;
        }
        // A background fold applied after c2 ran: the fold point passes c2, but the
        // compacted conversation still carries c2 word for word.
        store
            .put(
                "session:s",
                &json!({"id":"s","checkpoint_through":4,
                    "checkpoint_input":[call("c2","file_list",json!({"path":"/code"})),
                        output("c2",json!({"status":"ok","output":long}))]}),
            )
            .await
            .unwrap();
        let now = webagent_host_core::now() as i64;
        assert_eq!(store.trim_history(7, now).await.unwrap(), 1);
        let saved = items(&store).await;
        assert!(saved[1]["output"]
            .as_str()
            .unwrap()
            .contains("original_sha256"));
        assert!(saved[3]["output"].as_str().unwrap().len() > 2_000);
    }
}
