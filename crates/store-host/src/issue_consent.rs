//! Whether an account's failures count as detected issues (docs/issue-reporting.md, "System
//! failures"): the store side of `webagent_issue_reporting::system::counts`. An account counts
//! only through an agent it owns whose Issue Reporting is saved on for the owner level. Members
//! and visitors of someone else's agent do not: the owner's choice is not their consent. To
//! include them later, change [`counted`] only.
use crate::store::StoreExt;
use crate::Store;
use anyhow::Result;
use std::sync::Arc;
use webagent_access_host_storage::CapabilityStore;
use webagent_issue_reporting::system::Consent;

/// Agents read per account when no agent is named.
const AGENTS_LIMIT: i64 = 64;
/// The capability level an agent's owner works at.
const OWNER_LEVEL: &str = "operator";

/// The check the filing task asks, reading through `store`.
pub fn consent(store: Store) -> Consent {
    Arc::new(move |account: String, agent: Option<String>| {
        let store = store.clone();
        Box::pin(async move { has_issue_reporting(&store, &account, agent.as_deref()).await })
    })
}

/// Whether `account` has Issue Reporting on: for `agent` when given, else for any agent it owns.
pub async fn has_issue_reporting(
    store: &Store,
    account: &str,
    agent: Option<&str>,
) -> Result<bool> {
    let agents: Vec<(String, String)> = match agent {
        Some(agent) => {
            sqlx::query_as("SELECT id,owner_id FROM agent_directory WHERE id=?")
                .bind(agent)
                .fetch_all(&store.app_pool)
                .await?
        }
        None => {
            sqlx::query_as(
                "SELECT id,owner_id FROM agent_directory WHERE owner_id=? ORDER BY id LIMIT ?",
            )
            .bind(account)
            .bind(AGENTS_LIMIT)
            .fetch_all(&store.app_pool)
            .await?
        }
    };
    for (agent, owner) in agents {
        if !counted(account, &owner) {
            continue;
        }
        if store.agent_stop(&agent).await?.is_none() && owner_level_on(store, &agent).await? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whose choice counts for `account` on an agent owned by `owner`: only its own.
fn counted(account: &str, owner: &str) -> bool {
    !account.is_empty() && account == owner
}

/// Whether Issue Reporting is on for `agent` at its owner's level: the agent's saved ability
/// controls decorated by that level, read as the run reads them (unsaved counts as off).
async fn owner_level_on(store: &Store, agent: &str) -> Result<bool> {
    let view = store.for_agent(agent).await?;
    let mut visibility = view.agent_abilities_for(agent).await?;
    let levels = view.capability_levels(agent).await?;
    let Some(level) = levels.levels.get(OWNER_LEVEL) else {
        return Ok(false);
    };
    level.decorate_visibility(&mut visibility);
    Ok(visibility["visibility"]["issue_reporting"]
        .as_str()
        .is_some_and(|mode| mode != "off"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    /// Only the agent's owner counts through it: not a member, not a guest, not nobody.
    fn only_the_owner_counts_through_an_agent() {
        assert!(counted("alice", "alice"));
        assert!(!counted("bob", "alice"));
        assert!(!counted("guest-1", "alice"));
        assert!(!counted("", ""));
    }
}
