//! What an agent's own pages show about outside agents (docs/outside-agents/access.md, 8.2): the
//! facts beside the switches of its levels, and the addresses a person gives to an assistant.
use crate::routes::Door;
use anyhow::Result;
use serde_json::{json, Value};
use webagent_access::outside_access::{OutsideAccess, Settings};
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_app_state::App;
use webagent_configuration::designer::is_designer;
use webagent_outside_agents::{Address, Way};
use webagent_storage_host::agent_short_names;

/// For the people who manage `agent`: whether the app-wide switch is on, its addresses and short
/// name, and whether visitors are let in. None for the Designer agent, which no outside agent
/// reaches.
pub async fn card(app: &App, agent: &str) -> Result<Option<Value>> {
    Door::live(app).card(agent).await
}

/// The addresses that let in somebody at `level` now; none while nothing is open.
pub async fn open_addresses(
    app: &App,
    agent: &str,
    level: &OutsideAccess,
) -> Result<Option<Value>> {
    Door::live(app).open_addresses(agent, level).await
}

/// `common`, the address of the app itself, is the app's own agent's.
fn addresses(origin: &str, agent: &str, name: &str, open: impl Fn(Way) -> bool) -> Value {
    let mut addresses = json!({});
    if open(Way::McpAgent) || open(Way::McpTools) {
        if agent == agent_short_names::APP_AGENT {
            addresses["common"] = Address::Common.url(origin).into();
        }
        addresses["mcp"] = Address::Mcp(name.to_owned()).url(origin).into();
    }
    if open(Way::A2a) {
        addresses["a2a"] = Address::A2a(name.to_owned()).url(origin).into();
    }
    addresses
}

impl Door<'_> {
    pub(crate) async fn card(&self, agent: &str) -> Result<Option<Value>> {
        if is_designer(agent) {
            return Ok(None);
        }
        let name = self.short_name(agent).await?;
        // Without a public address of its own the app cannot be reached at all.
        let addresses = self
            .origin
            .as_deref()
            .map(|origin| addresses(origin, agent, &name, |_| true));
        Ok(Some(json!({
            "enabled": Settings::live(&self.store.read_access_policy()?).enabled,
            "addresses": addresses,
            "short_name": name,
            "visitors": self.guests(agent).await?.is_some(),
        })))
    }

    /// The short name of `agent`, made now when it has none yet.
    pub(crate) async fn short_name(&self, agent: &str) -> Result<String> {
        let pool = &self.store.app_pool;
        if let Some(name) = agent_short_names::of_agent(pool, agent).await? {
            return Ok(name);
        }
        let view = self.store.for_agent(agent).await?;
        let called: String = sqlx::query_scalar("SELECT name FROM agents WHERE id=?")
            .bind(agent)
            .fetch_one(&view.agent_pool)
            .await?;
        agent_short_names::ensure(pool, agent, &called).await
    }

    pub(crate) async fn open_addresses(
        &self,
        agent: &str,
        level: &OutsideAccess,
    ) -> Result<Option<Value>> {
        if level.is_off() || is_designer(agent) {
            return Ok(None);
        }
        let Some((_, origin)) = self.open()? else {
            return Ok(None);
        };
        let name = self.short_name(agent).await?;
        Ok(Some(addresses(origin, agent, &name, |way| {
            way.open_in(level)
        })))
    }
}
