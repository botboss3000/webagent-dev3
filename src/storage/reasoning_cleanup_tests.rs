//! Tests of `webagent_storage_host::reasoning_cleanup` that open the whole app's `Store`.
use super::*;
#[tokio::test]
async fn cleanup_failure_rolls_back_and_keeps_the_job() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    store
        .put(
            "session:s",
            &json!({"id":"s","checkpoint_input":[],"checkpoint_through":0}),
        )
        .await
        .unwrap();
    let reason = json!({"type":"reasoning","id":"old","encrypted_content":"secret"});
    store
        .put(
            "run:old",
            &json!({"id":"old","session_id":"s","status":"completed",
        "input":[reason],"run_revision":0,"updated_at":1}),
        )
        .await
        .unwrap();
    let mut tx = store.pool.begin().await.unwrap();
    store
        .insert_interaction(&mut tx, "s", "old", "model:1:0", &reason)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let source = vec![json!({"role":"user","content":"old"}), reason.clone()];
    let mut run = json!({"id":"active","session_id":"s","status":"running",
        "input":[{"role":"user","content":"summary"}],"compactions":1,"updated_at":2});
    store
        .save_run(
            &mut run,
            "context_compacted",
            &json!({"run_id":"active",
        "segment_id":"active-1","source_digest":webagent_configuration::digest(&source),
        "source":source,"dropped_items":2}),
        )
        .await
        .unwrap();
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT item FROM interactions WHERE session_id='s'")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE interactions SET item=x'00' WHERE session_id='s'")
        .execute(&store.pool)
        .await
        .unwrap();
    assert!(store.cleanup_one_reasoning().await.is_err());
    let queued: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM reasoning_cleanup")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert_eq!(queued, 1);
    sqlx::query("UPDATE interactions SET item=? WHERE session_id='s'")
        .bind(sealed)
        .execute(&store.pool)
        .await
        .unwrap();
    assert!(store.cleanup_one_reasoning().await.unwrap());
    let raw: Vec<u8> = sqlx::query_scalar("SELECT item FROM interactions WHERE session_id='s'")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert_eq!(store.unseal(&raw).unwrap()["type"], "reasoning_redacted");
}

#[tokio::test]
async fn compacted_reasoning_is_retired_after_reopen_without_changing_tail() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    store
        .put(
            "session:s",
            &json!({"id":"s","checkpoint_input":[],"checkpoint_through":0}),
        )
        .await
        .unwrap();
    let reason = json!({"type":"reasoning","id":"rs-old","encrypted_content":"opaque-secret"});
    let deepseek = json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":"answer"}],
        "deepseek_reasoning":"private-thought"});
    let source = vec![
        json!({"role":"user","content":"old"}),
        reason.clone(),
        deepseek.clone(),
    ];
    let tail = json!({"type":"reasoning","id":"rs-new","encrypted_content":"keep-me"});
    for rid in ["old-1", "old-2"] {
        store
            .put(
                &format!("run:{rid}"),
                &json!({"id":rid,"session_id":"s","status":"completed",
            "input":source,"run_revision":0,"updated_at":1}),
            )
            .await
            .unwrap();
    }
    let mut with_duplicate = source.clone();
    with_duplicate.push(reason.clone());
    store
        .put(
            "run:old-dup",
            &json!({"id":"old-dup","session_id":"s","status":"completed",
        "input":with_duplicate,"run_revision":0,"updated_at":1}),
        )
        .await
        .unwrap();
    let mut tx = store.pool.begin().await.unwrap();
    store
        .insert_interaction(&mut tx, "s", "old-2", "model:1:0", &reason)
        .await
        .unwrap();
    store
        .insert_interaction(&mut tx, "s", "old-2", "model:1:1", &deepseek)
        .await
        .unwrap();
    store
        .insert_interaction(&mut tx, "s", "old-dup", "model:1:0", &reason)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut run = json!({"id":"active","session_id":"s","status":"running","input":[
        {"role":"user","content":"summary"},tail],"compactions":1,"updated_at":2});
    store
        .save_run(
            &mut run,
            "context_compacted",
            &json!({"run_id":"active",
        "segment_id":"active-1","source_digest":webagent_configuration::digest(&source),
        "source":source,"dropped_items":3}),
        )
        .await
        .unwrap();
    let segment = store
        .get("compaction_segment:s:active-1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(segment["schema_version"], 2);
    assert_eq!(segment["source"].as_array().unwrap().len(), 2);
    assert!(!segment.to_string().contains("opaque-secret"));
    assert!(!segment.to_string().contains("private-thought"));
    let events = store.events("s", 0).await.unwrap();
    assert!(events
        .iter()
        .any(|event| event["kind"] == "context_compacted"));
    assert!(!json!(events).to_string().contains("opaque-secret"));
    drop(store);
    let reopened = Store::open(root.path()).await.unwrap();
    assert!(reopened.cleanup_one_reasoning().await.unwrap());
    assert!(!reopened.cleanup_one_reasoning().await.unwrap());
    // Finished runs are stored without an input copy, so no reasoning remains in them.
    for rid in ["old-1", "old-2", "old-dup"] {
        let saved = reopened.get(&format!("run:{rid}")).await.unwrap().unwrap();
        assert_eq!(saved["input"], json!([]));
    }
    let active = reopened.get("run:active").await.unwrap().unwrap();
    assert_eq!(active["input"][1]["encrypted_content"], "keep-me");
    let items = sqlx::query("SELECT item FROM interactions WHERE session_id='s' ORDER BY seq")
        .fetch_all(&reopened.pool)
        .await
        .unwrap();
    assert_eq!(
        reopened
            .unseal(&items[0].get::<Vec<u8>, _>("item"))
            .unwrap()["type"],
        "reasoning_redacted"
    );
    assert!(reopened
        .unseal(&items[1].get::<Vec<u8>, _>("item"))
        .unwrap()
        .get("deepseek_reasoning")
        .is_none());
    assert_eq!(
        reopened
            .unseal(&items[2].get::<Vec<u8>, _>("item"))
            .unwrap()["encrypted_content"],
        "opaque-secret"
    );
    let events = reopened.events("s", 0).await.unwrap();
    let done = events
        .iter()
        .find(|event| event["kind"] == "reasoning_cleanup_completed")
        .unwrap();
    assert_eq!(done["payload"]["interaction_items"], 2);
    assert!(done["payload"]["logical_bytes_removed"].as_u64().unwrap() > 0);
    assert_eq!(
        reopened.reasoning_cleanup_total("s").await.unwrap(),
        done["payload"]["logical_bytes_removed"].as_u64().unwrap()
    );
    assert!(!json!(events).to_string().contains("opaque-secret"));
    assert!(!json!(events).to_string().contains("private-thought"));
}
