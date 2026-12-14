//! Application-wide records for who people are, what their tier permits, and
//! which agents they may use. Conversations themselves belong to user storage.
use crate::access::{AccountStatus, Relationship, Tier};
use crate::store::Store;
use anyhow::Result;
#[cfg(test)]
use serde_json::json;
use serde_json::Value;
#[cfg(test)]
use webagent_accounts_host::AccountsStore;

impl Store {
    pub async fn access_audit(&self, limit: u32) -> Result<Vec<Value>> {
        self.access_repository().access_audit(limit).await
    }
    pub async fn update_account_access(
        &self,
        id: &str,
        expected_revision: u64,
        status: AccountStatus,
        tier_id: &str,
    ) -> Result<Value> {
        self.access_repository()
            .update_account_access(id, expected_revision, status, tier_id)
            .await
    }
    pub async fn update_account_tier(
        &self,
        id: &str,
        expected_revision: u64,
        status: AccountStatus,
        tier_id: &str,
        tier_until: Option<u64>,
    ) -> Result<Value> {
        self.access_repository()
            .update_account_tier(id, expected_revision, status, tier_id, tier_until)
            .await
    }
    /// Apply a paid grant (billing service), once per reference; see the access repository.
    pub async fn apply_paid_grant(
        &self,
        id: &str,
        tier: &str,
        until: u64,
        reference: &str,
    ) -> Result<(Value, crate::access::repository::TierSources)> {
        self.access_repository()
            .apply_paid_grant(id, tier, until, reference)
            .await
    }
    /// End the paid grant applied with `grant_reference` (none: nothing to end).
    pub async fn end_paid_grant(
        &self,
        id: &str,
        grant_reference: &str,
    ) -> Result<Option<(Value, crate::access::repository::TierSources)>> {
        self.access_repository()
            .end_paid_grant(id, grant_reference)
            .await
    }
    /// End an account's grants whose end has passed by `now`.
    pub async fn end_passed_grants(
        &self,
        id: &str,
        now: u64,
    ) -> Result<Option<(Value, crate::access::repository::TierSources)>> {
        self.access_repository().end_passed_grants(id, now).await
    }
    /// Set an owner's "catalog models allowed" value through the account writer.
    pub async fn set_catalog_models(
        &self,
        id: &str,
        allowed: Option<bool>,
    ) -> Result<(Value, crate::access::repository::TierSources)> {
        self.access_repository()
            .set_catalog_models(id, allowed)
            .await
    }
    /// Accounts above Free from the plain `account_tiers` index.
    pub async fn accounts_above_free(&self) -> Result<Vec<crate::access::repository::TierRow>> {
        self.access_repository().accounts_above_free().await
    }
    /// Test-only non-administrator tier with the administrator tier's grants, for tests
    /// that need a fully entitled ordinary user.
    #[cfg(test)]
    pub async fn full_user_tier(&self) -> &'static str {
        if self.entitlement_tier("full").await.unwrap().is_none() {
            let mut tier = self
                .entitlement_tier("administrator")
                .await
                .unwrap()
                .unwrap();
            tier.id = "full".into();
            self.save_entitlement_tier(tier, 0).await.unwrap();
        }
        "full"
    }
    pub async fn entitlement_tier(&self, id: &str) -> Result<Option<Tier>> {
        self.access_repository().entitlement_tier(id).await
    }
    pub async fn entitlement_tiers(&self) -> Result<Vec<Tier>> {
        self.access_repository().entitlement_tiers().await
    }
    pub async fn save_entitlement_tier(&self, tier: Tier, expected_revision: u64) -> Result<Tier> {
        self.access_repository()
            .save_entitlement_tier(tier, expected_revision)
            .await
    }
    pub async fn agent_membership(&self, user_id: &str, agent_id: &str) -> Result<Option<Value>> {
        let view = self.for_agent(agent_id).await?;
        view.access_repository()
            .agent_membership(user_id, agent_id)
            .await
    }
    /// Directory ownership is immutable. Agent administration is a separate
    /// membership capability and does not grant ability/tool permissions.
    pub async fn agent_authority(&self, user_id: &str, agent_id: &str) -> Result<Value> {
        let view = self.for_agent(agent_id).await?;
        view.access_repository()
            .agent_authority(user_id, agent_id)
            .await
    }
    /// The caller removes a non-owned agent from their own list.
    pub async fn leave_agent(&self, user_id: &str, agent_id: &str) -> Result<Value> {
        let view = self.for_agent(agent_id).await?;
        view.access_repository()
            .leave_agent(user_id, agent_id)
            .await
    }
    /// Caller must authorize roster access before returning these bounded records.
    pub async fn agent_memberships(&self, agent_id: &str) -> Result<Vec<Value>> {
        let view = self.for_agent(agent_id).await?;
        view.access_repository().agent_memberships(agent_id).await
    }
    // TENANT-ASSIGNMENT: existing accounts receive revisioned grants; no invitation identity is minted.
    pub async fn assign_agent_membership(
        &self,
        actor_id: &str,
        user_id: &str,
        agent_id: &str,
        relationship: Relationship,
        agent_administrator: bool,
        expected_revision: u64,
    ) -> Result<Value> {
        crate::access::repository::validate_membership_actor(actor_id)?;
        crate::access::repository::validate_membership_update(user_id, agent_id, relationship)?;
        let view = self.for_agent(agent_id).await?;
        view.access_repository()
            .assign_agent_membership(
                actor_id,
                user_id,
                agent_id,
                relationship,
                agent_administrator,
                expected_revision,
            )
            .await
    }
    pub async fn set_agent_membership(
        &self,
        user_id: &str,
        agent_id: &str,
        relationship: Relationship,
        expected_revision: u64,
    ) -> Result<Value> {
        crate::access::repository::validate_membership_update(user_id, agent_id, relationship)?;
        let view = self.for_agent(agent_id).await?;
        view.access_repository()
            .set_agent_membership(user_id, agent_id, relationship, expected_revision)
            .await
    }
    /// Removes a deleted guest from every agent: each agent database's membership, through the
    /// access repository's writer, and the legacy application-database copy (it references the
    /// account row, so it goes before the row). Returns how many agent memberships went.
    pub async fn remove_account_memberships(&self, user_id: &str) -> Result<u64> {
        let mut removed = 0;
        for agent in self.agent_ids().await? {
            let view = self.for_agent(&agent).await?;
            if view
                .access_repository()
                .remove_agent_membership(user_id, &agent)
                .await?
            {
                removed += 1;
            }
        }
        sqlx::query("DELETE FROM agent_memberships WHERE user_id=?")
            .bind(user_id)
            .execute(&self.app_pool)
            .await?;
        Ok(removed)
    }
    // MEMBERSHIP-TRANSACTION: authorize and rotate account access in the same app-plane write.
}

#[cfg(test)]
mod tests {
    use super::*;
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
impl Store {
    pub(crate) fn access_policy_path(&self) -> std::path::PathBuf {
        self.access_repository().access_policy_path()
    }
    pub(crate) fn read_access_policy(&self) -> Result<Value> {
        self.access_repository().read_access_policy()
    }
    pub(crate) fn save_page_policy(&self, pages: Value, expected: u64) -> Result<Value> {
        self.access_repository().save_page_policy(pages, expected)
    }
    pub(crate) async fn init_policy_tiers(&self) -> Result<()> {
        self.access_repository().init_policy_tiers().await
    }
    #[cfg(test)]
    pub(crate) fn write_access_policy(&self, value: &Value) -> Result<()> {
        self.access_repository().write_access_policy(value)
    }
}
