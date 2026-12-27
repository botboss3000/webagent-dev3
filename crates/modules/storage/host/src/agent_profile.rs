//! Who an agent is, in the words of its own profile. The app's own models read it as the first
//! prompt of the agent, and outside agents as the greeting of their connection.
use crate::{agent_short_names, StorageStore};
use anyhow::Result;
use serde_json::{json, Value};

/// The slot name of the profile among an agent's prompts. No saved prompt can have it.
pub const PROFILE_SLOT: &str = "__profile__";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentProfile {
    pub name: String,
    pub short_name: Option<String>,
    pub description: String,
}

impl AgentProfile {
    /// The name, with the short name behind it when there is one.
    #[must_use]
    pub fn called(&self) -> String {
        match &self.short_name {
            Some(short) => format!("{} ({short})", self.name),
            None => self.name.clone(),
        }
    }

    /// The prompt that tells the agent who it is.
    #[must_use]
    pub fn prompt(&self) -> String {
        let mut prompt = format!("You are {}", self.called());
        if !self.description.is_empty() {
            prompt.push_str("\nDescription: ");
            prompt.push_str(&self.description);
        }
        prompt
    }
}

impl StorageStore {
    /// The profile of the bound agent `agent`; `None` when it has no record or no name.
    pub async fn agent_profile(&self, agent: &str) -> Result<Option<AgentProfile>> {
        let row: Option<(String, String)> =
            sqlx::query_as("SELECT name,description FROM agents WHERE id=?")
                .bind(agent)
                .fetch_optional(&self.agent_pool)
                .await?;
        let Some((name, description)) = row else {
            return Ok(None);
        };
        // One line, whatever was typed.
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            return Ok(None);
        }
        Ok(Some(AgentProfile {
            name,
            short_name: agent_short_names::of_agent(&self.app_pool, agent).await?,
            description: description.trim().to_owned(),
        }))
    }

    /// Everything the instructions of `agent` start with, in order: its profile, made from the
    /// record at this moment, and then its saved prompts.
    pub async fn instruction_slots(&self, agent: &str) -> Result<Vec<Value>> {
        let mut slots = self.list_agent_prompt_slots(agent).await?;
        if let Some(profile) = self.agent_profile(agent).await? {
            slots.insert(
                0,
                json!({"slot_name":PROFILE_SLOT,"content":profile.prompt()}),
            );
        }
        Ok(slots)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_says_only_what_is_filled_in() {
        let mut profile = AgentProfile {
            name: "Basil & Ember".into(),
            short_name: Some("basil-ember".into()),
            description: "Wood-fired kitchen".into(),
        };
        assert_eq!(
            profile.prompt(),
            "You are Basil & Ember (basil-ember)\nDescription: Wood-fired kitchen"
        );
        profile.description.clear();
        assert_eq!(profile.prompt(), "You are Basil & Ember (basil-ember)");
        profile.short_name = None;
        assert_eq!(profile.prompt(), "You are Basil & Ember");
    }
}
