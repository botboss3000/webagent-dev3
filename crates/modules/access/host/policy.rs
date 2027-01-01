//! Root composition: Access owns the decisions, SQL and revisions.
pub use crate::access::authority::LiveAccess;
#[cfg(test)]
pub use crate::access::authority::{caller_map, permission_map};
#[cfg(test)]
use crate::access::{Permission, Relationship};
#[cfg(test)]
use crate::store::Store;
#[cfg(test)]
use crate::store::StoreRootExt;
#[cfg(test)]
use webagent_access_host_storage::AccessPolicyStore;
#[cfg(test)]
use webagent_access_host_storage::AccessRepositoryStore;
#[cfg(test)]
use webagent_access_host_storage::AccountsInit;
#[cfg(test)]
use webagent_accounts_host::AccountsStore;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::{AccountStatus, Reason};

    #[test]
    fn malformed_permission_and_caller_maps_fail_closed() {
        assert!(permission_map(&serde_json::json!({"file_read":true})).is_err());
        assert!(permission_map(&serde_json::json!({"../file_read":"auto"})).is_err());
        assert!(caller_map(&serde_json::json!({"file_read":["owner","owner"]})).is_err());
        assert!(caller_map(&serde_json::json!({"file_read":["revoked"]})).is_err());
    }

    #[tokio::test]
    async fn new_ability_stays_off_without_a_manifest_default_or_level_grant() {
        // Tier checks are a process-wide hook; this test must not depend on another test
        // having installed them first.
        crate::tools::install_tool_defaults();
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("admin", "hash", "generation")
            .await
            .unwrap();
        // Unsaved levels save no exposure override; an ability without a manifest default starts off.
        let unset = store.live_access("admin", "shared_default").await.unwrap();
        assert_eq!(unset.ability_permission("codebase_admin"), Permission::Off);
        // Web Access's manifest default loads it for operators, so the admin has it unsaved.
        assert_eq!(unset.ability_permission("web_access"), Permission::Auto);
        // An ability without a manifest has no tiers, so it stays closed.
        assert_eq!(unset.ability_permission("new_plugin"), Permission::Off);
        crate::runtime_tests::grant_fixture_levels(&store, "shared_default").await;
        let access = store.live_access("admin", "shared_default").await.unwrap();
        assert_eq!(
            access.ability_permission("codebase_admin"),
            Permission::Auto
        );
        assert_eq!(access.ability_permission("web_access"), Permission::Auto);
        assert_eq!(access.ability_permission("new_plugin"), Permission::Off);
    }

    #[tokio::test]
    async fn malformed_agent_metadata_fails_closed() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("admin", "hash", "generation")
            .await
            .unwrap();
        sqlx::query("UPDATE agents SET metadata=? WHERE id='shared_default'")
            .bind(store.seal(&serde_json::json!("malformed")).unwrap())
            .execute(&store.agent_pool)
            .await
            .unwrap();
        assert!(store.live_access("admin", "shared_default").await.is_err());
    }

    /// A hidden Chat designer session's access decides only the Designer's tools: every other
    /// is Off even on an agent with every tool on, and a listed tool the owner turned off stays
    /// off, also under the unattended mark.
    #[tokio::test]
    async fn a_hidden_designer_access_decides_only_its_list() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("admin", "hash", "generation")
            .await
            .unwrap();
        crate::runtime_tests::grant_fixture_levels(&store, "shared_default").await;
        let mut open = store.live_access("admin", "shared_default").await.unwrap();
        assert_ne!(
            open.tool_decision("file_write", true, true).permission,
            Permission::Off
        );
        open.only_tools = Some(crate::access::authority::DESIGNER_RUN_TOOLS);
        let unattended = serde_json::json!({"execution_mode":"element","unattended":true});
        for name in ["file_write", "publish_main_message", "task_list_write"] {
            let decision = open.tool_decision(name, true, true);
            assert_eq!(decision.permission, Permission::Off, "{name}");
            assert_eq!(decision.reason, Reason::AgentDenied, "{name}");
            let by_ability = open.tool_decision_for_abilities(name, &["base".into()], true, true);
            assert_eq!(by_ability.permission, Permission::Off, "{name}");
            assert_eq!(
                by_ability.for_execution_mode(&unattended).permission,
                Permission::Off,
                "{name}"
            );
        }
        assert_ne!(
            open.tool_decision("load_skill", true, true).permission,
            Permission::Off
        );
        let revision = store
            .agent_tool_permissions("shared_default")
            .await
            .unwrap()["revision"]
            .as_u64()
            .unwrap();
        let off = [("load_skill".to_owned(), Permission::Off)].into();
        store
            .set_agent_tool_permissions("shared_default", revision, off)
            .await
            .unwrap();
        let mut tightened = store.live_access("admin", "shared_default").await.unwrap();
        tightened.only_tools = Some(crate::access::authority::DESIGNER_RUN_TOOLS);
        assert_eq!(
            tightened
                .tool_decision("load_skill", true, true)
                .for_execution_mode(&unattended)
                .permission,
            Permission::Off
        );
    }

    /// Staff in somebody else's chat: a tool that changes anything asks where it would run at
    /// once, whatever the mode; one that is Off or asks stays so, and reading goes on. The tools
    /// that change the agent are Off. By the tools' own definitions, so a new tool is covered.
    #[tokio::test]
    async fn self_edit_tools_are_off_for_staff_in_other_chats() {
        use crate::access::authority::{AGENT_CHANGE_TOOLS, CHAT_ONLY_TOOLS};
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("admin", "hash", "generation")
            .await
            .unwrap();
        crate::runtime_tests::grant_fixture_levels(&store, "shared_default").await;
        let open = store.live_access("admin", "shared_default").await.unwrap();
        assert!(!open.staff_in_chat);
        let mut staff = open.clone();
        staff.staff_in_chat = true;
        assert_ne!(open.context_fingerprint(), staff.context_fingerprint());
        let auto = serde_json::json!({"execution_mode":"auto","shared":true});
        let (mut asks, mut runs) = (0, 0);
        let definitions = webagent_abilities::tool_definitions::definitions();
        for (name, definition) in definitions {
            let before = open.tool_decision(name, true, true);
            let now = staff.tool_decision(name, true, true);
            if AGENT_CHANGE_TOOLS.contains(&name.as_str()) {
                assert_eq!(now.permission, Permission::Off, "{name}");
                assert_eq!(now.reason, Reason::NotInThisChat, "{name}");
            } else if !CHAT_ONLY_TOOLS.contains(&name.as_str())
                && before.permission == Permission::Auto
                && (definition.critical || !definition.is_read())
            {
                assert_eq!(now.permission, Permission::Ask, "{name}");
                assert_eq!(now.reason, Reason::ApprovalRequired, "{name}");
                assert_eq!(now.for_execution_mode(&auto), now, "{name}");
                asks += 1;
            } else {
                assert_eq!(now, before, "{name}");
                runs += usize::from(now.permission == Permission::Auto);
            }
        }
        assert!(asks > 0 && runs > 0, "{asks} {runs}");
        // A renamed tool must not leave its old name behind. The Administrator pack may be absent.
        for name in CHAT_ONLY_TOOLS {
            assert!(definitions.contains_key(*name), "{name}");
        }
        if cfg!(administrator_pack) {
            for name in AGENT_CHANGE_TOOLS {
                assert!(definitions.contains_key(*name), "{name}");
            }
        }
        // Nobody knows what this one does.
        let unknown = "no_such_tool";
        if open.tool_decision(unknown, true, true).permission == Permission::Auto {
            let decision = staff.tool_decision(unknown, true, true);
            assert_eq!(decision.permission, Permission::Ask);
        }
    }

    /// A tool that is not in this chat for somebody who joined it is Off with its own reason
    /// before any other rule, also when the call names its abilities; the rest stays as it was.
    #[tokio::test]
    async fn a_tool_not_in_this_chat_is_off_before_every_other_rule() {
        use crate::access::authority::{NOT_FOR_JOINED, NOT_FROM_JOINING};
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("admin", "hash", "generation")
            .await
            .unwrap();
        crate::runtime_tests::grant_fixture_levels(&store, "shared_default").await;
        let open = store.live_access("admin", "shared_default").await.unwrap();
        assert!(open.not_here.is_empty() && open.sees_whole_chat());
        let mut joined = open.clone();
        joined.not_here = NOT_FOR_JOINED;
        let mut from_joining = open.clone();
        from_joining.not_here = NOT_FROM_JOINING;
        assert!(joined.sees_whole_chat() && !from_joining.sees_whole_chat());
        assert_ne!(open.context_fingerprint(), joined.context_fingerprint());
        assert_ne!(
            joined.context_fingerprint(),
            from_joining.context_fingerprint()
        );
        for (access, name) in [
            (&joined, "read_user_file"),
            (&from_joining, "read_user_file"),
            (&from_joining, "file_read"),
        ] {
            for decision in [
                access.tool_decision(name, true, true),
                access.tool_decision_for_abilities(name, &["base".into()], true, true),
            ] {
                assert_eq!(decision.permission, Permission::Off, "{name}");
                assert_eq!(decision.reason, Reason::NotInThisChat, "{name}");
            }
        }
        for (access, name) in [(&joined, "file_read"), (&from_joining, "load_skill")] {
            assert_eq!(
                access.tool_decision(name, true, true).permission,
                open.tool_decision(name, true, true).permission,
                "{name}"
            );
        }
    }

    #[tokio::test]
    async fn live_access_restricts_pending_and_rechecks_revisions() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("admin", "hash", "generation")
            .await
            .unwrap();
        crate::runtime_tests::grant_fixture_levels(&store, "shared_default").await;
        let admin = store.live_access("admin", "shared_default").await.unwrap();
        // CONTEXT-FINGERPRINT-REGRESSION: grants invalidate even without revision changes.
        let original: Vec<u8> =
            sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
                .fetch_one(&store.agent_pool)
                .await
                .unwrap();
        let mut metadata = store.unseal(&original).unwrap();
        metadata["tool_permissions"] = serde_json::json!({"file_read":"deny"});
        sqlx::query("UPDATE agents SET metadata=? WHERE id='shared_default'")
            .bind(store.seal_agent(&metadata).unwrap())
            .execute(&store.agent_pool)
            .await
            .unwrap();
        let changed = store.live_access("admin", "shared_default").await.unwrap();
        sqlx::query("UPDATE agents SET metadata=? WHERE id='shared_default'")
            .bind(original)
            .execute(&store.agent_pool)
            .await
            .unwrap();
        assert_ne!(admin.context_fingerprint(), changed.context_fingerprint());
        assert_eq!(admin.revision, changed.revision);
        assert!(admin.admitted());
        assert!(admin.model_allowed("gpt-6-luna", "admin"));
        assert_ne!(
            admin.tool_decision("file_write", true, true).permission,
            Permission::Off
        );
        let original = store
            .agent_tool_permissions("shared_default")
            .await
            .unwrap();
        let agent_revision = original["revision"].as_u64().unwrap();
        let permissions = [("file_write".to_owned(), Permission::Off)].into();
        store
            .set_agent_tool_permissions("shared_default", agent_revision, permissions)
            .await
            .unwrap();
        let tightened = store.live_access("admin", "shared_default").await.unwrap();
        assert_ne!(admin.revision, tightened.revision);
        assert_eq!(
            tightened.tool_decision("file_write", true, true).reason,
            Reason::AgentDenied
        );
        assert!(store
            .set_agent_tool_permissions("shared_default", agent_revision, Default::default())
            .await
            .is_err());
        sqlx::query(
            "UPDATE agents SET status='disabled',revision=revision+1 WHERE id='shared_default'",
        )
        .execute(&store.agent_pool)
        .await
        .unwrap();
        assert!(!store
            .live_access("admin", "shared_default")
            .await
            .unwrap()
            .admitted());
        sqlx::query(
            "UPDATE agents SET status='active',revision=revision+1 WHERE id='shared_default'",
        )
        .execute(&store.agent_pool)
        .await
        .unwrap();
        let agent_revision = store
            .agent_ability_permissions("shared_default")
            .await
            .unwrap()["revision"]
            .as_u64()
            .unwrap();
        store
            .set_agent_ability_permissions(
                "shared_default",
                agent_revision,
                [("codebase_admin".to_owned(), Permission::Off)].into(),
            )
            .await
            .unwrap();
        let denied = store.live_access("admin", "shared_default").await.unwrap();
        assert_eq!(
            denied
                .tool_decision_for_abilities(
                    "file_read",
                    &["codebase_admin".to_owned()],
                    true,
                    true
                )
                .permission,
            Permission::Off
        );
        store
            .set_agent_ability_permissions(
                "shared_default",
                agent_revision + 1,
                [("codebase_admin".to_owned(), Permission::Ask)].into(),
            )
            .await
            .unwrap();
        let ask = store.live_access("admin", "shared_default").await.unwrap();
        assert_eq!(
            ask.tool_decision_for_abilities(
                "file_read",
                &["codebase_admin".to_owned()],
                true,
                true
            )
            .reason,
            Reason::ApprovalRequired
        );
        store
            .set_agent_ability_permissions("shared_default", agent_revision + 2, Default::default())
            .await
            .unwrap();
        let user = store
            .create_user_account("second", "x".repeat(24).as_str())
            .await
            .unwrap();
        let id = user["user_id"].as_str().unwrap();
        store
            .set_agent_membership(id, "shared_default", Relationship::Caller, 0)
            .await
            .unwrap();
        let pending = store.live_access(id, "shared_default").await.unwrap();
        assert!(!pending.admitted());
        assert_eq!(
            pending.tool_decision("file_read", true, true).permission,
            Permission::Off
        );
        store
            .update_account_access(id, 1, AccountStatus::Active, "free")
            .await
            .unwrap();
        let active = store.live_access(id, "shared_default").await.unwrap();
        assert!(active.admitted());
        // The agent's owner (the administrator) pays: its tier decides, not the caller's.
        assert!(active.model_allowed("gpt-6-luna", "admin"));
        assert_ne!(pending.revision, active.revision);
        let mut tier = store.entitlement_tier("free").await.unwrap().unwrap();
        tier.max_sessions += 1;
        store.save_entitlement_tier(tier, 1).await.unwrap();
        let granted = store.live_access(id, "shared_default").await.unwrap();
        assert!(granted.model_allowed("gpt-6-luna", "admin"));
        assert_eq!(
            granted.tool_decision("file_read", true, true).permission,
            Permission::Auto
        );
        assert_ne!(active.revision, granted.revision);
        let current = store.agent_tool_callers("shared_default").await.unwrap();
        let agent_revision = current["revision"].as_u64().unwrap();
        let callers = [(
            "file_read".to_owned(),
            vec![Relationship::Owner, Relationship::Member],
        )]
        .into();
        store
            .set_agent_tool_callers("shared_default", agent_revision, callers)
            .await
            .unwrap();
        let caller = store.live_access(id, "shared_default").await.unwrap();
        assert_eq!(
            caller.tool_decision("file_read", true, true).reason,
            Reason::CallerDenied
        );
        store
            .set_agent_membership(id, "shared_default", Relationship::Member, 1)
            .await
            .unwrap();
        let member = store.live_access(id, "shared_default").await.unwrap();
        assert_eq!(
            member.tool_decision("file_read", true, true).permission,
            Permission::Auto
        );
        store
            .set_agent_membership(id, "shared_default", Relationship::Revoked, 2)
            .await
            .unwrap();
        let revoked = store.live_access(id, "shared_default").await.unwrap();
        assert!(!revoked.admitted());
        assert_ne!(granted.revision, revoked.revision);
        assert_eq!(
            revoked.tool_decision("file_read", true, true).reason,
            Reason::CallerDenied
        );
    }
}

#[cfg(test)]
mod scope_validation_regression {
    use super::*;
    #[tokio::test]
    async fn owner_validation_precedes_agent_scope_io() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        assert_eq!(
            store
                .live_access("invalid/user", "missing_agent")
                .await
                .unwrap_err()
                .to_string(),
            "Invalid access identity"
        );
        assert_eq!(
            store
                .set_agent_permissions(
                    "missing_agent",
                    0,
                    serde_json::json!([]),
                    serde_json::json!({})
                )
                .await
                .unwrap_err()
                .to_string(),
            "Invalid permission map"
        );
        assert_eq!(
            store
                .set_agent_membership("admin", "shared_default", Relationship::Revoked, 0)
                .await
                .unwrap_err()
                .to_string(),
            "The original administrator must retain its agent"
        );
        assert_eq!(
            store
                .assign_agent_membership(
                    "invalid/actor",
                    "admin",
                    "missing_agent",
                    Relationship::Member,
                    false,
                    0
                )
                .await
                .unwrap_err()
                .to_string(),
            "Invalid actor identity"
        );
    }
}
