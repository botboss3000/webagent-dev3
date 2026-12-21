//! Tests of `webagent_storage_host::mode_names` that open the whole app's `Store`.
use super::*;
use webagent_storage_host::mode_names::rename_agent_modes;

#[test]
fn old_mode_names_are_renamed_once() {
    let mut metadata = json!({"owner_id":"admin",
        "ability_modes":{"codebase_admin":"visible","web_access":"discoverable"},
        "skill_modes":{"codebase_admin":"visible","codebase_admin:ui_design":"off"},
        "tool_modes":{"file_read":"discoverable","file_edit":"off"},
        "capability_levels":{"revision":2,"levels":{"member":{
            "ability_exposure":{"*":"discoverable"},"tool_exposure":{"file_edit":"visible"},
            "skill_exposure":{}}}}});
    assert!(rename_agent_modes(&mut metadata));
    assert_eq!(metadata["ability_modes"]["codebase_admin"], "loaded");
    assert_eq!(metadata["ability_modes"]["web_access"], "on_request");
    assert_eq!(metadata["skill_modes"]["codebase_admin"], "loaded");
    assert_eq!(metadata["skill_modes"]["codebase_admin:ui_design"], "off");
    assert_eq!(metadata["tool_modes"]["file_read"], "on_request");
    let member = &metadata["capability_levels"]["levels"]["member"];
    assert_eq!(member["ability_exposure"]["*"], "on_request");
    assert_eq!(member["tool_exposure"]["file_edit"], "loaded");
    let migrated = metadata.clone();
    assert!(!rename_agent_modes(&mut metadata));
    assert_eq!(metadata, migrated);
}

#[tokio::test]
async fn saved_agent_modes_migrate_on_open() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    let blob: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
        .fetch_one(&store.agent_pool)
        .await
        .unwrap();
    let mut metadata = webagent_access::storage::RecordCodec::unseal_agent_for(
        crate::store::PortStore::of(&store),
        "shared_default",
        &blob,
    )
    .unwrap();
    metadata["ability_modes"] = json!({"codebase_admin":"visible"});
    metadata["skill_modes"] = json!({"codebase_admin":"discoverable"});
    metadata["tool_modes"] = json!({"file_read":"visible"});
    sqlx::query("UPDATE agents SET metadata=? WHERE id='shared_default'")
        .bind(
            webagent_access::storage::RecordCodec::seal_agent_for(
                crate::store::PortStore::of(&store),
                "shared_default",
                &metadata,
            )
            .unwrap(),
        )
        .execute(&store.agent_pool)
        .await
        .unwrap();
    store.app_pool.close().await;
    store.pool.close().await;
    store.agent_pool.close().await;
    let reopened = Store::open(root.path()).await.unwrap();
    let abilities = reopened.agent_abilities().await.unwrap();
    assert_eq!(abilities["visibility"]["codebase_admin"], "loaded");
    assert_eq!(
        abilities["skill_visibility"]["codebase_admin"],
        "on_request"
    );
    assert_eq!(abilities["tool_modes"]["file_read"], "loaded");
}
