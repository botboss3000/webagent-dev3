//! Tests of `webagent_storage_host::base_task` that open the whole app's `Store`.
use super::*;
#[tokio::test]
async fn artifact_cas_replay_and_run_fences() {
    let (_root, app) = crate::runtime_tests::fixture_uninitialized().await;
    let store = &app.store;
    for sid in ["owned", "foreign"] {
        store
            .put(
                &format!("session:{sid}"),
                &json!({"id":sid,"agent_id":"shared_default",
            "status":"active","created_at":1}),
            )
            .await
            .unwrap();
    }
    let running = |sid: &str, state: &str| {
        json!({"id":"r","session_id":sid,
        "agent_id":"shared_default","status":state,"generation":"g",
        "lease_epoch":0,"pending":{"id":"call-1","state":"executing"}})
    };
    store
        .put("run:r", &running("owned", "running"))
        .await
        .unwrap();
    let artifact = json!({"title":"Choose","fields":[]});
    let first = store
        .base_write_artifact(
            "owned",
            "r",
            "call-1",
            "g",
            "component",
            "card",
            0,
            &artifact,
        )
        .await
        .unwrap();
    assert_eq!(first["revision"], 1);
    assert_eq!(
        store
            .base_component("owned", "card")
            .await
            .unwrap()
            .unwrap()["revision"],
        1
    );
    assert_eq!(
        store
            .base_write_artifact(
                "owned",
                "r",
                "call-1",
                "g",
                "component",
                "card",
                0,
                &artifact
            )
            .await
            .unwrap(),
        first
    );
    assert!(store
        .base_write_artifact(
            "owned",
            "r",
            "call-1",
            "g",
            "component",
            "card",
            0,
            &json!({"different":true})
        )
        .await
        .is_err());
    // The next dispatched call has a fresh ID but must supply revision 1.
    let mut next_run = running("owned", "running");
    next_run["pending"]["id"] = json!("call-2");
    store.put("run:r", &next_run).await.unwrap();
    assert!(store
        .base_write_artifact(
            "owned",
            "r",
            "call-2",
            "g",
            "component",
            "card",
            0,
            &artifact
        )
        .await
        .is_err());
    assert!(store
        .base_write_artifact(
            "owned",
            "r",
            "call-2",
            "old-generation",
            "component",
            "card",
            1,
            &artifact
        )
        .await
        .is_err());
    store
        .put("run:r", &running("owned", "completed"))
        .await
        .unwrap();
    // A committed write replays after completion; a new write is fenced.
    assert_eq!(
        store
            .base_write_artifact(
                "owned",
                "r",
                "call-1",
                "g",
                "component",
                "card",
                0,
                &artifact
            )
            .await
            .unwrap(),
        first
    );
    assert!(store
        .base_write_artifact(
            "owned",
            "r",
            "call-2",
            "g",
            "component",
            "card",
            1,
            &artifact
        )
        .await
        .is_err());
}

#[tokio::test]
async fn component_projection_is_user_and_session_scoped() {
    let (_root, app) = crate::runtime_tests::fixture_uninitialized().await;
    let owner = app
        .store
        .create_user_account("base-owner", "long-fixture-hash-placeholder")
        .await
        .unwrap();
    let other = app
        .store
        .create_user_account("base-other", "long-fixture-hash-placeholder")
        .await
        .unwrap();
    let first = app
        .store
        .for_user(owner["user_id"].as_str().unwrap())
        .await
        .unwrap();
    let second = app
        .store
        .for_user(other["user_id"].as_str().unwrap())
        .await
        .unwrap();
    for store in [&first, &second] {
        store
            .put(
                "session:s",
                &json!({"id":"s","status":"active","agent_id":"shared_default","created_at":1}),
            )
            .await
            .unwrap();
        store.put("run:r",&json!({"id":"r","session_id":"s","agent_id":"shared_default",
            "status":"running","generation":"g","lease_epoch":0,"pending":{"id":"call-1","state":"executing"}})).await.unwrap();
    }
    let display = json!({"id":"plan-overview","type":"status","title":"Plan",
        "data":{"sections":[{"label":"Goal","value":"Private"}]},"authority":"display_only"});
    first
        .base_write_artifact(
            "s",
            "r",
            "call-1",
            "g",
            "component",
            "plan-overview",
            0,
            &display,
        )
        .await
        .unwrap();
    let projected = first.base_chat_components("s").await.unwrap();
    assert_eq!(projected.len(), 1);
    assert_eq!(
        projected[0]["component"]["data"]["sections"][0]["value"],
        "Private"
    );
    assert!(second.base_chat_components("s").await.unwrap().is_empty());
    assert!(first.base_chat_components("missing").await.is_err());
}
