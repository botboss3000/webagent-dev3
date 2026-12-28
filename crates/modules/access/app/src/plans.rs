//! The plans on offer and what each allows, for the Plans page and the landing page's pricing.
//!
//! `GET /api/v3/plans` is public: it returns the account levels from Free up to below
//! Administrator with their limits from the live policy, the same for everyone, and nothing
//! about any account. No prices: those are words of the pages (`config/web/plans.json`).
use crate::access::{account_ladder, run_limits::RunLimits, ADMINISTRATOR_TIER, FREE_TIER};
use crate::{Api, App, State};
use axum::Json;
use serde_json::{json, Value};
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_files::storage_policy::{StoragePolicy, TierStorage};

/// The code hosts the page names; a plan has them when its owners may use all of them.
const CODE_HOSTS: [&str; 3] = ["github", "gitlab", "cloudflare"];

/// The plans from smallest to largest as `{id, name, limits}`; a limit that is null means no
/// limit. `ceiling` is the server's run limit (0: none).
pub fn plans_of(
    policy: &Value,
    storage: Option<&StoragePolicy>,
    ceiling: usize,
) -> anyhow::Result<Vec<Value>> {
    let order = account_ladder::order(policy)?;
    let free = order.iter().position(|id| id == FREE_TIER);
    order
        .iter()
        .take(free.map_or(0, |index| index + 1))
        .rev()
        .filter(|id| *id != ADMINISTRATOR_TIER)
        .map(|id| {
            // What accounts on this level really get: every level above it caps it.
            let tier = account_ladder::effective(policy, id)?;
            let limits = tier.owner_limits;
            let owned = account_ladder::inherited(policy, id);
            let none = TierStorage::default();
            let space = storage
                .and_then(|storage| storage.tiers.get(id))
                .unwrap_or(&none);
            // One agent never takes more than its share of the server's runs.
            let at_once = crate::access::run_limits::lower(
                limits.agent_users_at_once,
                RunLimits::agent_cap(ceiling).and_then(|cap| u32::try_from(cap).ok()),
            );
            Ok(json!({"id":id,
            "name":policy["tier_names"][id].as_str().unwrap_or(id),
            "limits":{
                "agents":space.max_published_agents,
                "storage_mb":space.user_storage_mb,
                "sessions":tier.max_sessions,
                "daily_turns":tier.daily_turns,
                "automations":limits.automations,
                "code_hosts":CODE_HOSTS.iter()
                    .all(|host| crate::access::ability_tier_allowed(host, &owned, id)),
                "agent_users":limits.agent_users,
                "agent_users_at_once":at_once,
                "visitor_daily_turns":limits.visitor_daily_turns,
                "new_guests_per_agent_per_day":limits.new_guests_per_agent_per_day,
                "guest_retention_days":limits.guest_retention_days,
                "widgets":limits.widgets(),
                "widget_trial_days":limits.widget_trial_days,
                "runs_at_once":limits.runs_at_once,
                "run_seconds":limits.run_seconds,
                "run_steps":limits.run_steps,
                "compute_seconds_per_day":limits.compute_seconds_per_day,
            }}))
        })
        .collect()
}

pub async fn plans(State(app): State<App>) -> Api {
    let policy = app.store.read_access_policy()?;
    let storage = StoragePolicy::live().ok();
    let ceiling = crate::access::policy_file::server_run_ceiling();
    Ok(Json(
        json!({"plans":plans_of(&policy, storage.as_ref(), ceiling)?}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const POLICY: &str = include_str!("../../../../../config/access/policy.json");

    #[test]
    fn the_shipped_plans_run_from_free_up_and_leave_administrator_out() {
        let policy: Value = serde_json::from_str(POLICY).unwrap();
        let storage = StoragePolicy::parse(policy["storage"].to_string().as_bytes()).unwrap();
        let plans = plans_of(&policy, Some(&storage), 10).unwrap();
        let ids: Vec<&str> = plans
            .iter()
            .filter_map(|plan| plan["id"].as_str())
            .collect();
        assert_eq!(ids.first(), Some(&"free"));
        assert!(!ids.contains(&"administrator") && !ids.contains(&"anonymous"));
        for plan in &plans {
            let id = plan["id"].as_str().unwrap();
            let own = &policy["tiers"][id]["owner_limits"];
            assert_eq!(plan["name"], policy["tier_names"][id]);
            assert_eq!(plan["limits"]["agent_users"], own["agent_users"]);
            assert_eq!(
                plan["limits"]["storage_mb"],
                policy["storage"]["tiers"][id]["user_storage_mb"]
            );
            // Half the server's ten runs is the most one agent gets.
            assert!(plan["limits"]["agent_users_at_once"].as_u64().unwrap() <= 5);
        }
    }

    #[test]
    fn a_new_level_becomes_a_plan_and_is_capped_by_the_one_above() {
        let mut policy: Value = serde_json::from_str(POLICY).unwrap();
        let mut middle = policy["tiers"]["plus"].clone();
        middle["id"] = json!("middle");
        middle["owner_limits"]["agent_users"] = json!(900_000);
        policy["tiers"]["middle"] = middle;
        policy["tier_names"]["middle"] = json!("Middle");
        policy["tier_order"] = json!(["administrator", "plus", "middle", "free", "anonymous"]);
        let plans = plans_of(&policy, None, 0).unwrap();
        let ids: Vec<&str> = plans
            .iter()
            .filter_map(|plan| plan["id"].as_str())
            .collect();
        assert_eq!(ids, ["free", "middle", "plus"]);
        assert_eq!(
            plans[1]["limits"]["agent_users"],
            plans[2]["limits"]["agent_users"]
        );
        // No storage section and no server limit: nothing is claimed.
        assert_eq!(plans[1]["limits"]["storage_mb"], Value::Null);
        assert_eq!(plans[2]["limits"]["agent_users_at_once"], 9);
        assert_eq!(plans[2]["limits"]["widgets"], "yes");
    }
}
