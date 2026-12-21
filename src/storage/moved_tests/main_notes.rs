//! Tests of `webagent_store_host::main_notes` that need the whole app (root split P2b kept them in the root).
#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use webagent_store_host::main_notes::*;
#[cfg(test)]
mod transition_tests {
    use super::*;
    #[tokio::test]
    async fn interrupted_agent_transition_replays_exact_owner_receipt() {
        let (root, app) = crate::runtime_tests::fixture().await;
        let store = app.store.clone();
        let mut state = webagent_chat::main_chat::empty();
        state["revision"] = json!(1);
        state["settings"]["enabled"] = json!(true);
        state["session_id"] = json!("recovered");
        let pending = json!({"request":"recover-once","state":state,"previous_session":null,"expected_session_revision":null,
            "extra":[["session:recovered",{"id":"recovered","agent_id":"shared_default","title":"Main Chat","main_chat":true,"main_chat_agent_id":"shared_default"}]]});
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(PENDING)
            .bind(store.seal(&pending).unwrap())
            .execute(&store.agent_pool)
            .await
            .unwrap();
        let restored = Store::open(root.path()).await.unwrap();
        assert_eq!(
            restored.main_chat_state().await.unwrap()["session_id"],
            "recovered"
        );
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM docs WHERE key='session:recovered'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(count, 1);
        // Simulate the earlier durable journal surviving a crash after owner commit.
        sqlx::query("DELETE FROM docs WHERE key=?")
            .bind(KEY)
            .execute(&store.agent_pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(PENDING)
            .bind(store.seal(&pending).unwrap())
            .execute(&store.agent_pool)
            .await
            .unwrap();
        assert_eq!(
            restored.main_chat_state().await.unwrap()["session_id"],
            "recovered"
        );
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM docs WHERE key='session:recovered'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(count, 1);
    }
}
