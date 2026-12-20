//! Tests of `webagent_storage_host::activity` that open the whole app's `Store`.
use super::*;
use webagent_storage_host::activity::echoed_steps;
/// Messages the chat shows (a bubble's repeated messages, the final reply) and the publish
/// control leave activity groups; private notes stay.
#[tokio::test]
async fn chat_shown_messages_and_publish_control_leave_activity_groups() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    store
        .put(
            "session:s",
            &json!({"id":"s","agent_id":"shared_default","status":"active"}),
        )
        .await
        .unwrap();
    let note = |text: &str| json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]});
    let mut tx = store.pool.begin().await.unwrap();
    store
        .insert_chat(&mut tx, "s", "r", "user", &json!("Hello"))
        .await
        .unwrap();
    for (step, item) in [
        ("model:1:0", note("private note")),
        ("model:2:0", note("Plan: do X")),
        (
            "model:2:1",
            json!({"type":"function_call","call_id":"p1","name":"publish_main_message","arguments":"{}"}),
        ),
        (
            "tool:p1",
            json!({"type":"function_call_output","call_id":"p1","output":"{}"}),
        ),
    ] {
        store
            .insert_interaction(&mut tx, "s", "r", step, &item)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let mut run = json!({"id":"r","session_id":"s","status":"running","generation":"g","lease_epoch":0,"input":[],"turns":2});
    store
        .save_run(
            &mut run,
            "working_message",
            &json!({"id":"working:r:2:0:echo:0","text":"Plan: do X"}),
        )
        .await
        .unwrap();
    let mut tx = store.pool.begin().await.unwrap();
    store
        .insert_interaction(&mut tx, "s", "r", "model:3:0", &note("All done"))
        .await
        .unwrap();
    store
        .insert_chat(&mut tx, "s", "r", "assistant", &json!("All done"))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let data = store.private_activity("s", 0, false).await.unwrap();
    let messages = data["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["kind"] == "agent_step_end")
        .map(|event| {
            (
                event["payload"]["content"].clone(),
                event["payload"]["in_chat"].clone(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        messages,
        vec![
            (json!("private note"), json!(false)),
            (json!("Plan: do X"), json!(true)),
            (json!("All done"), json!(true))
        ]
    );
    // Each model item carries the turn that wrote it, so the page can split steps per loop.
    let turn_of = |kind: &str, field: &str, value: &str| {
        data["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|event| event["kind"] == kind && event["payload"][field] == value)
            .map(|event| event["turn"].clone())
    };
    assert_eq!(
        turn_of("agent_step_end", "content", "private note"),
        Some(json!(1))
    );
    assert_eq!(turn_of("tool_call", "tool_call_id", "p1"), Some(json!(2)));
    assert_eq!(
        turn_of("tool_result", "tool_call_id", "p1"),
        Some(Value::Null)
    );
    let summary = store.private_activity_summary("s", 0, None).await.unwrap();
    let (tools, updates) =
        summary["segments"]
            .as_array()
            .unwrap()
            .iter()
            .fold((0, 0), |(tools, updates), segment| {
                (
                    tools + segment["counts"]["tools"].as_u64().unwrap(),
                    updates + segment["counts"]["updates"].as_u64().unwrap(),
                )
            });
    assert_eq!((tools, updates), (0, 1));
    assert_eq!(
        echoed_steps("working:r:auto:3:1"),
        vec![("r".to_owned(), "model:3:1".to_owned())]
    );
    assert!(echoed_steps("working:r:2:0").is_empty());
}
/// A sub agent start is counted as a sub agent, leaving the group's tool count to real tools.
#[tokio::test]
async fn sub_agent_spawn_calls_count_apart_from_tools() {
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
    for (step, item) in [
        (
            "tool:s1",
            json!({"type":"function_call","call_id":"s1","name":"start_spawn","arguments":"{}"}),
        ),
        (
            "tool:s1:out",
            json!({"type":"function_call_output","call_id":"s1","output":"{}"}),
        ),
        (
            "tool:t1",
            json!({"type":"function_call","call_id":"t1","name":"file_read","arguments":"{}"}),
        ),
        (
            "tool:t1:out",
            json!({"type":"function_call_output","call_id":"t1","output":"{}"}),
        ),
    ] {
        store
            .insert_interaction(&mut tx, "s", "r", step, &item)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let summary = store.private_activity_summary("s", 0, None).await.unwrap();
    let counts = &summary["segments"][0]["counts"];
    assert_eq!(
        (counts["tools"].as_u64(), counts["subagents"].as_u64()),
        (Some(1), Some(1))
    );
}
#[tokio::test]
async fn compaction_rows_show_in_activity_but_not_in_context() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    store
        .put(
            "session:s",
            &json!({"id":"s","agent_id":"shared_default","status":"active"}),
        )
        .await
        .unwrap();
    let reply = json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":"done"}]});
    let mut tx = store.pool.begin().await.unwrap();
    store
        .insert_interaction(&mut tx, "s", "r", "model:1:0", &reply)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let before = store.context("s").await.unwrap();
    let mut tx = store.pool.begin().await.unwrap();
    let call = json!({"type":"compaction_call","model":"system-model","input_bytes":12});
    let result = json!({"type":"compaction_result","summary":"Summary text"});
    store
        .insert_interaction(&mut tx, "s", "r", "compaction:1:x:call", &call)
        .await
        .unwrap();
    store
        .insert_interaction(&mut tx, "s", "r", "compaction:1:x:result", &result)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    // Both the cached cursor path and a cold rebuild skip the rows.
    assert_eq!(store.context("s").await.unwrap(), before);
    let cold = Store::open(root.path()).await.unwrap();
    assert_eq!(cold.context("s").await.unwrap(), before);
    let events = store.private_run_activity("s", "r", 0).await.unwrap()["events"].clone();
    let kinds: Vec<_> = events
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].clone())
        .collect();
    assert_eq!(
        kinds,
        [
            json!("agent_step_end"),
            json!("compaction_call"),
            json!("compaction_result")
        ]
    );
    assert_eq!(events[1]["payload"]["model"], "system-model");
    assert_eq!(events[2]["payload"]["summary"], "Summary text");
    // A scheduled retry is an activity-only row too: counted, flagged as the group's latest
    // state, and kept out of the model's context.
    let retry = json!({"type":"retry_scheduled","attempt":1,"of":2,"wait_seconds":8,
        "error":"Bridge provider overloaded","backup":false,"auto_resume":false,
        "offline":false,"model":"m","provider":"p","route":"r","call":1,"elapsed_seconds":4});
    let mut tx = store.pool.begin().await.unwrap();
    store
        .insert_interaction(&mut tx, "s", "r", "retry:1", &retry)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(store.context("s").await.unwrap(), before);
    let summary = store.private_activity_summary("s", 0, None).await.unwrap();
    let group = &summary["segments"][0];
    assert_eq!(
        (
            group["counts"]["retries"].as_u64(),
            group["retrying"].as_str()
        ),
        (Some(1), Some("retry"))
    );
    let events = store.private_run_activity("s", "r", 0).await.unwrap()["events"].clone();
    assert_eq!(events[3]["kind"], "retry_scheduled");
    assert_eq!(events[3]["payload"]["wait_seconds"], 8);
    // What failed and where, and whether the wait is for a returning paired client, reach
    // the chat so the row and the countdown can say so.
    assert_eq!(
        (
            events[3]["payload"]["offline"].as_bool(),
            events[3]["payload"]["model"].as_str(),
            events[3]["payload"]["route"].as_str(),
            events[3]["payload"]["call"].as_u64(),
            events[3]["payload"]["elapsed_seconds"].as_u64(),
        ),
        (Some(false), Some("m"), Some("r"), Some(1), Some(4))
    );
}
#[tokio::test]
async fn counts_recorded_calls_for_only_the_selected_agent() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    for (sid, agent) in [("first", "shared_default"), ("second", "other")] {
        store
            .put(
                &format!("session:{sid}"),
                &json!({"id":sid,"agent_id":agent,"status":"active","created_at":1}),
            )
            .await
            .unwrap();
    }
    let mut tx = store.pool.begin().await.unwrap();
    let call = json!({"type":"function_call","call_id":"c1","name":"file_read","arguments":"{}"});
    store
        .insert_interaction(&mut tx, "first", "r1", "model:1:0", &call)
        .await
        .unwrap();
    store
        .insert_interaction(&mut tx, "first", "r1", "model:1:0", &call)
        .await
        .unwrap();
    store
        .insert_interaction(
            &mut tx,
            "first",
            "r1",
            "model:1:1",
            &json!({"type":"message","content":"done"}),
        )
        .await
        .unwrap();
    store
        .insert_interaction(&mut tx, "second", "r2", "model:1:0", &call)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        store
            .tool_call_counts("shared_default")
            .await
            .unwrap()
            .get("file_read"),
        Some(&1)
    );
    assert_eq!(
        store
            .tool_call_counts("other")
            .await
            .unwrap()
            .get("file_read"),
        Some(&1)
    );
}
#[tokio::test]
async fn boundaries_split_at_promotion_and_retries_keep_original_anchor() {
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
    store
        .insert_chat(&mut tx, "s", "r", "user", &json!("Hello"))
        .await
        .unwrap();
    let first = json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":"PRIVATE step"}]});
    store
        .insert_interaction(&mut tx, "s", "r", "step:1", &first)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut run = json!({"id":"r","session_id":"s","status":"running","generation":"g","lease_epoch":0,"input":[],"turns":1});
    store
        .save_run(
            &mut run,
            "working_message",
            &json!({"id":"working:r:c1","text":"Promoted"}),
        )
        .await
        .unwrap();
    let mut tx = store.pool.begin().await.unwrap();
    store
        .insert_interaction(
            &mut tx,
            "s",
            "r",
            "step:2",
            &json!({"type":"function_call","call_id":"tool1","name":"read","arguments":"{}"}),
        )
        .await
        .unwrap();
    store
        .insert_interaction(&mut tx, "s", "r", "step:1", &first)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let data = store.private_activity("s", 0, false).await.unwrap();
    assert_eq!(data["events"].as_array().unwrap().len(), 2);
    assert_eq!(data["segments"].as_array().unwrap().len(), 2);
    assert_eq!(data["segments"][0]["boundary_item_id"], "user:r");
    assert_eq!(data["segments"][1]["boundary_item_id"], "working:r:c1");
    assert_eq!(data["segments"][0]["closed"], true);
    assert_eq!(data["events"][0]["payload"]["content"], "PRIVATE step");
    let bytes: Vec<u8> = sqlx::query_scalar("SELECT item FROM interactions WHERE step='step:1'")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("PRIVATE step"));
    let (chat, _) = store.chat_snapshot("s").await.unwrap();
    assert_eq!(chat.len(), 2);
    assert!(chat.iter().all(|r| !r.to_string().contains("PRIVATE step")));
    let next = store
        .private_activity("s", data["cursor"].as_i64().unwrap(), false)
        .await
        .unwrap();
    assert!(next["events"].as_array().unwrap().is_empty());
    assert_eq!(next["segments"], data["segments"]);
    drop(store);
    let reopened = Store::open(root.path()).await.unwrap();
    assert_eq!(
        reopened.private_activity("s", 0, false).await.unwrap(),
        data
    );
}
#[tokio::test]
async fn summary_counts_groups_without_events_and_selects_by_window_or_cursor() {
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
    store
        .insert_chat(&mut tx, "s", "r", "user", &json!("Hello"))
        .await
        .unwrap();
    let step = json!({"type":"message","role":"assistant","content":"PRIVATE step"});
    store
        .insert_interaction(&mut tx, "s", "r", "step:1", &step)
        .await
        .unwrap();
    store
        .insert_interaction(
            &mut tx,
            "s",
            "r",
            "step:2",
            &json!({"type":"function_call","call_id":"t1","name":"read","arguments":"{}"}),
        )
        .await
        .unwrap();
    store
        .insert_interaction(
            &mut tx,
            "s",
            "r",
            "step:3",
            &json!({"type":"function_call_output","call_id":"t1","output":"ok"}),
        )
        .await
        .unwrap();
    store
        .insert_interaction(
            &mut tx,
            "s",
            "r",
            "step:4",
            &json!({"type":"function_call","call_id":"t2","name":"list","arguments":"{}"}),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut run = json!({"id":"r","session_id":"s","status":"running","generation":"g","lease_epoch":0,"input":[],"turns":1});
    store
        .save_run(
            &mut run,
            "working_message",
            &json!({"id":"working:r:c1","text":"Promoted"}),
        )
        .await
        .unwrap();
    let mut tx = store.pool.begin().await.unwrap();
    store
        .insert_interaction(&mut tx, "s", "r", "step:5", &step)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let full = store.private_activity("s", 0, false).await.unwrap();
    let first = store
        .private_activity_summary("s", 0, Some(&["user:r".to_owned()]))
        .await
        .unwrap();
    assert!(
        !first.to_string().contains("PRIVATE step"),
        "summaries carry no event content"
    );
    let segments = first["segments"].as_array().unwrap();
    assert_eq!(segments.len(), 1);
    assert_eq!(segments[0]["counts"]["tools"], 2);
    assert_eq!(segments[0]["counts"]["updates"], 1);
    assert_eq!(
        (
            segments[0]["closed"].clone(),
            segments[0]["latest"].clone(),
            segments[0]["last_of_run"].clone()
        ),
        (json!(true), json!(false), json!(false))
    );
    assert_eq!(first["cursor"], full["cursor"]);
    let empty = store
        .private_activity_summary("s", 0, Some(&[]))
        .await
        .unwrap();
    assert!(empty["segments"].as_array().unwrap().is_empty());
    assert_eq!(empty["cursor"], full["cursor"]);
    let changed = store
        .private_activity_summary("s", full["segments"][0]["last_seq"].as_i64().unwrap(), None)
        .await
        .unwrap();
    let changed = changed["segments"].as_array().unwrap();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0]["boundary_item_id"], "working:r:c1");
    assert_eq!(changed[0]["counts"]["updates"], 1);
    assert_eq!(changed[0]["latest"], true);
    assert_eq!(changed[0]["last_of_run"], true);
    assert!(store
        .private_activity_summary("s", full["cursor"].as_i64().unwrap(), None)
        .await
        .unwrap()["segments"]
        .as_array()
        .unwrap()
        .is_empty());
}
async fn stored_rows(store: &Store) -> (i64, i64) {
    let rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM activity_summaries WHERE session_id='s'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
    let mark: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(through_seq),0) FROM activity_summary_marks WHERE session_id='s'",
    )
    .fetch_one(&store.pool)
    .await
    .unwrap();
    (rows, mark)
}
async fn set_status(store: &Store, status: &str) {
    sqlx::query("INSERT INTO run_index(id,session_id,status,updated_at) VALUES('r','s',?,1) ON CONFLICT(id) DO UPDATE SET status=excluded.status")
        .bind(status)
        .execute(&store.pool)
        .await
        .unwrap();
}
/// Finished groups are stored once and read back unchanged; a run that writes again is
/// counted afresh, and a deleted message clears stored groups so they rebuild.
#[tokio::test]
async fn ended_groups_are_stored_and_rebuilt_after_resume_or_delete() {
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
    store
        .insert_chat(&mut tx, "s", "r", "user", &json!("Hello"))
        .await
        .unwrap();
    store
        .insert_interaction(
            &mut tx,
            "s",
            "r",
            "step:1",
            &json!({"type":"function_call","call_id":"t1","name":"read","arguments":"{}"}),
        )
        .await
        .unwrap();
    store
        .insert_interaction(
            &mut tx,
            "s",
            "r",
            "step:2",
            &json!({"type":"function_call_output","call_id":"t1","output":"ok"}),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    set_status(&store, "completed").await;
    let first = store.private_activity_summary("s", 0, None).await.unwrap();
    assert_eq!(first["segments"][0]["counts"]["tools"], 1);
    let last = first["segments"][0]["last_seq"].as_i64().unwrap();
    assert_eq!(stored_rows(&store).await, (1, last));
    assert_eq!(
        store.private_activity_summary("s", 0, None).await.unwrap(),
        first,
        "a stored group reads back unchanged"
    );
    for table in ["activity_summaries", "activity_summary_marks"] {
        sqlx::query(&format!("DELETE FROM {table}"))
            .execute(&store.pool)
            .await
            .unwrap();
    }
    assert_eq!(
        store.private_activity_summary("s", 0, None).await.unwrap(),
        first,
        "stored equals recomputed"
    );
    assert!(store
        .private_activity_summary("s", last, None)
        .await
        .unwrap()["segments"]
        .as_array()
        .unwrap()
        .is_empty());
    // A resumed run writes again: its group is counted afresh and not stored while open.
    set_status(&store, "running").await;
    let mut tx = store.pool.begin().await.unwrap();
    store
        .insert_interaction(
            &mut tx,
            "s",
            "r",
            "step:3",
            &json!({"type":"function_call","call_id":"t2","name":"list","arguments":"{}"}),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let resumed = store.private_activity_summary("s", 0, None).await.unwrap();
    assert_eq!(resumed["segments"][0]["counts"]["tools"], 2);
    assert_eq!(stored_rows(&store).await, (0, 0));
    set_status(&store, "completed").await;
    store.private_activity_summary("s", 0, None).await.unwrap();
    assert_eq!(stored_rows(&store).await.0, 1);
    // Deleting a message clears stored groups; they rebuild on the next read.
    let id: String = sqlx::query_scalar("SELECT id FROM chat WHERE session_id='s'")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    let mut tx = store.pool.begin().await.unwrap();
    store.remove_chat_row(&mut tx, "s", &id).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(stored_rows(&store).await, (0, 0));
    let rebuilt = store.private_activity_summary("s", 0, None).await.unwrap();
    assert_eq!(rebuilt["segments"][0]["boundary_item_id"], "user:r");
    assert_eq!(rebuilt["segments"][0]["counts"]["tools"], 2);
    assert_eq!(stored_rows(&store).await.0, 1);
    assert_eq!(store.activity_seq("s").await.unwrap(), rebuilt["cursor"]);
}
#[tokio::test]
async fn errors_filter_keeps_only_failed_results_and_paging() {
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
    for (step, item) in [
        (
            "model:1:0",
            json!({"type":"function_call","call_id":"a","name":"t","arguments":"{}"}),
        ),
        (
            "tool:a",
            json!({"type":"function_call_output","call_id":"a","output":r#"{"status":"ok"}"#}),
        ),
        (
            "model:1:1",
            json!({"type":"function_call","call_id":"b","name":"t","arguments":"{}"}),
        ),
        (
            "tool:b",
            json!({"type":"function_call_output","call_id":"b","output":r#"{"status":"error","error_kind":"bad"}"#}),
        ),
    ] {
        store
            .insert_interaction(&mut tx, "s", "r", step, &item)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let full = store.private_activity("s", 0, false).await.unwrap();
    let errors = store.private_activity("s", 0, true).await.unwrap();
    let events = errors["events"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["payload"]["tool_call_id"], "b");
    assert_eq!(events[0]["payload"]["status"], "error");
    assert_eq!(events[0]["payload"]["error_kind"], "bad");
    assert_eq!(full["events"][1]["payload"]["status"], "success");
    assert_eq!(
        (errors["cursor"].clone(), errors["has_more"].clone()),
        (full["cursor"].clone(), full["has_more"].clone())
    );
}
