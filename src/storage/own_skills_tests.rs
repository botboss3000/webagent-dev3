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

/// Instruction history (`webagent_storage_host::prompt_versions`): every writer is recorded,
/// at most 50 kept, deletion leaves a marker and a locked slot refuses it.
#[tokio::test]
async fn prompt_versions_record_every_writer_and_cap_at_50() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    let store = &app.store;
    // An agent tool's edit is recorded as such.
    store
        .self_edit_prompt_slot("notes", "from the agent", "replace", 0, "call_v", "run_v")
        .await
        .unwrap();
    let mut revision = 1;
    for n in 0..55 {
        let slot = store
            .upsert_prompt_slot("notes", &format!("text {n}"), None, None, None, revision)
            .await
            .unwrap();
        revision = slot["revision"].as_i64().unwrap();
    }
    let versions = store.prompt_versions("notes").await.unwrap();
    assert_eq!(versions.len(), 50);
    assert_eq!(versions[0]["preview"], "text 54");
    assert_eq!(versions[0]["via"], "page");
    let newest = versions[0]["seq"].as_i64().unwrap();
    assert_eq!(
        store
            .prompt_version_text("notes", newest)
            .await
            .unwrap()
            .as_deref(),
        Some("text 54")
    );
    // Delete history: the current text stays, one marker says who removed how many.
    let removed = store
        .delete_prompt_versions("notes", "admin", 1)
        .await
        .unwrap();
    assert_eq!(removed, 50);
    let left = store.prompt_versions("notes").await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["deleted"], true);
    assert_eq!(left[0]["note"], "History deleted: 50 versions");
    assert_eq!(
        store.get_prompt_slot("notes").await.unwrap().unwrap()["content"],
        "text 54"
    );
}

#[tokio::test]
async fn first_save_keeps_the_text_from_before_history_and_tool_edits_say_so() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    let store = &app.store;
    store
        .self_edit_prompt_slot("own", "agent wrote this", "replace", 0, "call_w", "run_w")
        .await
        .unwrap();
    let versions = store.prompt_versions("own").await.unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0]["via"], "agent_tool");
    store
        .upsert_prompt_slot("own", "owner fixed it", None, None, None, 1)
        .await
        .unwrap();
    let versions = store.prompt_versions("own").await.unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[1]["preview"], "agent wrote this");
}

#[tokio::test]
async fn locked_slot_refuses_delete_history() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    let store = &app.store;
    store
        .upsert_prompt_slot("rules", "fixed", None, Some(true), None, 0)
        .await
        .unwrap();
    assert!(store
        .delete_prompt_versions("rules", "admin", 1)
        .await
        .is_err());
    assert_eq!(store.prompt_versions("rules").await.unwrap().len(), 1);
}

#[tokio::test]
async fn deleting_a_text_from_before_history_keeps_it_restorable() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    let store = &app.store;
    store
        .upsert_prompt_slot("old", "written before history", None, None, None, 0)
        .await
        .unwrap();
    // As if saved before this release: no version holds the text.
    sqlx::query("DELETE FROM agent_prompt_versions")
        .execute(&store.agent_pool)
        .await
        .unwrap();
    assert!(store.delete_prompt_slot("old", 1).await.unwrap());
    let versions = store.prompt_versions("old").await.unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0]["preview"], "written before history");
    assert_eq!(versions[0]["via"], "earlier");
}

#[tokio::test]
async fn saves_marked_as_agent_tool_are_recorded_so() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    let store = &app.store;
    store
        .upsert_prompt_slot_via(
            "tooled",
            "from edit_agent_prompt",
            None,
            None,
            None,
            0,
            "agent_tool",
        )
        .await
        .unwrap();
    assert_eq!(
        store.prompt_versions("tooled").await.unwrap()[0]["via"],
        "agent_tool"
    );
}
