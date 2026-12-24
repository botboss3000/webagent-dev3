use anyhow::Result;
use serde_json::Value;
use webagent_access::{AccountStatus, Relationship, Tier};
use webagent_storage_host::StorageStore;

/// Access records (accounts, memberships, tiers) on the storage handle; import the trait to call them on `Store`.
pub trait AccessRepositoryStore {
    fn access_audit<'a>(
        &'a self,
        limit: u32,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a;
    fn update_account_access<'a>(
        &'a self,
        id: &'a str,
        expected_revision: u64,
        status: AccountStatus,
        tier_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    fn update_account_tier<'a>(
        &'a self,
        id: &'a str,
        expected_revision: u64,
        status: AccountStatus,
        tier_id: &'a str,
        tier_until: Option<u64>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    /// Apply a paid grant (billing service), once per reference; see the access repository.
    fn apply_paid_grant<'a>(
        &'a self,
        id: &'a str,
        tier: &'a str,
        until: u64,
        reference: &'a str,
    ) -> impl std::future::Future<Output = Result<(Value, webagent_access::repository::TierSources)>>
           + Send
           + 'a;
    /// End the paid grant applied with `grant_reference` (none: nothing to end).
    fn end_paid_grant<'a>(
        &'a self,
        id: &'a str,
        grant_reference: &'a str,
    ) -> impl std::future::Future<
        Output = Result<Option<(Value, webagent_access::repository::TierSources)>>,
    > + Send
           + 'a;
    /// End an account's grants whose end has passed by `now`.
    fn end_passed_grants<'a>(
        &'a self,
        id: &'a str,
        now: u64,
    ) -> impl std::future::Future<
        Output = Result<Option<(Value, webagent_access::repository::TierSources)>>,
    > + Send
           + 'a;
    /// Set an owner's "catalog models allowed" value through the account writer.
    fn set_catalog_models<'a>(
        &'a self,
        id: &'a str,
        allowed: Option<bool>,
    ) -> impl std::future::Future<Output = Result<(Value, webagent_access::repository::TierSources)>>
           + Send
           + 'a;
    /// Accounts above Free from the plain `account_tiers` index.
    fn accounts_above_free<'a>(
        &'a self,
    ) -> impl std::future::Future<Output = Result<Vec<webagent_access::repository::TierRow>>> + Send + 'a;
    /// Test-only non-administrator tier with the administrator tier's grants, for tests
    /// that need a fully entitled ordinary user.
    fn full_user_tier<'a>(&'a self) -> impl std::future::Future<Output = &'static str> + Send + 'a;
    fn entitlement_tier<'a>(
        &'a self,
        id: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Tier>>> + Send + 'a;
    fn entitlement_tiers<'a>(
        &'a self,
    ) -> impl std::future::Future<Output = Result<Vec<Tier>>> + Send + 'a;
    fn save_entitlement_tier<'a>(
        &'a self,
        tier: Tier,
        expected_revision: u64,
    ) -> impl std::future::Future<Output = Result<Tier>> + Send + 'a;
    fn agent_membership<'a>(
        &'a self,
        user_id: &'a str,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a;
    /// Directory ownership is immutable. Agent administration is a separate
    /// membership capability and does not grant ability/tool permissions.
    fn agent_authority<'a>(
        &'a self,
        user_id: &'a str,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    /// The caller removes a non-owned agent from their own list.
    fn leave_agent<'a>(
        &'a self,
        user_id: &'a str,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    /// Caller must authorize roster access before returning these bounded records.
    fn agent_memberships<'a>(
        &'a self,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a;
    fn assign_agent_membership<'a>(
        &'a self,
        actor_id: &'a str,
        user_id: &'a str,
        agent_id: &'a str,
        relationship: Relationship,
        agent_administrator: bool,
        expected_revision: u64,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    fn set_agent_membership<'a>(
        &'a self,
        user_id: &'a str,
        agent_id: &'a str,
        relationship: Relationship,
        expected_revision: u64,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    /// Removes a deleted guest from every agent: each agent database's membership, through the
    /// access repository's writer, and the legacy application-database copy (it references the
    /// account row, so it goes before the row). Returns how many agent memberships went.
    fn remove_account_memberships<'a>(
        &'a self,
        user_id: &'a str,
    ) -> impl std::future::Future<Output = Result<u64>> + Send + 'a;
    fn access_policy_path(&self) -> std::path::PathBuf;
    fn read_access_policy(&self) -> Result<Value>;
    fn save_page_policy(&self, pages: Value, expected: u64) -> Result<Value>;
    fn init_policy_tiers<'a>(&'a self)
        -> impl std::future::Future<Output = Result<()>> + Send + 'a;
    fn write_access_policy(&self, value: &Value) -> Result<()>;
}

impl AccessRepositoryStore for StorageStore {
    fn access_audit<'a>(
        &'a self,
        limit: u32,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a {
        webagent_boundary::future(async move { self.access_repository().access_audit(limit).await })
    }
    fn update_account_access<'a>(
        &'a self,
        id: &'a str,
        expected_revision: u64,
        status: AccountStatus,
        tier_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            self.access_repository()
                .update_account_access(id, expected_revision, status, tier_id)
                .await
        })
    }
    fn update_account_tier<'a>(
        &'a self,
        id: &'a str,
        expected_revision: u64,
        status: AccountStatus,
        tier_id: &'a str,
        tier_until: Option<u64>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            self.access_repository()
                .update_account_tier(id, expected_revision, status, tier_id, tier_until)
                .await
        })
    }
    fn apply_paid_grant<'a>(
        &'a self,
        id: &'a str,
        tier: &'a str,
        until: u64,
        reference: &'a str,
    ) -> impl std::future::Future<Output = Result<(Value, webagent_access::repository::TierSources)>>
           + Send
           + 'a {
        webagent_boundary::future(async move {
            self.access_repository()
                .apply_paid_grant(id, tier, until, reference)
                .await
        })
    }
    fn end_paid_grant<'a>(
        &'a self,
        id: &'a str,
        grant_reference: &'a str,
    ) -> impl std::future::Future<
        Output = Result<Option<(Value, webagent_access::repository::TierSources)>>,
    > + Send
           + 'a {
        webagent_boundary::future(async move {
            self.access_repository()
                .end_paid_grant(id, grant_reference)
                .await
        })
    }
    fn end_passed_grants<'a>(
        &'a self,
        id: &'a str,
        now: u64,
    ) -> impl std::future::Future<
        Output = Result<Option<(Value, webagent_access::repository::TierSources)>>,
    > + Send
           + 'a {
        webagent_boundary::future(async move {
            self.access_repository().end_passed_grants(id, now).await
        })
    }
    fn set_catalog_models<'a>(
        &'a self,
        id: &'a str,
        allowed: Option<bool>,
    ) -> impl std::future::Future<Output = Result<(Value, webagent_access::repository::TierSources)>>
           + Send
           + 'a {
        webagent_boundary::future(async move {
            self.access_repository()
                .set_catalog_models(id, allowed)
                .await
        })
    }
    fn accounts_above_free<'a>(
        &'a self,
    ) -> impl std::future::Future<Output = Result<Vec<webagent_access::repository::TierRow>>> + Send + 'a
    {
        webagent_boundary::future(
            async move { self.access_repository().accounts_above_free().await },
        )
    }
    fn full_user_tier<'a>(&'a self) -> impl std::future::Future<Output = &'static str> + Send + 'a {
        webagent_boundary::future(async move {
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
        })
    }
    fn entitlement_tier<'a>(
        &'a self,
        id: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Tier>>> + Send + 'a {
        webagent_boundary::future(
            async move { self.access_repository().entitlement_tier(id).await },
        )
    }
    fn entitlement_tiers<'a>(
        &'a self,
    ) -> impl std::future::Future<Output = Result<Vec<Tier>>> + Send + 'a {
        webagent_boundary::future(async move { self.access_repository().entitlement_tiers().await })
    }
    fn save_entitlement_tier<'a>(
        &'a self,
        tier: Tier,
        expected_revision: u64,
    ) -> impl std::future::Future<Output = Result<Tier>> + Send + 'a {
        webagent_boundary::future(async move {
            self.access_repository()
                .save_entitlement_tier(tier, expected_revision)
                .await
        })
    }
    fn agent_membership<'a>(
        &'a self,
        user_id: &'a str,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        webagent_boundary::future(async move {
            let view = self.for_agent(agent_id).await?;
            view.access_repository()
                .agent_membership(user_id, agent_id)
                .await
        })
    }
    fn agent_authority<'a>(
        &'a self,
        user_id: &'a str,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            let view = self.for_agent(agent_id).await?;
            view.access_repository()
                .agent_authority(user_id, agent_id)
                .await
        })
    }
    fn leave_agent<'a>(
        &'a self,
        user_id: &'a str,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            let view = self.for_agent(agent_id).await?;
            view.access_repository()
                .leave_agent(user_id, agent_id)
                .await
        })
    }
    fn agent_memberships<'a>(
        &'a self,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a {
        webagent_boundary::future(async move {
            let view = self.for_agent(agent_id).await?;
            view.access_repository().agent_memberships(agent_id).await
        })
    }
    fn assign_agent_membership<'a>(
        &'a self,
        actor_id: &'a str,
        user_id: &'a str,
        agent_id: &'a str,
        relationship: Relationship,
        agent_administrator: bool,
        expected_revision: u64,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            webagent_access::repository::validate_membership_actor(actor_id)?;
            webagent_access::repository::validate_membership_update(
                user_id,
                agent_id,
                relationship,
            )?;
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
        })
    }
    fn set_agent_membership<'a>(
        &'a self,
        user_id: &'a str,
        agent_id: &'a str,
        relationship: Relationship,
        expected_revision: u64,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            webagent_access::repository::validate_membership_update(
                user_id,
                agent_id,
                relationship,
            )?;
            let view = self.for_agent(agent_id).await?;
            view.access_repository()
                .set_agent_membership(user_id, agent_id, relationship, expected_revision)
                .await
        })
    }
    fn remove_account_memberships<'a>(
        &'a self,
        user_id: &'a str,
    ) -> impl std::future::Future<Output = Result<u64>> + Send + 'a {
        webagent_boundary::future(async move {
            let mut removed = 0;
            for agent in self.agent_ids().await? {
                // A stopped agent's database stays shut: the membership goes before it returns.
                if self.agent_stop(&agent).await?.is_some() {
                    webagent_storage::agent_stop::remove_member_later(
                        &self.app_pool,
                        &agent,
                        user_id,
                    )
                    .await?;
                    continue;
                }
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
        })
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
    fn init_policy_tiers<'a>(
        &'a self,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(async move { self.access_repository().init_policy_tiers().await })
    }
    fn write_access_policy(&self, value: &Value) -> Result<()> {
        self.access_repository().write_access_policy(value)
    }
}
