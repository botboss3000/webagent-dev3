use anyhow::Result;
use serde_json::Value;
use webagent_access::authority::LiveAccess;
use webagent_access::{Permission, Relationship};
use webagent_storage_host::StorageStore;

/// Live access decisions on the storage handle; import the trait to call them on `Store`.
pub trait AccessPolicyStore {
    fn live_access<'a>(
        &'a self,
        user_id: &'a str,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<LiveAccess>> + Send + 'a;
    /// [`webagent_access::storage::Repository::designer_member_access`].
    fn designer_member_access<'a>(
        &'a self,
        user_id: &'a str,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<LiveAccess>> + Send + 'a;
    fn set_agent_permissions<'a>(
        &'a self,
        agent: &'a str,
        expected: u64,
        abilities: Value,
        tools: Value,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    fn agent_tool_permissions<'a>(
        &'a self,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    fn set_agent_tool_permissions<'a>(
        &'a self,
        agent_id: &'a str,
        expected_revision: u64,
        permissions: std::collections::BTreeMap<String, Permission>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    fn agent_ability_permissions<'a>(
        &'a self,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    fn set_agent_ability_permissions<'a>(
        &'a self,
        agent_id: &'a str,
        expected_revision: u64,
        permissions: std::collections::BTreeMap<String, Permission>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    fn agent_tool_callers<'a>(
        &'a self,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    fn set_agent_tool_callers<'a>(
        &'a self,
        agent_id: &'a str,
        expected_revision: u64,
        callers: std::collections::BTreeMap<String, Vec<Relationship>>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
}

impl AccessPolicyStore for StorageStore {
    fn live_access<'a>(
        &'a self,
        user_id: &'a str,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<LiveAccess>> + Send + 'a {
        webagent_boundary::future(self.resolve_live_access(user_id, agent_id))
    }
    fn designer_member_access<'a>(
        &'a self,
        user_id: &'a str,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<LiveAccess>> + Send + 'a {
        webagent_boundary::future(async move {
            webagent_access::authority::validate_live_access(user_id, agent_id)?;
            let view = self.for_agent(agent_id).await?;
            view.access_repository()
                .designer_member_access(user_id, agent_id)
                .await
        })
    }
    fn set_agent_permissions<'a>(
        &'a self,
        agent: &'a str,
        expected: u64,
        abilities: Value,
        tools: Value,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            webagent_access::authority::validate_set_agent_permissions(
                agent, expected, &abilities, &tools,
            )?;
            let view = self.for_agent(agent).await?;
            view.access_repository()
                .set_agent_permissions(agent, expected, abilities, tools)
                .await
        })
    }
    fn agent_tool_permissions<'a>(
        &'a self,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            let view = self.for_agent(agent_id).await?;
            view.access_repository()
                .agent_tool_permissions(agent_id)
                .await
        })
    }
    fn set_agent_tool_permissions<'a>(
        &'a self,
        agent_id: &'a str,
        expected_revision: u64,
        permissions: std::collections::BTreeMap<String, Permission>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            webagent_access::authority::validate_set_agent_tool_permissions(
                agent_id,
                expected_revision,
                &permissions,
            )?;
            let view = self.for_agent(agent_id).await?;
            view.access_repository()
                .set_agent_tool_permissions(agent_id, expected_revision, permissions)
                .await
        })
    }
    fn agent_ability_permissions<'a>(
        &'a self,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            let view = self.for_agent(agent_id).await?;
            view.access_repository()
                .agent_ability_permissions(agent_id)
                .await
        })
    }
    fn set_agent_ability_permissions<'a>(
        &'a self,
        agent_id: &'a str,
        expected_revision: u64,
        permissions: std::collections::BTreeMap<String, Permission>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            webagent_access::authority::validate_set_agent_ability_permissions(
                agent_id,
                expected_revision,
                &permissions,
            )?;
            let view = self.for_agent(agent_id).await?;
            view.access_repository()
                .set_agent_ability_permissions(agent_id, expected_revision, permissions)
                .await
        })
    }
    fn agent_tool_callers<'a>(
        &'a self,
        agent_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            let view = self.for_agent(agent_id).await?;
            view.access_repository().agent_tool_callers(agent_id).await
        })
    }
    fn set_agent_tool_callers<'a>(
        &'a self,
        agent_id: &'a str,
        expected_revision: u64,
        callers: std::collections::BTreeMap<String, Vec<Relationship>>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            webagent_access::authority::validate_set_agent_tool_callers(
                agent_id,
                expected_revision,
                &callers,
            )?;
            let view = self.for_agent(agent_id).await?;
            view.access_repository()
                .set_agent_tool_callers(agent_id, expected_revision, callers)
                .await
        })
    }
}
