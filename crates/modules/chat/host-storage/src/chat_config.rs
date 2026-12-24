//! Per-agent chat configuration reads: an agent's stored overlay record and the effective chat
//! document (installation file plus that agent's valid overlay). Chat owns the merge rules.
use anyhow::Result;
use serde_json::Value;
use webagent_chat::agent_config as overlays;
use webagent_chat::configuration::read_chat_document;
use webagent_storage_host::StorageStore;

/// Read one agent's stored overlay record through that agent's database.
pub async fn record(store: &StorageStore, agent: &str, document: &str) -> Result<Value> {
    let view = store.for_agent(agent).await?;
    overlays::read(&view.agent_pool, &view, agent, document).await
}

/// Effective chat preferences for an agent: the installation file (`LIVE_PREFERENCES`) with
/// that agent's valid overlay.
pub async fn effective_chat(
    store: &StorageStore,
    base: &std::path::Path,
    agent: &str,
) -> Result<Value> {
    let base = read_chat_document(base).await?;
    Ok(overlays::effective(
        "chat",
        &base,
        &record(store, agent, "chat").await?["overlay"],
    ))
}

/// What decides one agent's chat: its look and arrangement, and the controls each level has.
pub async fn chat(store: &StorageStore, agent: &str) -> Result<webagent_chat::controls::Chat> {
    let view = store.for_agent(agent).await?;
    let (web, controls) = overlays::read_chat(&view.agent_pool, &view, agent).await?;
    webagent_chat::controls::Chat::load(agent, &web, &controls)
}
