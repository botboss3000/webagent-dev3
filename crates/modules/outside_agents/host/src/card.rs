//! What an agent's own pages show about outside agents (docs/outside-agents/access.md, 8.2): the
//! facts beside the switches of its levels, and the addresses a person gives to an assistant.
use crate::routes::Door;
use anyhow::Result;
use serde_json::{json, Map, Value};
use webagent_access::outside_access::{OutsideAccess, Settings};
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_app_state::App;
use webagent_configuration::designer::is_designer;
use webagent_outside_agents::{resource_address, Way};

/// For the people who manage `agent`: whether the app-wide switch is on, the address of each
/// way, and whether visitors are let in. None for the Designer agent, which no outside agent
/// reaches.
pub async fn card(app: &App, agent: &str) -> Result<Option<Value>> {
    Door::live(app).card(agent).await
}

/// The address of each way that `level` has open now; none while nothing is open.
pub fn open_addresses(app: &App, agent: &str, level: &OutsideAccess) -> Result<Option<Value>> {
    Door::live(app).open_addresses(agent, level)
}

fn addresses(origin: &str, agent: &str, ways: impl Iterator<Item = Way>) -> Map<String, Value> {
    ways.map(|way| {
        let address = resource_address(origin, agent, way);
        (way.as_str().to_owned(), address.into())
    })
    .collect()
}

impl Door<'_> {
    pub(crate) async fn card(&self, agent: &str) -> Result<Option<Value>> {
        if is_designer(agent) {
            return Ok(None);
        }
        // Without a public address of its own the app cannot be reached at all.
        let addresses = self
            .origin
            .as_deref()
            .map(|origin| addresses(origin, agent, Way::ALL.into_iter()));
        Ok(Some(json!({
            "enabled": Settings::live(&self.store.read_access_policy()?).enabled,
            "addresses": addresses,
            "visitors": self.guests(agent).await?.is_some(),
        })))
    }

    pub(crate) fn open_addresses(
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
        let ways = Way::ALL.into_iter().filter(|way| way.open_in(level));
        Ok(Some(addresses(origin, agent, ways).into()))
    }
}
