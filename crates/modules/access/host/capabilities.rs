//! The root resolves existing agent pools; Access owns capability authority and persistence.
pub use crate::access::capabilities::*;
#[cfg(test)]
use crate::access::{self, Permission};
#[cfg(test)]
use crate::store::Store;
#[cfg(test)]
use crate::store::StoreRootExt;
#[cfg(test)]
use serde_json::json;
#[cfg(test)]
use webagent_access_host_storage::AccessPolicyStore;
#[cfg(test)]
use webagent_access_host_storage::AccessRepositoryStore;
#[cfg(test)]
use webagent_access_host_storage::AccountsInit;
#[cfg(test)]
use webagent_access_host_storage::CapabilityStore;

#[cfg(test)]
mod tests {
    use super::*;
    use webagent_accounts_host::AccountsStore;
    #[test]
    fn unsaved_levels_are_bounded_and_follow_tool_json() {
        let levels = CapabilityLevels::from_metadata(&json!({})).unwrap();
        assert_eq!(levels.levels.len(), 3);
        for level in levels.levels.values() {
            assert_eq!(level.ability_permission("codebase_admin"), Permission::Auto);
            assert_eq!(level.ability_permission("web_access"), Permission::Auto);
            assert_eq!(level.ability_permission("new_plugin"), Permission::Auto);
        }
        assert!(CapabilityLevels::from_metadata(
            &json!({"capability_levels":{"revision":1,"levels":{}}})
        )
        .is_err());
    }
    /// #737: saving a level keeps the agent-wide tool and ability maps, so a tool the owner
    /// switched off for the whole agent stays off after the Operator and Member levels are saved.
    #[tokio::test]
    async fn a_level_save_keeps_the_agent_wide_maps() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("admin", "hash", "generation")
            .await
            .unwrap();
        crate::runtime_tests::grant_fixture_levels(&store, "shared_default").await;
        let revision = store
            .agent_tool_permissions("shared_default")
            .await
            .unwrap()["revision"]
            .as_u64()
            .unwrap();
        store
            .set_agent_permissions(
                "shared_default",
                revision,
                json!({"web_access":"off"}),
                json!({"file_write":"off"}),
            )
            .await
            .unwrap();
        let off = |access: &crate::access_policy::LiveAccess| {
            access.tool_decision("file_write", true, true).permission == Permission::Off
        };
        assert!(off(&store
            .live_access("admin", "shared_default")
            .await
            .unwrap()));
        let mut saved = store.capability_levels("shared_default").await.unwrap();
        for id in ["operator", "member"] {
            let level = saved.levels[id].clone();
            saved = store
                .save_capability_level("shared_default", level, saved.revision)
                .await
                .unwrap();
        }
        let maps = store
            .agent_tool_permissions("shared_default")
            .await
            .unwrap();
        assert_eq!(maps["tool_permissions"]["file_write"], "off", "{maps}");
        let abilities = store
            .agent_ability_permissions("shared_default")
            .await
            .unwrap();
        assert_eq!(
            abilities["ability_permissions"]["web_access"], "off",
            "{abilities}"
        );
        assert!(off(&store
            .live_access("admin", "shared_default")
            .await
            .unwrap()));
        // Turned back on agent-wide, they apply again: the level saves above did not copy the
        // agent-wide Offs into the stored levels.
        let revision = maps["revision"].as_u64().unwrap();
        store
            .set_agent_permissions(
                "shared_default",
                revision,
                json!({"web_access":"auto"}),
                json!({"file_write":"auto"}),
            )
            .await
            .unwrap();
        let access = store.live_access("admin", "shared_default").await.unwrap();
        assert!(!off(&access));
        let raw: Vec<u8> =
            sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
                .fetch_one(&store.agent_pool)
                .await
                .unwrap();
        let metadata = store.unseal_agent(&raw).unwrap();
        let operator = &metadata["capability_levels"]["levels"]["operator"];
        assert_ne!(
            operator["tool_permissions"]["file_write"], "off",
            "{operator}"
        );
        assert_ne!(
            access
                .tool_decision_for_abilities("web_fetch", &["web_access".into()], true, true)
                .permission,
            Permission::Off
        );
    }

    /// #737: a refused permission map names the entry and why.
    #[test]
    fn a_refused_map_names_its_entry() {
        let error = crate::access::authority::permission_map(&json!({"file_read":"sometimes"}))
            .unwrap_err()
            .to_string();
        assert_eq!(error, "Invalid permission mode for \"file_read\"");
        let error = crate::access::authority::permission_map(&json!({"../x":"auto"}))
            .unwrap_err()
            .to_string();
        assert_eq!(error, "Invalid permission name: \"../x\"");
    }

    #[tokio::test]
    async fn capability_changes_narrow_access_and_survive_reopen() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("admin", "hash", "generation")
            .await
            .unwrap();
        crate::runtime_tests::grant_fixture_levels(&store, "shared_default").await;
        let before = store.live_access("admin", "shared_default").await.unwrap();
        // Narrow from the bottom up: a save never leaves a lower level above a higher one.
        let mut saved = store.capability_levels("shared_default").await.unwrap();
        for id in ["visitor", "member", "operator"] {
            let mut level = saved.levels[id].clone();
            // A level narrows an ability by switching it off.
            level.ability_exposure.insert(
                "codebase_admin".into(),
                crate::access::capabilities::Exposure::Off,
            );
            saved = store
                .save_capability_level("shared_default", level, saved.revision)
                .await
                .unwrap();
        }
        let after = store.live_access("admin", "shared_default").await.unwrap();
        assert_ne!(before.context_fingerprint(), after.context_fingerprint());
        assert_eq!(after.revision.capability_level, saved.revision);
        let decide = |access: &crate::access_policy::LiveAccess| {
            access.tool_decision_for_abilities("file_read", &["codebase_admin".into()], true, true)
        };
        assert_eq!(decide(&before).permission, Permission::Auto);
        assert_eq!(decide(&after).permission, Permission::Off);
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            decide(
                &reopened
                    .live_access("admin", "shared_default")
                    .await
                    .unwrap()
            )
            .permission,
            Permission::Off
        );
        // Administrator abilities also need an administrator caller.
        let user = store
            .create_user_account("member_x", "x".repeat(24).as_str())
            .await
            .unwrap();
        let id = user["user_id"].as_str().unwrap();
        store
            .update_account_access(id, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        store
            .set_agent_membership(id, "shared_default", crate::access::Relationship::Member, 0)
            .await
            .unwrap();
        assert_eq!(
            decide(&store.live_access(id, "shared_default").await.unwrap()).reason,
            access::Reason::CallerDenied
        );
    }
    #[tokio::test]
    async fn combined_base_permissions_reject_stale_writes_without_partial_replacement() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("admin", "hash", "generation")
            .await
            .unwrap();
        crate::runtime_tests::grant_fixture_levels(&store, "shared_default").await;
        let revision = store
            .agent_ability_permissions("shared_default")
            .await
            .unwrap()["revision"]
            .as_u64()
            .unwrap();
        store
            .set_agent_permissions(
                "shared_default",
                revision,
                json!({"codebase_admin":"ask"}),
                json!({"file_read":"deny"}),
            )
            .await
            .unwrap();
        assert!(store
            .set_agent_permissions(
                "shared_default",
                revision,
                json!({"codebase_admin":"auto"}),
                json!({"file_read":"auto"})
            )
            .await
            .is_err());
        let access = store.live_access("admin", "shared_default").await.unwrap();
        assert_eq!(access.ability_permission("codebase_admin"), Permission::Ask);
        assert_eq!(
            access
                .tool_decision_for_abilities("file_read", &["codebase_admin".into()], true, true)
                .reason,
            access::Reason::AgentDenied
        );
    }
    #[tokio::test]
    async fn level_writes_are_agent_owned_revisioned_and_durable() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("admin", "hash", "generation")
            .await
            .unwrap();
        let mut level = store
            .capability_levels("shared_default")
            .await
            .unwrap()
            .levels["member"]
            .clone();
        level
            .ability_permissions
            .insert("codebase_admin".into(), Permission::Off);
        let saved = store
            .save_capability_level("shared_default", level.clone(), 0)
            .await
            .unwrap();
        assert_eq!(saved.revision, 1);
        assert!(store
            .save_capability_level("shared_default", level, 0)
            .await
            .is_err());
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            reopened.capability_levels("shared_default").await.unwrap(),
            saved
        );
    }
}
