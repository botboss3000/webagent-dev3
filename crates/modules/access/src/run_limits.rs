//! Run-sharing limits from the access policy's `run_limits` section: slots kept for
//! administrators, paid-tier priority and command limits. Per-agent run and turn limits are
//! on each agent's capability levels (`runs_at_once`, `daily_turns`); per-account limits are on the account levels (`Tier`). Limits are counts only (turns,
//! processor seconds): the open app has no money limit (plus tier spec 8.1).
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The `run_limits` section; every field is optional in the file.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RunLimits {
    /// Loop run slots only administrators may take: ordinary runs start while fewer than
    /// `scheduler.max_active_runs - reserved_admin_runs` runs are going.
    pub reserved_admin_runs: u32,
    /// Retired app-wide per-agent caps (now each agent's capability levels); the live file may
    /// still hold them until it is next saved, so they are read and ignored.
    #[serde(rename = "max_active_runs_per_agent", skip_serializing)]
    pub retired_agent_runs: Option<serde::de::IgnoredAny>,
    #[serde(rename = "agent_daily_turns", skip_serializing)]
    pub retired_agent_daily_turns: Option<serde::de::IgnoredAny>,
    /// Processor seconds all `shell` and `python` commands of one run may use together.
    pub command_cpu_seconds_per_run: Option<u32>,
    /// Processor seconds one account's commands may use per day (UTC).
    pub command_cpu_seconds_per_user_day: Option<u32>,
    /// Commands one run may have going at once.
    pub concurrent_commands_per_run: Option<u32>,
    /// Commands one account's runs may have going at once.
    pub concurrent_commands_per_user: Option<u32>,
    /// Ordinary run slots kept for agents whose owner is on a paid tier (ranked above Free,
    /// below Administrator): runs on other agents (Free) may hold at most the ordinary
    /// ceiling less this many. 0 keeps nothing back; slots are never held empty for long,
    /// since a Free run past `free_max_wait_seconds` is no longer held back.
    pub plus_reserved_runs: u32,
    /// Seconds a Free run waits before it is served like a paid one (first in line and not
    /// held back by `plus_reserved_runs`), so Free is slowed, never starved.
    pub free_max_wait_seconds: u32,
}

impl Default for RunLimits {
    fn default() -> Self {
        Self {
            reserved_admin_runs: 1,
            retired_agent_runs: None,
            retired_agent_daily_turns: None,
            command_cpu_seconds_per_run: Some(3_600),
            command_cpu_seconds_per_user_day: Some(14_400),
            concurrent_commands_per_run: Some(2),
            concurrent_commands_per_user: Some(4),
            plus_reserved_runs: 0,
            free_max_wait_seconds: 120,
        }
    }
}

impl RunLimits {
    /// Interpret the access-policy document; a missing section takes the defaults.
    pub fn from_policy(policy: &Value) -> Result<Self> {
        let Some(section) = policy.get("run_limits") else {
            return Ok(Self::default());
        };
        if !section.is_object() {
            bail!("Invalid run_limits policy: expected an object");
        }
        let limits: Self = serde_json::from_value(section.clone())
            .map_err(|error| anyhow!("Invalid run_limits policy: {error}"))?;
        if limits.reserved_admin_runs > 64 {
            bail!("run_limits.reserved_admin_runs must be 0..=64");
        }
        if limits.plus_reserved_runs > 64 {
            bail!("run_limits.plus_reserved_runs must be 0..=64");
        }
        if limits.free_max_wait_seconds > 86_400 {
            bail!("run_limits.free_max_wait_seconds must be 0..=86400");
        }
        for (name, value, max) in [
            (
                "command_cpu_seconds_per_run",
                limits.command_cpu_seconds_per_run,
                360_000,
            ),
            (
                "command_cpu_seconds_per_user_day",
                limits.command_cpu_seconds_per_user_day,
                8_640_000,
            ),
            (
                "concurrent_commands_per_run",
                limits.concurrent_commands_per_run,
                64,
            ),
            (
                "concurrent_commands_per_user",
                limits.concurrent_commands_per_user,
                256,
            ),
        ] {
            if value.is_some_and(|value| value == 0 || value > max) {
                bail!("run_limits.{name} must be 1..={max}");
            }
        }
        Ok(limits)
    }

    /// The built-in cap on one agent's non-administrator runs at once for a loop ceiling of
    /// `global` runs: half of it, at least 2, so one agent never fills the server (0: no
    /// ceiling, so no cap). Not a setting.
    #[must_use]
    pub fn agent_cap(global: usize) -> Option<usize> {
        (global != 0).then(|| (global / 2).max(2))
    }

    /// Runs going at which ordinary runs stop starting: the ceiling less the reserved slots,
    /// at least 1 (`None` when the loop has no ceiling).
    #[must_use]
    pub fn ordinary_ceiling(&self, global: usize) -> Option<usize> {
        let reserved = usize::try_from(self.reserved_admin_runs).unwrap_or(usize::MAX);
        (global != 0).then(|| global.saturating_sub(reserved).max(1))
    }

    /// Held slots Free runs may take at once: the ordinary ceiling less `plus_reserved_runs`,
    /// at least 1 (`None`: nothing is kept back).
    #[must_use]
    pub fn free_cap(&self, global: usize) -> Option<usize> {
        let reserved = usize::try_from(self.plus_reserved_runs).unwrap_or(usize::MAX);
        if reserved == 0 {
            return None;
        }
        self.ordinary_ceiling(global)
            .map(|ordinary| ordinary.saturating_sub(reserved).max(1))
    }
}

/// QUEUE-LEVELS: where a queued run stands in the scheduler's line, by the plan of the agent's
/// owner, along the account ladder (`tier_order`): 0 an administrator's own run on an
/// administrator's agent, 1 a tier ranked above Free (Plus), 2 Free and anyone else's run on an
/// administrator's agent (its visitors and members wait behind Plus, user decision 2026-12-23),
/// 3 a tier below Free (a guest's) or an unknown one. `owner_tiers` is the owner's tier and every
/// tier ranked below it (`LiveAccess::owner_tiers`); `administrator_caller` is whether the run's
/// requester is an administrator. A run that has waited `free_max_wait_seconds` counts as
/// [`PROMOTED_LEVEL`] (the scheduler's `queue_levels`).
#[must_use]
pub fn queue_level(owner_tier: &str, owner_tiers: &[String], administrator_caller: bool) -> i64 {
    if owner_tier == crate::ADMINISTRATOR_TIER {
        if administrator_caller {
            0
        } else {
            2
        }
    } else if !owner_tiers.iter().any(|tier| tier == crate::FREE_TIER) {
        3
    } else if owner_tier == crate::FREE_TIER {
        2
    } else {
        1
    }
}

/// The level a Free or guest-owned run moves up to once it has waited `free_max_wait_seconds`:
/// Plus's, behind Administrator, so nobody waits for ever.
pub const PROMOTED_LEVEL: i64 = 1;

/// Where a tier holds a number of runs (or people) at once that the server's run limit bounds.
const RUNS_AT_ONCE: [&str; 3] = [
    "/max_active_runs",
    "/owner_limits/runs_at_once",
    "/owner_limits/agent_users_at_once",
];

/// A tier value above the server's run limit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Above {
    pub tier: String,
    /// The value's place in the tier, such as `owner_limits.runs_at_once`.
    pub name: String,
    pub value: u64,
}

impl Above {
    /// The value's JSON pointer in its tier.
    fn place(&self) -> String {
        format!("/{}", self.name.replace('.', "/"))
    }
}

/// The tier values that ask for more runs at once than the server can hold (plus tier spec
/// 8.2): every tier but Administrator's `max_active_runs` and owner limits' `runs_at_once` and
/// `agent_users_at_once` above `ceiling`, the loop's `scheduler.max_active_runs` (0: no
/// ceiling, nothing is above it).
#[must_use]
pub fn above_ceiling(policy: &Value, ceiling: usize) -> Vec<Above> {
    let limit = u64::try_from(ceiling).unwrap_or(u64::MAX);
    let mut above = Vec::new();
    if ceiling == 0 {
        return above;
    }
    for (tier, definition) in policy["tiers"].as_object().into_iter().flatten() {
        if tier == crate::ADMINISTRATOR_TIER {
            continue;
        }
        for place in RUNS_AT_ONCE {
            let value = definition.pointer(place).and_then(Value::as_u64);
            if let Some(value) = value.filter(|value| *value > limit) {
                above.push(Above {
                    tier: tier.clone(),
                    name: place[1..].replace('/', "."),
                    value,
                });
            }
        }
    }
    above
}

/// Put the policy file's own values back into `policy`, about to be saved, wherever it still
/// holds the lowered one ([`lower_to_ceiling`]) for a `file` value [`above_ceiling`]. The level
/// `saved_tier`, saved on its own, keeps what was given. Returns the file's values the save does
/// replace, each with the new one (null: no limit any more).
#[must_use]
pub(crate) fn keep_above_ceiling(
    policy: &mut Value,
    file: &Value,
    ceiling: usize,
    saved_tier: Option<&str>,
) -> Vec<(Above, Value)> {
    let mut replaced = Vec::new();
    for found in above_ceiling(file, ceiling) {
        let Some(tier) = policy
            .get_mut("tiers")
            .and_then(|tiers| tiers.get_mut(&found.tier))
        else {
            continue;
        };
        match tier.pointer_mut(&found.place()) {
            Some(value) if *value == ceiling && saved_tier != Some(found.tier.as_str()) => {
                *value = Value::from(found.value);
            }
            new => {
                let new = new.map_or(Value::Null, |value| value.clone());
                replaced.push((found, new));
            }
        }
    }
    replaced
}

/// Refuse to save a policy or a server limit with a tier value [`above_ceiling`].
pub fn check_ceiling(policy: &Value, ceiling: usize) -> Result<()> {
    if let Some(Above { tier, name, value }) = above_ceiling(policy, ceiling).first() {
        bail!("Tier {tier}: {name} {value} is above the server's limit of {ceiling} runs at once");
    }
    Ok(())
}

/// Lower every tier value [`above_ceiling`] to the ceiling, never raising one; returns the
/// values as they were.
pub fn lower_to_ceiling(policy: &mut Value, ceiling: usize) -> Vec<Above> {
    let above = above_ceiling(policy, ceiling);
    for found in &above {
        if let Some(value) = policy["tiers"][&found.tier].pointer_mut(&found.place()) {
            *value = Value::from(ceiling);
        }
    }
    above
}

/// A level's 24-hour, 7-day and 30-day message limits with one agent, as
/// `(limit, window seconds, label)`. The 24-hour one is capped by the agent owner's plan
/// (`ceilings`): its visitor ceiling for the Visitor level (widget guests included), its member
/// ceiling for every other level. For an owner who is `paying` (`OwnerCatalog::paying`) the
/// visitor ceiling is only where the Visitor level starts: the agent's own number, higher or
/// lower, replaces it. Operators are never limited (callers skip them).
#[must_use]
pub fn turn_windows(
    level: &crate::capabilities::CapabilityLevel,
    ceilings: &crate::OwnerLimits,
    paying: bool,
) -> [(Option<u32>, i64, &'static str); 3] {
    let daily = match (level.id == "visitor", paying) {
        (true, true) => level.daily_turns.or(ceilings.visitor_daily_turns),
        (true, false) => lower(level.daily_turns, ceilings.visitor_daily_turns),
        (false, _) => lower(level.daily_turns, ceilings.member_daily_turns),
    };
    [
        (daily, 86_400, "24 hours"),
        (level.weekly_turns, 7 * 86_400, "7 days"),
        (level.monthly_turns, 30 * 86_400, "30 days"),
    ]
}

/// The stricter of two optional limits (absent means no limit).
#[must_use]
pub fn lower<T: PartialOrd>(left: Option<T>, right: Option<T>) -> Option<T> {
    match (left, right) {
        (Some(a), Some(b)) => Some(if b < a { b } else { a }),
        (a, None) => a,
        (None, b) => b,
    }
}

/// Why a further model turn is refused after `used` turns today, or `None` while within
/// `turns`. `whose` names the limit ("your account level", "this agent").
#[must_use]
pub fn daily_refusal(used: u64, turns: Option<u32>, whose: &str) -> Option<String> {
    let limit = turns?;
    (used >= u64::from(limit)).then(|| {
        format!(
            "Daily usage limit reached: {whose} allows {limit} model turn{} a day. It resets at 00:00 UTC.",
            if limit == 1 { "" } else { "s" }
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_windows_add_a_weekly_window_and_cap_only_the_daily_one() {
        let mut level = crate::capabilities::CapabilityLevel::refused();
        level.id = "member".into();
        level.daily_turns = Some(30);
        level.weekly_turns = Some(90);
        level.monthly_turns = None;
        let ceilings = crate::OwnerLimits {
            member_daily_turns: Some(20),
            ..Default::default()
        };
        assert_eq!(
            turn_windows(&level, &ceilings, true),
            [
                (Some(20), 86_400, "24 hours"),
                (Some(90), 604_800, "7 days"),
                (None, 2_592_000, "30 days"),
            ]
        );
        level.weekly_turns = Some(0);
        assert!(level.validate().is_err(), "a zero weekly limit is refused");
    }

    #[test]
    fn a_paying_owners_own_visitor_number_replaces_the_plans() {
        let ceilings = crate::OwnerLimits {
            member_daily_turns: Some(20),
            visitor_daily_turns: Some(100),
            ..Default::default()
        };
        let daily = |id: &str, own, paying| {
            let mut level = crate::capabilities::CapabilityLevel::refused();
            level.id = id.into();
            level.daily_turns = own;
            turn_windows(&level, &ceilings, paying)[0].0
        };
        assert_eq!(daily("visitor", Some(200), true), Some(200), "raised");
        assert_eq!(daily("visitor", Some(40), true), Some(40), "lowered");
        assert_eq!(daily("visitor", None, true), Some(100), "never unlimited");
        // Saved while paying, not deleted: it only stops counting.
        assert_eq!(daily("visitor", Some(200), false), Some(100));
        assert_eq!(daily("visitor", Some(40), false), Some(40));
        assert_eq!(daily("visitor", None, false), Some(100));
        assert_eq!(
            daily("member", Some(200), true),
            Some(20),
            "members as before"
        );
    }

    #[test]
    fn queue_levels_follow_the_owners_place_on_the_ladder() {
        let tiers = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        let ladder = ["administrator", "plus", "free", "anonymous"];
        assert_eq!(queue_level("administrator", &tiers(&ladder), true), 0);
        // Anyone else on an administrator's agent waits behind Plus, at Free's level.
        assert_eq!(queue_level("administrator", &tiers(&ladder), false), 2);
        assert_eq!(queue_level("plus", &tiers(&ladder[1..]), false), 1);
        // An administrator on someone else's agent stands where that owner's plan puts it.
        assert_eq!(queue_level("plus", &tiers(&ladder[1..]), true), 1);
        assert_eq!(queue_level("free", &tiers(&ladder[2..]), false), 2);
        assert_eq!(queue_level("anonymous", &tiers(&ladder[3..]), false), 3);
        // A custom tier between Plus and Free is paid; an unknown one is last.
        assert_eq!(
            queue_level("team", &tiers(&["team", "free", "anonymous"]), false),
            1
        );
        assert_eq!(queue_level("gone", &[], false), 3);
    }
    use serde_json::json;

    #[test]
    fn defaults_bounds_and_derived_caps() {
        let limits = RunLimits::from_policy(&json!({})).unwrap();
        assert_eq!(limits, RunLimits::default());
        assert_eq!(RunLimits::agent_cap(10), Some(5));
        assert_eq!(RunLimits::agent_cap(3), Some(2));
        assert_eq!(RunLimits::agent_cap(0), None);
        assert_eq!(limits.ordinary_ceiling(10), Some(9));
        assert_eq!(limits.ordinary_ceiling(1), Some(1));
        assert_eq!(limits.ordinary_ceiling(0), None);
        let set = RunLimits::from_policy(&json!({"run_limits":{"reserved_admin_runs":2,
            "max_active_runs_per_agent":3,"agent_daily_turns":100}}))
        .unwrap();
        // The retired per-agent caps still parse from an unsaved live file but set nothing.
        assert_eq!(
            serde_json::to_value(set)
                .unwrap()
                .get("max_active_runs_per_agent"),
            None
        );
        assert_eq!(set.ordinary_ceiling(10), Some(8));
        for bad in [
            json!({"run_limits":[]}),
            json!({"run_limits":{"reserved_admin_runs":65}}),
            json!({"run_limits":{"agent_daily_cost_usd":1}}),
            json!({"run_limits":{"unknown":1}}),
            json!({"run_limits":{"command_cpu_seconds_per_run":0}}),
            json!({"run_limits":{"concurrent_commands_per_user":257}}),
        ] {
            assert!(RunLimits::from_policy(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn tier_run_values_above_the_server_limit_are_refused_except_administrators() {
        let policy = |plus: u64, owner: u64| {
            json!({"tiers":{"administrator":{"max_active_runs":200},
                "plus":{"max_active_runs":plus,"owner_limits":{"runs_at_once":owner,
                "agent_users_at_once":3}},"free":{"max_active_runs":2}}})
        };
        check_ceiling(&policy(10, 9), 10).unwrap();
        check_ceiling(&policy(25, 25), 0).unwrap();
        let refused = check_ceiling(&policy(25, 9), 10).unwrap_err().to_string();
        assert!(
            refused.contains("Tier plus: max_active_runs 25"),
            "{refused}"
        );
        assert!(check_ceiling(&policy(9, 11), 10).is_err());
        // Free's cap keeps the paid reserve back from the ordinary ceiling, at least 1.
        let mut limits = RunLimits::default();
        assert_eq!(limits.free_cap(10), None);
        limits.plus_reserved_runs = 3;
        assert_eq!(limits.free_cap(10), Some(6));
        limits.plus_reserved_runs = 20;
        assert_eq!(limits.free_cap(10), Some(1));
        assert_eq!(limits.free_cap(0), None);
        assert!(RunLimits::from_policy(&json!({"run_limits":{"plus_reserved_runs":65}})).is_err());
    }

    #[test]
    fn values_above_the_server_limit_are_lowered_to_it_and_nothing_else_changes() {
        let policy = json!({"revision":7,"tiers":{"administrator":{"max_active_runs":200},
            "plus":{"max_active_runs":9,"daily_turns":300,
                "owner_limits":{"runs_at_once":9,"agent_users_at_once":3,"run_steps":500}},
            "free":{"max_active_runs":2,"owner_limits":{"run_steps":100}}}});
        let mut lowered = policy.clone();
        let above = lower_to_ceiling(&mut lowered, 4);
        let names: Vec<_> = above
            .iter()
            .map(|found| (found.tier.as_str(), found.name.as_str(), found.value))
            .collect();
        assert_eq!(
            names,
            [
                ("plus", "max_active_runs", 9),
                ("plus", "owner_limits.runs_at_once", 9)
            ]
        );
        let mut expected = policy.clone();
        expected["tiers"]["plus"]["max_active_runs"] = json!(4);
        expected["tiers"]["plus"]["owner_limits"]["runs_at_once"] = json!(4);
        assert_eq!(lowered, expected);
        check_ceiling(&lowered, 4).unwrap();
        // A limit at or above every value, or none, changes nothing.
        for ceiling in [0, 9, 64] {
            let mut same = policy.clone();
            assert_eq!(lower_to_ceiling(&mut same, ceiling), []);
            assert_eq!(same, policy);
        }
    }

    #[test]
    fn a_save_keeps_the_values_above_the_limit_that_it_did_not_change() {
        let policy = |runs: u64, owner: u64| {
            json!({"tiers":{"plus":{"max_active_runs":runs,
                "owner_limits":{"runs_at_once":owner}},"free":{"max_active_runs":2}}})
        };
        let file = policy(9, 8);
        let above = |name: &str, value| Above {
            tier: "plus".into(),
            name: name.into(),
            value,
        };
        // Both as lowered: the file's own come back.
        let mut saved = policy(4, 4);
        assert_eq!(keep_above_ceiling(&mut saved, &file, 4, None), []);
        assert_eq!(saved, file);
        // A changed value is written and reported; the other stays.
        let mut saved = policy(3, 4);
        let replaced = keep_above_ceiling(&mut saved, &file, 4, None);
        assert_eq!(replaced, [(above("max_active_runs", 9), json!(3))]);
        assert_eq!(saved, policy(3, 8));
        // The level's own save is written as given, so an administrator can lower it for good.
        let mut saved = policy(4, 4);
        let replaced = keep_above_ceiling(&mut saved, &file, 4, Some("plus"));
        assert_eq!(
            replaced,
            [
                (above("max_active_runs", 9), json!(4)),
                (above("owner_limits.runs_at_once", 8), json!(4))
            ]
        );
        assert_eq!(saved, policy(4, 4));
        // So is a limit it takes away.
        let mut saved = json!({"tiers":{"plus":{"max_active_runs":4,"owner_limits":{}}}});
        let replaced = keep_above_ceiling(&mut saved, &file, 4, Some("plus"));
        assert_eq!(
            replaced[1],
            (above("owner_limits.runs_at_once", 8), Value::Null)
        );
        // Nothing is above the limit, there is none, or the level is gone.
        for ceiling in [0, 9] {
            let mut saved = policy(4, 4);
            assert_eq!(keep_above_ceiling(&mut saved, &file, ceiling, None), []);
            assert_eq!(saved, policy(4, 4));
        }
        let mut saved = json!({"tiers":{}});
        assert_eq!(keep_above_ceiling(&mut saved, &file, 4, None), []);
        assert_eq!(saved, json!({"tiers":{}}));
    }

    #[test]
    fn daily_limits_refuse_at_the_limit_and_allow_below_it() {
        assert!(daily_refusal(300, Some(300), "your account level")
            .unwrap()
            .contains("300 model turns a day"));
        assert!(daily_refusal(300, Some(301), "this agent").is_none());
        assert!(daily_refusal(u64::MAX, None, "x").is_none());
        assert_eq!(lower(Some(3), Some(2)), Some(2));
        assert_eq!(lower(None, Some(2)), Some(2));
        assert_eq!(lower::<u32>(None, None), None);
    }
}
