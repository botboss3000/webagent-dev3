use anyhow::Result;
use serde_json::Value;
use webagent_access::authority::LiveAccess;
use webagent_access::{Permission, Relationship};
use webagent_storage_host::StorageStore;

/// Live access decisions on the storage handle; import the trait to call them on `Store`.
#[allow(async_fn_in_trait)] // Called on the concrete handle, whose futures stay `Send`.
pub trait AccessPolicyStore {
    async fn live_access(&self, user_id: &str, agent_id: &str) -> Result<LiveAccess>;
    async fn set_agent_permissions(
        &self,
        agent: &str,
        expected: u64,
        abilities: Value,
        tools: Value,
    ) -> Result<Value>;
    async fn agent_tool_permissions(&self, agent_id: &str) -> Result<Value>;
    async fn set_agent_tool_permissions(
        &self,
        agent_id: &str,
        expected_revision: u64,
        permissions: std::collections::BTreeMap<String, Permission>,
    ) -> Result<Value>;
    async fn agent_ability_permissions(&self, agent_id: &str) -> Result<Value>;
    async fn set_agent_ability_permissions(
        &self,
        agent_id: &str,
        expected_revision: u64,
        permissions: std::collections::BTreeMap<String, Permission>,
    ) -> Result<Value>;
    async fn agent_tool_callers(&self, agent_id: &str) -> Result<Value>;
    async fn set_agent_tool_callers(
        &self,
        agent_id: &str,
        expected_revision: u64,
        callers: std::collections::BTreeMap<String, Vec<Relationship>>,
    ) -> Result<Value>;
}

impl AccessPolicyStore for StorageStore {
    async fn live_access(&self, user_id: &str, agent_id: &str) -> Result<LiveAccess> {
        webagent_access::authority::validate_live_access(user_id, agent_id)?;
        let view = self.for_agent(agent_id).await?;
        view.access_repository()
            .live_access(user_id, agent_id)
            .await
    }
    async fn set_agent_permissions(
        &self,
        agent: &str,
        expected: u64,
        abilities: Value,
        tools: Value,
    ) -> Result<Value> {
        webagent_access::authority::validate_set_agent_permissions(
            agent, expected, &abilities, &tools,
        )?;
        let view = self.for_agent(agent).await?;
        view.access_repository()
            .set_agent_permissions(agent, expected, abilities, tools)
            .await
    }
    async fn agent_tool_permissions(&self, agent_id: &str) -> Result<Value> {
        let view = self.for_agent(agent_id).await?;
        view.access_repository()
            .agent_tool_permissions(agent_id)
            .await
    }
    async fn set_agent_tool_permissions(
        &self,
        agent_id: &str,
        expected_revision: u64,
        permissions: std::collections::BTreeMap<String, Permission>,
    ) -> Result<Value> {
        webagent_access::authority::validate_set_agent_tool_permissions(
            agent_id,
            expected_revision,
            &permissions,
        )?;
        let view = self.for_agent(agent_id).await?;
        view.access_repository()
            .set_agent_tool_permissions(agent_id, expected_revision, permissions)
            .await
    }
    async fn agent_ability_permissions(&self, agent_id: &str) -> Result<Value> {
        let view = self.for_agent(agent_id).await?;
        view.access_repository()
            .agent_ability_permissions(agent_id)
            .await
    }
    async fn set_agent_ability_permissions(
        &self,
        agent_id: &str,
        expected_revision: u64,
        permissions: std::collections::BTreeMap<String, Permission>,
    ) -> Result<Value> {
        webagent_access::authority::validate_set_agent_ability_permissions(
            agent_id,
            expected_revision,
            &permissions,
        )?;
        let view = self.for_agent(agent_id).await?;
        view.access_repository()
            .set_agent_ability_permissions(agent_id, expected_revision, permissions)
            .await
    }
    async fn agent_tool_callers(&self, agent_id: &str) -> Result<Value> {
        let view = self.for_agent(agent_id).await?;
        view.access_repository().agent_tool_callers(agent_id).await
    }
    async fn set_agent_tool_callers(
        &self,
        agent_id: &str,
        expected_revision: u64,
        callers: std::collections::BTreeMap<String, Vec<Relationship>>,
    ) -> Result<Value> {
        webagent_access::authority::validate_set_agent_tool_callers(
            agent_id,
            expected_revision,
            &callers,
        )?;
        let view = self.for_agent(agent_id).await?;
        view.access_repository()
            .set_agent_tool_callers(agent_id, expected_revision, callers)
            .await
    }
}
