//! list_webhooks: public projections of the actor's webhooks.
use super::public;
use crate::{NativeHost, PersonalReach};
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::HashMap;

/// The webhooks registered by agents whose owner is within `reach` (PERSONAL-REACH); each
/// agent's owner is looked up once.
pub(super) async fn list(host: &dyn NativeHost, reach: &PersonalReach) -> Result<Value> {
    let store = host.store();
    let mut webhooks = Vec::new();
    let mut seen: HashMap<String, bool> = HashMap::new();
    for record in store.list("core_webhook:").await? {
        let agent = super::agent_of(&record);
        let in_reach = match seen.get(agent) {
            Some(known) => *known,
            None => {
                let known = crate::agent_owner_in_reach(host, reach, agent).await?;
                seen.insert(agent.to_owned(), known);
                known
            }
        };
        if in_reach {
            webhooks.push(public(&record));
        }
        if webhooks.len() == 100 {
            break;
        }
    }
    Ok(json!({ "webhooks": webhooks }))
}
