use anyhow::Result;
use serde_json::Value;
use webagent_access::capabilities::{CapabilityLevel, CapabilityLevels};
use webagent_storage_host::StorageStore;

/// Capability levels on the storage handle; import the trait to call them on `Store`.
#[allow(async_fn_in_trait)] // Called on the concrete handle, whose futures stay `Send`.
pub trait CapabilityStore {
    async fn capability_levels(&self, agent: &str) -> Result<CapabilityLevels>;
    async fn save_capability_level(
        &self,
        agent: &str,
        level: CapabilityLevel,
        expected: u64,
    ) -> Result<CapabilityLevels>;
    async fn assign_capability_level(
        &self,
        actor: &str,
        user: &str,
        agent: &str,
        level: &str,
        expected: u64,
    ) -> Result<Value>;
}

impl CapabilityStore for StorageStore {
    async fn capability_levels(&self, agent: &str) -> Result<CapabilityLevels> {
        let view = self.for_agent(agent).await?;
        view.access_repository().capability_levels(agent).await
    }
    async fn save_capability_level(
        &self,
        agent: &str,
        level: CapabilityLevel,
        expected: u64,
    ) -> Result<CapabilityLevels> {
        level.validate()?;
        let view = self.for_agent(agent).await?;
        view.access_repository()
            .save_capability_level(agent, level, expected)
            .await
    }
    async fn assign_capability_level(
        &self,
        actor: &str,
        user: &str,
        agent: &str,
        level: &str,
        expected: u64,
    ) -> Result<Value> {
        webagent_access::capabilities::validate_level_id(level)?;
        let view = self.for_agent(agent).await?;
        view.access_repository()
            .assign_capability_level(actor, user, agent, level, expected)
            .await
    }
}
