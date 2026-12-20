//! Tests of `webagent_storage_host::execution_metadata` that open the whole app's `Store`.
use super::*;
#[tokio::test]
async fn atomic_encrypted_separate_recall_and_conflict_fenced() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    let item = json!({"type":"function_call_output","call_id":"call","output":"original"});
    let metadata =
        json!({"version":1,"rpc_calls":[{"peer":"tool-worker","id":"routing-original"}]});
    let mut tx = store.pool.begin().await.unwrap();
    store
        .insert_interaction(&mut tx, "s", "r", "tool:call", &item)
        .await
        .unwrap();
    store
        .attach_execution_metadata(&mut tx, "s", "r", "call", &metadata)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert!(store.tool_result("s", "r", "call").await.unwrap().is_none());
    let mut tx = store.pool.begin().await.unwrap();
    store
        .insert_interaction(&mut tx, "s", "r", "tool:call", &item)
        .await
        .unwrap();
    store
        .attach_execution_metadata(&mut tx, "s", "r", "call", &metadata)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let reopened = Store::open(root.path()).await.unwrap();
    assert_eq!(
        reopened.tool_result("s", "r", "call").await.unwrap(),
        Some(item)
    );
    let bytes: Vec<u8> = sqlx::query_scalar("SELECT execution_metadata FROM interactions")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("routing-original"));
    let activity = reopened.private_run_activity("s", "r", 0).await.unwrap();
    assert_eq!(activity["events"][0]["execution_metadata"], metadata);
    assert_eq!(activity["events"][0]["payload"]["output"], "original");
    let mut tx = store.pool.begin().await.unwrap();
    let mut changed = metadata.clone();
    changed["rpc_calls"][0]["id"] = json!("other");
    assert!(store
        .attach_execution_metadata(&mut tx, "s", "r", "call", &changed)
        .await
        .is_err());
    tx.rollback().await.unwrap();
    assert!(
        store.private_run_activity("other", "r", 0).await.unwrap()["events"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}
