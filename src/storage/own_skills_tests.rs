//! Tests of `webagent_storage_host::own_skills` that open the whole app's `Store`.
use crate::store::StoreRootExt;
use serde_json::json;

#[tokio::test]
async fn self_edits_obey_lock_revision_and_retry_receipt() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    let store = &app.store;
    let first = store
        .self_edit_prompt_slot("self_notes", "hello", "replace", 0, "call_one", "run_scope")
        .await
        .unwrap();
    assert_eq!(first["output"]["revision"], 1);
    assert_eq!(
        store
            .self_edit_prompt_slot("self_notes", "hello", "replace", 0, "call_one", "run_scope")
            .await
            .unwrap(),
        first
    );
    assert!(store
        .self_edit_prompt_slot(
            "self_notes",
            "different",
            "replace",
            0,
            "call_one",
            "run_scope"
        )
        .await
        .is_err());
    assert!(store
        .self_edit_prompt_slot("self_notes", "stale", "replace", 0, "call_two", "run_scope")
        .await
        .is_err());
    let locked = store
        .upsert_prompt_slot("self_notes", "admin lock", None, Some(true), None, 1)
        .await
        .unwrap();
    assert_eq!(locked["revision"], 2);
    assert!(store
        .self_edit_prompt_slot(
            "self_notes",
            "overwrite",
            "replace",
            2,
            "call_three",
            "run_scope"
        )
        .await
        .is_err());
    assert_eq!(
        store.get_prompt_slot("self_notes").await.unwrap().unwrap()["content"],
        "admin lock"
    );
}
#[tokio::test]
async fn own_skills_are_revisioned_and_remove_only_exact_agent_skill() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    let store = &app.store;
    let first = store
        .mutate_own_skill(
            "own_test_steps",
            Some("when testing"),
            Some("Do the thing"),
            Some("selectable"),
            0,
            false,
            "skill_one",
            "run_scope",
        )
        .await
        .unwrap();
    assert_eq!(first["output"]["skill"]["revision"], 1);
    assert_eq!(
        store
            .mutate_own_skill(
                "own_test_steps",
                Some("when testing"),
                Some("Do the thing"),
                Some("selectable"),
                0,
                false,
                "skill_one",
                "run_scope"
            )
            .await
            .unwrap(),
        first
    );
    assert!(store
        .mutate_own_skill(
            "own_test_steps",
            None,
            Some("stale"),
            None,
            0,
            false,
            "skill_two",
            "run_scope"
        )
        .await
        .is_err());
    assert_eq!(
        store
            .load_own_skill("own_test_steps")
            .await
            .unwrap()
            .unwrap()["instructions"],
        "Do the thing"
    );
    assert!(store
        .mutate_own_skill(
            "own_test_steps",
            None,
            None,
            None,
            1,
            true,
            "skill_one",
            "different_run"
        )
        .await
        .is_err());
    store
        .mutate_own_skill(
            "own_test_steps",
            None,
            None,
            None,
            1,
            true,
            "skill_three",
            "run_scope",
        )
        .await
        .unwrap();
    assert!(store
        .load_own_skill("own_test_steps")
        .await
        .unwrap()
        .is_none());
    // A new skill needs the prefix; one saved before the rule can still be changed and removed.
    let save = |name: &'static str, revision: i64, remove: bool, call: &'static str| {
        store.mutate_own_skill(
            name,
            Some("when testing"),
            Some("Do the thing"),
            None,
            revision,
            remove,
            call,
            "run_scope",
        )
    };
    let refused = save("old_steps", 0, false, "skill_four").await.unwrap_err();
    assert!(refused.to_string().contains("start with own_"));
    save("own_steps", 0, false, "skill_five").await.unwrap();
    let key = format!("agent:{}:own_skills", store.current_agent_id());
    let mut saved = store.get(&key).await.unwrap().unwrap();
    saved["skills"][0]["name"] = json!("old_steps");
    store.put(&key, &saved).await.unwrap();
    save("old_steps", 1, false, "skill_six").await.unwrap();
    save("old_steps", 2, true, "skill_seven").await.unwrap();
}
