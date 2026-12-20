use anyhow::Result;
use serde_json::Value;
use webagent_access::capabilities::{CapabilityLevel, CapabilityLevels};
use webagent_storage_host::StorageStore;

/// Capability levels on the storage handle; import the trait to call them on `Store`.
pub trait CapabilityStore {
    fn capability_levels<'a>(
        &'a self,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<CapabilityLevels>> + Send + 'a;
    fn save_capability_level<'a>(
        &'a self,
        agent: &'a str,
        level: CapabilityLevel,
        expected: u64,
    ) -> impl std::future::Future<Output = Result<CapabilityLevels>> + Send + 'a;
    fn assign_capability_level<'a>(
        &'a self,
        actor: &'a str,
        user: &'a str,
        agent: &'a str,
        level: &'a str,
        expected: u64,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
}

impl CapabilityStore for StorageStore {
    fn capability_levels<'a>(
        &'a self,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<CapabilityLevels>> + Send + 'a {
        webagent_boundary::future(async move {
            let view = self.for_agent(agent).await?;
            view.access_repository().capability_levels(agent).await
        })
    }
    fn save_capability_level<'a>(
        &'a self,
        agent: &'a str,
        level: CapabilityLevel,
        expected: u64,
    ) -> impl std::future::Future<Output = Result<CapabilityLevels>> + Send + 'a {
        webagent_boundary::future(async move {
            level.validate()?;
            let view = self.for_agent(agent).await?;
            view.access_repository()
                .save_capability_level(agent, level, expected)
                .await
        })
    }
    fn assign_capability_level<'a>(
        &'a self,
        actor: &'a str,
        user: &'a str,
        agent: &'a str,
        level: &'a str,
        expected: u64,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            webagent_access::capabilities::validate_level_id(level)?;
            let view = self.for_agent(agent).await?;
            view.access_repository()
                .assign_capability_level(actor, user, agent, level, expected)
                .await
        })
    }
}
