use anyhow::Result;
use serde_json::Value;
use webagent_access::{AccountStatus, Relationship, Tier};
use webagent_storage_host::StorageStore;

/// Access records (accounts, memberships, tiers) on the storage handle; import the trait to call them on `Store`.
#[allow(async_fn_in_trait)] // Called on the concrete handle, whose futures stay `Send`.
pub trait AccessRepositoryStore {
    async fn access_audit(&self, limit: u32) -> Result<Vec<Value>>;
    async fn update_account_access(
        &self,
        id: &str,
        expected_revision: u64,
        status: AccountStatus,
        tier_id: &str,
    ) -> Result<Value>;
    async fn update_account_tier(
        &self,
        id: &str,
        expected_revision: u64,
        status: AccountStatus,
        tier_id: &str,
        tier_until: Option<u64>,
    ) -> Result<Value>;
    /// Apply a paid grant (billing service), once per reference; see the access repository.
    async fn apply_paid_grant(
        &self,
        id: &str,
        tier: &str,
        until: u64,
        reference: &str,
    ) -> Result<(Value, webagent_access::repository::TierSources)>;
    /// End the paid grant applied with `grant_reference` (none: nothing to end).
    async fn end_paid_grant(
        &self,
        id: &str,
        grant_reference: &str,
    ) -> Result<Option<(Value, webagent_access::repository::TierSources)>>;
    /// End an account's grants whose end has passed by `now`.
    async fn end_passed_grants(
        &self,
        id: &str,
        now: u64,
    ) -> Result<Option<(Value, webagent_access::repository::TierSources)>>;
    /// Set an owner's "catalog models allowed" value through the account writer.
    async fn set_catalog_models(
        &self,
        id: &str,
        allowed: Option<bool>,
    ) -> Result<(Value, webagent_access::repository::TierSources)>;
    /// Accounts above Free from the plain `account_tiers` index.
    async fn accounts_above_free(&self) -> Result<Vec<webagent_access::repository::TierRow>>;
    /// Test-only non-administrator tier with the administrator tier's grants, for tests
    /// that need a fully entitled ordinary user.
    async fn full_user_tier(&self) -> &'static str;
    async fn entitlement_tier(&self, id: &str) -> Result<Option<Tier>>;
    async fn entitlement_tiers(&self) -> Result<Vec<Tier>>;
    async fn save_entitlement_tier(&self, tier: Tier, expected_revision: u64) -> Result<Tier>;
    async fn agent_membership(&self, user_id: &str, agent_id: &str) -> Result<Option<Value>>;
    /// Directory ownership is immutable. Agent administration is a separate
    /// membership capability and does not grant ability/tool permissions.
    async fn agent_authority(&self, user_id: &str, agent_id: &str) -> Result<Value>;
    /// The caller removes a non-owned agent from their own list.
    async fn leave_agent(&self, user_id: &str, agent_id: &str) -> Result<Value>;
    /// Caller must authorize roster access before returning these bounded records.
    async fn agent_memberships(&self, agent_id: &str) -> Result<Vec<Value>>;
    async fn assign_agent_membership(
        &self,
        actor_id: &str,
        user_id: &str,
        agent_id: &str,
        relationship: Relationship,
        agent_administrator: bool,
        expected_revision: u64,
    ) -> Result<Value>;
    async fn set_agent_membership(
        &self,
        user_id: &str,
        agent_id: &str,
        relationship: Relationship,
        expected_revision: u64,
    ) -> Result<Value>;
    /// Removes a deleted guest from every agent: each agent database's membership, through the
    /// access repository's writer, and the legacy application-database copy (it references the
    /// account row, so it goes before the row). Returns how many agent memberships went.
    async fn remove_account_memberships(&self, user_id: &str) -> Result<u64>;
    fn access_policy_path(&self) -> std::path::PathBuf;
    fn read_access_policy(&self) -> Result<Value>;
    fn save_page_policy(&self, pages: Value, expected: u64) -> Result<Value>;
    async fn init_policy_tiers(&self) -> Result<()>;
    fn write_access_policy(&self, value: &Value) -> Result<()>;
}

impl AccessRepositoryStore for StorageStore {
    async fn access_audit(&self, limit: u32) -> Result<Vec<Value>> {
        self.access_repository().access_audit(limit).await
    }
    async fn update_account_access(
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
    async fn update_account_tier(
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
    async fn apply_paid_grant(
        &self,
        id: &str,
        tier: &str,
        until: u64,
        reference: &str,
    ) -> Result<(Value, webagent_access::repository::TierSources)> {
        self.access_repository()
            .apply_paid_grant(id, tier, until, reference)
            .await
    }
    async fn end_paid_grant(
        &self,
        id: &str,
        grant_reference: &str,
    ) -> Result<Option<(Value, webagent_access::repository::TierSources)>> {
        self.access_repository()
            .end_paid_grant(id, grant_reference)
            .await
    }
    async fn end_passed_grants(
        &self,
        id: &str,
        now: u64,
    ) -> Result<Option<(Value, webagent_access::repository::TierSources)>> {
        self.access_repository().end_passed_grants(id, now).await
    }
    async fn set_catalog_models(
        &self,
        id: &str,
        allowed: Option<bool>,
    ) -> Result<(Value, webagent_access::repository::TierSources)> {
        self.access_repository()
            .set_catalog_models(id, allowed)
            .await
    }
    async fn accounts_above_free(&self) -> Result<Vec<webagent_access::repository::TierRow>> {
        self.access_repository().accounts_above_free().await
    }
    async fn full_user_tier(&self) -> &'static str {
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
    async fn entitlement_tier(&self, id: &str) -> Result<Option<Tier>> {
        self.access_repository().entitlement_tier(id).await
    }
    async fn entitlement_tiers(&self) -> Result<Vec<Tier>> {
        self.access_repository().entitlement_tiers().await
    }
    async fn save_entitlement_tier(&self, tier: Tier, expected_revision: u64) -> Result<Tier> {
        self.access_repository()
            .save_entitlement_tier(tier, expected_revision)
            .await
    }
    async fn agent_membership(&self, user_id: &str, agent_id: &str) -> Result<Option<Value>> {
        let view = self.for_agent(agent_id).await?;
        view.access_repository()
            .agent_membership(user_id, agent_id)
            .await
    }
    async fn agent_authority(&self, user_id: &str, agent_id: &str) -> Result<Value> {
        let view = self.for_agent(agent_id).await?;
        view.access_repository()
            .agent_authority(user_id, agent_id)
            .await
    }
    async fn leave_agent(&self, user_id: &str, agent_id: &str) -> Result<Value> {
        let view = self.for_agent(agent_id).await?;
        view.access_repository()
            .leave_agent(user_id, agent_id)
            .await
    }
    async fn agent_memberships(&self, agent_id: &str) -> Result<Vec<Value>> {
        let view = self.for_agent(agent_id).await?;
        view.access_repository().agent_memberships(agent_id).await
    }
    async fn assign_agent_membership(
        &self,
        actor_id: &str,
        user_id: &str,
        agent_id: &str,
        relationship: Relationship,
        agent_administrator: bool,
        expected_revision: u64,
    ) -> Result<Value> {
        webagent_access::repository::validate_membership_actor(actor_id)?;
        webagent_access::repository::validate_membership_update(user_id, agent_id, relationship)?;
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
    async fn set_agent_membership(
        &self,
        user_id: &str,
        agent_id: &str,
        relationship: Relationship,
        expected_revision: u64,
    ) -> Result<Value> {
        webagent_access::repository::validate_membership_update(user_id, agent_id, relationship)?;
        let view = self.for_agent(agent_id).await?;
        view.access_repository()
            .set_agent_membership(user_id, agent_id, relationship, expected_revision)
            .await
    }
    async fn remove_account_memberships(&self, user_id: &str) -> Result<u64> {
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
    fn access_policy_path(&self) -> std::path::PathBuf {
        self.access_repository().access_policy_path()
    }
    fn read_access_policy(&self) -> Result<Value> {
        self.access_repository().read_access_policy()
    }
    fn save_page_policy(&self, pages: Value, expected: u64) -> Result<Value> {
        self.access_repository().save_page_policy(pages, expected)
    }
    async fn init_policy_tiers(&self) -> Result<()> {
        self.access_repository().init_policy_tiers().await
    }
    fn write_access_policy(&self, value: &Value) -> Result<()> {
        self.access_repository().write_access_policy(value)
    }
}
