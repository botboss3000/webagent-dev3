//! Application-wide records for who people are, what their tier permits, and
//! which agents they may use. Conversations themselves belong to user storage.
use crate::access::{AccountStatus, Relationship, Tier};
#[cfg(test)]
use crate::agent_storage::AgentStorageStoreExt;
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
use webagent_accounts_host::AccountsStore;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_storage::AgentStorageStoreExt;
    // TENANT-FIXTURE: isolated temporary agent files exercise real storage ownership.
    async fn tenant_fixture(store: &Store, id: &str, owner: &str) {
        let pool = crate::agent_storage::open_agent_pool(&store.root, id)
            .await
            .unwrap();
        sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES(?,?,'','openai_subscription','','active',?,1,1,1)")
            .bind(id).bind(id).bind(store.seal(&json!({"owner_id":owner})).unwrap())
            .execute(&pool).await.unwrap();
        pool.close().await;
        store.register_agent(id, owner).await.unwrap();
        store
            .set_agent_membership(owner, id, Relationship::Owner, 0)
            .await
            .unwrap();
    }
    async fn active_user(store: &Store, name: &str) -> String {
        let value = store
            .create_user_account(name, "long-hash-placeholder")
            .await
            .unwrap();
        let id = value["user_id"].as_str().unwrap();
        store
            .update_account_access(id, 1, AccountStatus::Active, "free")
            .await
            .unwrap();
        id.to_owned()
    }
    /// `account_looks` takes equal stored bytes for an unchanged account.
    #[tokio::test]
    async fn every_save_of_an_account_stores_other_bytes() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let user = active_user(&store, "same-values").await;
        let accounts = store.accounts_repository();
        let look = || accounts.stored_accounts(&user, None);
        let value = || accounts.account_state(&user);
        let (before, record) = (look().await.unwrap(), value().await.unwrap());
        // Taking the write lock changes nothing.
        let mut tx = accounts.begin().await.unwrap();
        accounts.lock_account_in(&mut tx, &user).await.unwrap();
        tx.commit().await.unwrap();
        assert!(look().await.unwrap() == before);
        assert_eq!(value().await.unwrap(), record);
        // The same status and tier again: a save, so other bytes.
        store
            .update_account_access(&user, 2, AccountStatus::Active, "free")
            .await
            .unwrap();
        assert!(look().await.unwrap() != before);
        // And the very same content is never sealed to the same bytes twice.
        let content = json!({"user_id":user});
        assert_ne!(store.seal(&content).unwrap(), store.seal(&content).unwrap());
    }
    /// A test account (created at start-up) manages only agents it owns itself.
    #[tokio::test]
    async fn a_test_account_manages_only_its_own_agents() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        assert_eq!(
            store.account_by_id("test_free").await.unwrap().unwrap()["is_test_account"],
            true
        );
        let owner = active_user(&store, "owner").await;
        let manager = active_user(&store, "manager").await;
        tenant_fixture(&store, "tenant-real", &owner).await;
        // Refused: a test account appointed Operator of a person's agent.
        let refused = store
            .assign_agent_membership(
                &owner,
                "test_free",
                "tenant-real",
                Relationship::Member,
                true,
                0,
            )
            .await
            .unwrap_err();
        assert!(refused.to_string().contains("test account"));
        // Allowed: the same account as an ordinary member, and a person as Operator.
        let member = store
            .assign_agent_membership(
                &owner,
                "test_free",
                "tenant-real",
                Relationship::Member,
                false,
                0,
            )
            .await
            .unwrap();
        assert_eq!(member["agent_administrator"], false);
        assert!(store
            .assign_agent_membership(
                &owner,
                &manager,
                "tenant-real",
                Relationship::Member,
                true,
                0
            )
            .await
            .is_ok());
        // Allowed: a test account owns (and so manages) an agent it created itself.
        tenant_fixture(&store, "tenant-test", "test_free").await;
        assert_eq!(
            store
                .agent_authority("test_free", "tenant-test")
                .await
                .unwrap()["can_manage"],
            true
        );
    }
    // TENANT-BOUNDARY-TEST: separate owners and delegated membership authority never merge.
    #[tokio::test]
    async fn tenant_owner_and_delegated_roster_authority_are_separate() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        let owner = active_user(&store, "owner").await;
        let other_owner = active_user(&store, "other-owner").await;
        let manager = active_user(&store, "manager").await;
        let member = active_user(&store, "member").await;
        tenant_fixture(&store, "tenant-one", &owner).await;
        tenant_fixture(&store, "tenant-two", &other_owner).await;
        let first = store.for_agent("tenant-one").await.unwrap();
        let second = store.for_agent("tenant-two").await.unwrap();
        first
            .save_agent_model(&json!({"provider":"openai_subscription","model":"first-model"}))
            .await
            .unwrap();
        assert_ne!(second.agent_model().await.unwrap()["model"], "first-model");
        assert_eq!(
            store.agent_authority("admin", "tenant-one").await.unwrap()["owner_id"],
            owner
        );
        assert_eq!(
            store.agent_authority("admin", "tenant-one").await.unwrap()["can_manage"],
            false
        );
        assert_eq!(
            store.agent_authority("admin", "tenant-one").await.unwrap()["can_use"],
            false
        );
        assert!(store
            .assign_agent_membership(
                "admin",
                &manager,
                "tenant-one",
                Relationship::Member,
                true,
                0
            )
            .await
            .is_err());
        let appointed = store
            .assign_agent_membership(
                &owner,
                &manager,
                "tenant-one",
                Relationship::Member,
                true,
                0,
            )
            .await
            .unwrap();
        assert_eq!(appointed["agent_administrator"], true);
        assert_eq!(
            store.agent_authority(&manager, "tenant-one").await.unwrap()["can_manage"],
            true
        );
        assert_eq!(
            store.agent_authority(&manager, "tenant-two").await.unwrap()["can_manage"],
            false
        );
        assert!(store
            .assign_agent_membership(
                &manager,
                &member,
                "tenant-two",
                Relationship::Member,
                false,
                0
            )
            .await
            .is_err());
        let visitor = store
            .assign_agent_membership(
                &manager,
                &member,
                "tenant-one",
                Relationship::Caller,
                false,
                0,
            )
            .await
            .unwrap();
        assert_eq!(visitor["relationship"], "caller");
        assert!(store
            .assign_agent_membership(
                &manager,
                &member,
                "tenant-one",
                Relationship::Member,
                false,
                0
            )
            .await
            .is_err());
        assert!(store
            .assign_agent_membership(
                &manager,
                &member,
                "tenant-one",
                Relationship::Member,
                true,
                1
            )
            .await
            .is_err_and(|error| error.to_string().contains("Only the agent owner")));
        store
            .assign_agent_membership(
                &manager,
                &member,
                "tenant-one",
                Relationship::Member,
                false,
                1,
            )
            .await
            .unwrap();
        assert!(store
            .assign_agent_membership(
                &member,
                &manager,
                "tenant-one",
                Relationship::Member,
                false,
                1
            )
            .await
            .is_err());
        assert!(store
            .assign_agent_membership(
                &member,
                &manager,
                "tenant-one",
                Relationship::Revoked,
                false,
                1
            )
            .await
            .is_err());
        assert!(store
            .assign_agent_membership(&owner, &owner, "tenant-one", Relationship::Member, false, 1)
            .await
            .is_err());
        assert!(store
            .set_agent_membership(&member, "tenant-one", Relationship::Owner, 2)
            .await
            .is_err());
        assert!(store
            .assign_agent_membership(
                &owner,
                "missing_account",
                "tenant-one",
                Relationship::Member,
                false,
                0
            )
            .await
            .is_err());
        let revoked = store
            .assign_agent_membership(
                &owner,
                &manager,
                "tenant-one",
                Relationship::Revoked,
                false,
                1,
            )
            .await
            .unwrap();
        assert_eq!(revoked["agent_administrator"], false);
        assert_eq!(
            store.agent_authority(&manager, "tenant-one").await.unwrap()["can_manage"],
            false
        );
        assert!(store
            .assign_agent_membership(
                &manager,
                &member,
                "tenant-one",
                Relationship::Caller,
                false,
                2
            )
            .await
            .is_err());
        let members = store.agent_memberships("tenant-one").await.unwrap();
        assert_eq!(members.len(), 3);
        assert!(members
            .iter()
            .all(|value| value.get("password_hash").is_none()));
        assert!(store.agent_authority(&owner, "unknown").await.is_err());
        // Existing owner/member/caller tool policy relationships remain unchanged.
        assert_eq!(
            store
                .live_access(&member, "tenant-one")
                .await
                .unwrap()
                .relationship,
            Relationship::Member
        );
    }
    // TENANT-REVOCATION-TEST: reopen and account suspension must preserve live denials.
    #[tokio::test]
    async fn tenant_administration_revocation_persists_and_inactive_owner_cannot_write() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        let owner = active_user(&store, "owner").await;
        let manager = active_user(&store, "manager").await;
        tenant_fixture(&store, "tenant-one", &owner).await;
        store
            .assign_agent_membership(
                &owner,
                &manager,
                "tenant-one",
                Relationship::Member,
                true,
                0,
            )
            .await
            .unwrap();
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            reopened
                .agent_authority(&manager, "tenant-one")
                .await
                .unwrap()["agent_administrator"],
            true
        );
        let before = store.account_by_id(&manager).await.unwrap().unwrap();
        store
            .assign_agent_membership(
                &owner,
                &manager,
                "tenant-one",
                Relationship::Member,
                false,
                1,
            )
            .await
            .unwrap();
        let after = store.account_by_id(&manager).await.unwrap().unwrap();
        assert_eq!(before["generation"], after["generation"]);
        assert_eq!(
            reopened
                .agent_authority(&manager, "tenant-one")
                .await
                .unwrap()["can_manage"],
            false
        );
        let revision = store.account_by_id(&owner).await.unwrap().unwrap()["access_revision"]
            .as_u64()
            .unwrap();
        store
            .update_account_access(&owner, revision, AccountStatus::Suspended, "free")
            .await
            .unwrap();
        assert!(store
            .assign_agent_membership(
                &owner,
                &manager,
                "tenant-one",
                Relationship::Member,
                true,
                2
            )
            .await
            .is_err());
        assert_eq!(
            store.agent_authority(&owner, "tenant-one").await.unwrap()["can_manage"],
            false
        );
    }
    #[tokio::test]
    async fn access_assignment_rotates_version_and_rejects_stale_revision() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        let created = store
            .create_user_account("second", "long-hash-placeholder")
            .await
            .unwrap();
        let id = created["user_id"].as_str().unwrap();
        let before = store.account_by_id(id).await.unwrap().unwrap();
        let active = store
            .update_account_access(id, 1, AccountStatus::Active, "free")
            .await
            .unwrap();
        assert_eq!(active["access_revision"], 2);
        // An access change applies through the revision and keeps the account's sign-ins.
        let after = store.account_by_id(id).await.unwrap().unwrap();
        assert_eq!(before["generation"], after["generation"]);
        assert!(store
            .update_account_access(id, 1, AccountStatus::Suspended, "free")
            .await
            .is_err());
        assert!(store
            .update_account_access("admin", 1, AccountStatus::Disabled, "free")
            .await
            .is_err());
        store.app_pool.close().await;
        store.pool.close().await;
        store.agent_pool.close().await;
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            reopened.account_by_id(id).await.unwrap().unwrap()["status"],
            "active"
        );
    }
    #[tokio::test]
    async fn user_planes_are_isolated_and_admin_path_is_stable() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        let first = store
            .create_user_account("first", "long-hash-placeholder")
            .await
            .unwrap();
        let second = store
            .create_user_account("second", "long-hash-placeholder")
            .await
            .unwrap();
        let first_id = first["user_id"].as_str().unwrap();
        let second_id = second["user_id"].as_str().unwrap();
        let one = store.for_user(first_id).await.unwrap();
        let two = store.for_user(second_id).await.unwrap();
        one.put("session:shared", &json!({"owner":first_id}))
            .await
            .unwrap();
        two.put("session:shared", &json!({"owner":second_id}))
            .await
            .unwrap();
        one.put("receipt:session:same-request", &json!({"owner":first_id}))
            .await
            .unwrap();
        two.put("receipt:session:same-request", &json!({"owner":second_id}))
            .await
            .unwrap();
        assert_eq!(
            one.get("receipt:session:same-request")
                .await
                .unwrap()
                .unwrap()["owner"],
            first_id
        );
        assert_eq!(
            two.get("receipt:session:same-request")
                .await
                .unwrap()
                .unwrap()["owner"],
            second_id
        );
        assert_eq!(
            one.get("session:shared").await.unwrap().unwrap()["owner"],
            first_id
        );
        assert_eq!(
            two.get("session:shared").await.unwrap().unwrap()["owner"],
            second_id
        );
        assert!(store.get("session:shared").await.unwrap().is_none());
        assert_eq!(store.current_user_id(), "admin");
        assert!(root.path().join("user_data/admin/admin.db").exists());
    }
    #[tokio::test]
    async fn tier_and_membership_changes_bump_access_revision() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        let created = store
            .create_user_account("second", "long-hash-placeholder")
            .await
            .unwrap();
        let id = created["user_id"].as_str().unwrap();
        let tier = store
            .save_entitlement_tier(
                Tier {
                    id: "team".into(),
                    revision: 0,
                    model_policy: None,
                    max_sessions: 4,
                    max_active_runs: 1,
                    daily_turns: None,
                    owner_limits: Default::default(),
                },
                0,
            )
            .await
            .unwrap();
        assert_eq!(tier.revision, 1);
        store
            .update_account_access(id, 1, AccountStatus::Active, "team")
            .await
            .unwrap();
        let membership = store
            .set_agent_membership(id, "shared_default", Relationship::Caller, 0)
            .await
            .unwrap();
        assert_eq!(membership["revision"], 1);
        let revision = store.account_by_id(id).await.unwrap().unwrap()["access_revision"]
            .as_u64()
            .unwrap();
        assert_eq!(revision, 2);
        store
            .save_entitlement_tier(
                Tier {
                    max_sessions: 2,
                    ..tier
                },
                1,
            )
            .await
            .unwrap();
        let after = store.account_by_id(id).await.unwrap().unwrap()["access_revision"]
            .as_u64()
            .unwrap();
        assert_eq!(after, revision + 1);
        assert_eq!(
            store
                .agent_membership(id, "shared_default")
                .await
                .unwrap()
                .unwrap()["relationship"],
            "caller"
        );
    }
}

// The app-owned file is authoritative; unknown fields survive registration edits.
