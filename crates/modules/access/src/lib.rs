//! Phase 3 access decisions. Visibility and availability never grant permission.
pub mod configuration;
pub mod identity;

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use webagent_accounts::AccountStatus;

/// A refusal whose fixed reason is safe to show the agent: it names a setting, never a
/// destination, identity or authority detail. Other preflight errors stay masked.
#[derive(Debug)]
pub struct PublicRefusal(pub &'static str);

impl std::fmt::Display for PublicRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for PublicRefusal {}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Guest,
    User,
    Administrator,
}

/// The app tier that administers the installation and alone may use Administrator tools.
pub const ADMINISTRATOR_TIER: &str = "administrator";
/// The signed-in tier new accounts start on; paid tiers sit between it and administrator.
pub const FREE_TIER: &str = "free";
/// The tier of visitors who are not signed in; never assigned to a real account.
pub const ANONYMOUS_TIER: &str = "anonymous";

impl Role {
    /// An account's role follows from its tier; it is never set on its own.
    #[must_use]
    pub fn for_tier(tier_id: &str) -> Self {
        match tier_id {
            ADMINISTRATOR_TIER => Self::Administrator,
            ANONYMOUS_TIER => Self::Guest,
            _ => Self::User,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Relationship {
    Revoked,
    Owner,
    Member,
    Caller,
}

/// Stored and shown as `allow`, `require_approval` and `off`; the older `auto`, `ask` and
/// `deny` are still read so records saved before the renames keep their meaning. `Off`
/// means the agent never has the tool. A tool an owner has switched off but configured
/// keeps its permission and is off through its availability (`tool_modes`) instead.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Permission {
    #[serde(rename = "off", alias = "deny")]
    Off,
    #[serde(rename = "require_approval", alias = "ask")]
    Ask,
    #[serde(rename = "allow", alias = "auto")]
    Auto,
}

/// The built-in Base ability: its tools are compiled in and need no capability-level
/// ability grant; their coded role defaults and any saved tool permission decide.
pub const BUILT_IN_ABILITY: &str = "base";

impl Permission {
    pub fn from_policy(value: &str) -> Result<Self> {
        match value {
            "off" | "deny" => Ok(Self::Off),
            "require_approval" | "ask" => Ok(Self::Ask),
            "allow" | "auto" => Ok(Self::Auto),
            _ => bail!("Invalid permission"),
        }
    }
    pub fn meet(self, other: Self) -> Self {
        use Permission::*;
        match (self, other) {
            (Off, _) | (_, Off) => Off,
            (Ask, _) | (_, Ask) => Ask,
            _ => Auto,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
/// A tier's limits on account-owned (bring-your-own) models; the app catalog is open to every tier.
pub struct ModelPolicy {
    pub allow_byo: bool,
    pub max_byo_entries: u32,
}
/// Whether an ability works on an agent whose owner holds these tiers for a caller on a tier
/// (id, owner tiers, caller tier), from the ability manifests' `owner_tier`. The owner tiers
/// are `account_ladder::inherited`: the owner's own tier first, then every tier below it.
pub type AbilityTiers = fn(&str, &[String], &str) -> bool;
/// Whether a tool's own `owner_tier` admits an owner holding these tiers (name, owner tiers as
/// above); a tool without one inherits its abilities' lists.
pub type ToolTiers = fn(&str, &[String]) -> bool;
/// Whether an ability is in the Administrator group (id).
pub type AdministratorAbility = fn(&str) -> bool;
static ABILITY_TIERS: std::sync::OnceLock<AbilityTiers> = std::sync::OnceLock::new();
static TOOL_TIERS: std::sync::OnceLock<ToolTiers> = std::sync::OnceLock::new();
static ADMINISTRATOR_ABILITY: std::sync::OnceLock<AdministratorAbility> =
    std::sync::OnceLock::new();
/// The app installs these from the ability catalog, once per process.
pub fn install_tier_access(
    ability: AbilityTiers,
    tool: ToolTiers,
    administrator: AdministratorAbility,
) {
    let _ = ABILITY_TIERS.set(ability);
    let _ = TOOL_TIERS.set(tool);
    let _ = ADMINISTRATOR_ABILITY.set(administrator);
}
/// Whether an ability's `role_access` admits a capability level (id, level rungs).
pub type AbilityRoles = fn(&str, &[String]) -> bool;
/// A tool's own `role_access` for a level (name, rungs); `None` defers to its abilities.
pub type ToolRoles = fn(&str, &[String]) -> Option<bool>;
static ABILITY_ROLES: std::sync::OnceLock<AbilityRoles> = std::sync::OnceLock::new();
static TOOL_ROLES: std::sync::OnceLock<ToolRoles> = std::sync::OnceLock::new();
/// The app installs these from the ability catalog, once per process.
pub fn install_role_access(ability: AbilityRoles, tool: ToolRoles) {
    let _ = ABILITY_ROLES.set(ability);
    let _ = TOOL_ROLES.set(tool);
}
/// Whether an ability's or a tool's `agent_access` admits an agent (name, whether the caller
/// owns the agent, whether it is the app's own agent).
pub type AgentAccess = fn(&str, bool, bool) -> bool;
static ABILITY_AGENTS: std::sync::OnceLock<AgentAccess> = std::sync::OnceLock::new();
static TOOL_AGENTS: std::sync::OnceLock<AgentAccess> = std::sync::OnceLock::new();
/// The app installs these from the ability catalog, once per process.
pub fn install_agent_access(ability: AgentAccess, tool: AgentAccess) {
    let _ = ABILITY_AGENTS.set(ability);
    let _ = TOOL_AGENTS.set(tool);
}
/// Without installed manifests no agent limit applies; tiers still fail closed.
#[must_use]
pub fn ability_agent_allowed(id: &str, own: bool, app: bool) -> bool {
    ABILITY_AGENTS
        .get()
        .is_none_or(|allowed| allowed(id, own, app))
}
#[must_use]
pub fn tool_agent_allowed(name: &str, own: bool, app: bool) -> bool {
    TOOL_AGENTS
        .get()
        .is_none_or(|allowed| allowed(name, own, app))
}
/// Whether a tool changes anything (name): its definition's effect is `write`, or it is critical.
pub type ToolChanges = fn(&str) -> bool;
static TOOL_CHANGES: std::sync::OnceLock<ToolChanges> = std::sync::OnceLock::new();
/// The app installs this from the tool definitions, once per process.
pub fn install_tool_changes(changes: ToolChanges) {
    let _ = TOOL_CHANGES.set(changes);
}
/// Fails closed: without installed definitions every tool counts as changing something.
#[must_use]
pub fn tool_changes(name: &str) -> bool {
    TOOL_CHANGES.get().is_none_or(|changes| changes(name))
}
/// Without installed manifests no role limit applies; tiers still fail closed.
#[must_use]
pub fn ability_role_allowed(id: &str, rungs: &[String]) -> bool {
    ABILITY_ROLES.get().is_none_or(|allowed| allowed(id, rungs))
}
#[must_use]
pub fn tool_role_allowed(name: &str, rungs: &[String]) -> Option<bool> {
    TOOL_ROLES.get().and_then(|allowed| allowed(name, rungs))
}
/// Administrator abilities stay hidden from everyone else rather than shown as blocked.
/// Fails closed: without installed manifests every ability counts as one.
#[must_use]
pub fn administrator_ability(id: &str) -> bool {
    ADMINISTRATOR_ABILITY
        .get()
        .is_none_or(|administrator| administrator(id))
}
/// Fails closed: no installed manifests grant no ability. `owner_tiers` as in [`AbilityTiers`].
#[must_use]
pub fn ability_tier_allowed(id: &str, owner_tiers: &[String], caller_tier: &str) -> bool {
    ABILITY_TIERS
        .get()
        .is_some_and(|allowed| allowed(id, owner_tiers, caller_tier))
}
/// Narrowing only: without installed manifests a tool adds no limit of its own.
#[must_use]
pub fn tool_tier_allowed(name: &str, owner_tiers: &[String]) -> bool {
    TOOL_TIERS
        .get()
        .is_none_or(|allowed| allowed(name, owner_tiers))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tier {
    pub id: String,
    pub revision: u64,
    #[serde(default)]
    pub model_policy: Option<ModelPolicy>,
    pub max_sessions: u32,
    pub max_active_runs: u32,
    /// Model turns one account at this level may use per day (UTC); absent means no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_turns: Option<u32>,
    /// What an owner on this tier may serve with their agents (absent values: no limit).
    #[serde(default, skip_serializing_if = "OwnerLimits::unlimited")]
    pub owner_limits: OwnerLimits,
}

/// Limits an agent owner's tier sets: on each agent they own, how many people it serves and
/// whether signed-out visitors may use it (the owner may lower those numbers on each agent,
/// `MemberAccess`); and shared across all their agents, their runs at once, command processor
/// time per day and automations, and whether their agents may have website widgets (agents
/// owned: `storage.tiers.*.max_published_agents`; storage:
/// `storage.tiers.*.user_storage_mb`). Absent means no limit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerLimits {
    /// People (members and visitors) with a message on one agent in the last 30 days.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_users: Option<u32>,
    /// People with a run going on one agent at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_users_at_once: Option<u32>,
    /// Whether signed-out visitors may chat with the owner's agents without a widget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_visitors: Option<bool>,
    /// Runs going at once on all the owner's agents together (non-administrator requesters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs_at_once: Option<u32>,
    /// Command processor seconds per UTC day on all the owner's agents together (C5's
    /// command budget ledger).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compute_seconds_per_day: Option<u32>,
    /// Automations (scheduled tasks and event triggers) one account may keep alive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automations: Option<u32>,
    /// Whether owners at this level may run catalog models (any model they did not connect
    /// themselves) by default: the last of the rules in `billing_link::owner_catalog`. Absent
    /// means allowed. Own models are never affected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_models: Option<bool>,
    /// Whether the owner's agents may move a chat up to Auto-plus (docs/auto-plus.md). Absent
    /// means not included; administrator owners are always included
    /// ([`crate::LiveAccess::owner_auto_plus`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_plus: Option<bool>,
    /// Whether the owner's agents may have website chat widgets (`widget_trial`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widgets: Option<widget_trial::Widgets>,
    /// Days a widget trial lasts from the owner's first widget (needed when `widgets` is trial).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widget_trial_days: Option<u32>,
    /// Days before a widget trial ends that the owner gets a notice (absent: no early notice).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widget_trial_notice_days: Option<u32>,
    /// The most messages one visitor (widget guests included) may send one of the owner's
    /// agents in 24 hours; an operator's lower level limit wins (absent: no ceiling).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visitor_daily_turns: Option<u32>,
    /// The same ceiling for members and custom levels (operators are never limited).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_daily_turns: Option<u32>,
    /// New guests (signed-out visitors, widget guests included) one of the owner's agents
    /// admits per day; the owner may set a lower number per agent (absent: no ceiling).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_guests_per_agent_per_day: Option<u32>,
    /// Days a guest's chats on the owner's agents are kept after last use (absent: the app's
    /// `request_limits.default_guest_retention_days`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guest_retention_days: Option<u32>,
    /// Model steps one run on the owner's agents may take before it pauses (absent: no plan
    /// limit); the agent's own level limit still applies, the stricter wins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_steps: Option<u32>,
    /// Seconds one run on the owner's agents may work before it pauses (absent: no plan limit);
    /// time waiting for a person does not count and continuing starts a new budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_seconds: Option<u32>,
}
impl OwnerLimits {
    /// The lowest value of every limit (zero, or 1 where the valid range starts at 1), for a
    /// refused access (#432; `LiveAccess::owner_totals`).
    #[must_use]
    pub fn refused() -> Self {
        Self {
            agent_users: Some(0),
            agent_users_at_once: Some(0),
            public_visitors: Some(false),
            runs_at_once: Some(0),
            compute_seconds_per_day: Some(0),
            automations: Some(0),
            catalog_models: Some(false),
            auto_plus: Some(false),
            widgets: Some(widget_trial::Widgets::No),
            widget_trial_days: Some(0),
            widget_trial_notice_days: Some(0),
            visitor_daily_turns: Some(0),
            member_daily_turns: Some(0),
            new_guests_per_agent_per_day: Some(0),
            guest_retention_days: Some(0),
            run_steps: Some(1),
            run_seconds: Some(1),
        }
    }
    pub fn unlimited(&self) -> bool {
        *self == Self::default()
    }
    fn valid(&self) -> bool {
        self.agent_users.is_none_or(|n| n <= 1_000_000)
            && self.agent_users_at_once.is_none_or(|n| n <= 200)
            && self.runs_at_once.is_none_or(|n| n <= 200)
            && self.compute_seconds_per_day.is_none_or(|n| n <= 8_640_000)
            && self.automations.is_none_or(|n| n <= 200)
            && self
                .widget_trial_days
                .is_none_or(|n| (1..=365).contains(&n))
            && self.widget_trial_notice_days.is_none_or(|n| n <= 60)
            && self
                .visitor_daily_turns
                .is_none_or(|n| (1..=1_000_000).contains(&n))
            && self
                .member_daily_turns
                .is_none_or(|n| (1..=1_000_000).contains(&n))
            && self
                .new_guests_per_agent_per_day
                .is_none_or(|n| n <= 1_000_000)
            && self
                .guest_retention_days
                .is_none_or(|n| (1..=3650).contains(&n))
            && self.run_steps.is_none_or(|n| (1..=100_000).contains(&n))
            && self.run_seconds.is_none_or(|n| (1..=604_800).contains(&n))
            && (self.widgets != Some(widget_trial::Widgets::Trial)
                || self.widget_trial_days.is_some())
    }
    pub fn allows_public_visitors(&self) -> bool {
        self.public_visitors != Some(false)
    }
    /// Whether this tier includes widgets (absent: yes).
    pub fn widgets(&self) -> widget_trial::Widgets {
        self.widgets.unwrap_or(widget_trial::Widgets::Yes)
    }
    /// These limits, each capped by `upper`'s (a tier ranked above).
    pub fn within(self, upper: &Self) -> Self {
        Self {
            agent_users: run_limits::lower(self.agent_users, upper.agent_users),
            agent_users_at_once: run_limits::lower(
                self.agent_users_at_once,
                upper.agent_users_at_once,
            ),
            public_visitors: match (
                self.allows_public_visitors(),
                upper.allows_public_visitors(),
            ) {
                (true, true) => self.public_visitors,
                _ => Some(false),
            },
            runs_at_once: run_limits::lower(self.runs_at_once, upper.runs_at_once),
            compute_seconds_per_day: run_limits::lower(
                self.compute_seconds_per_day,
                upper.compute_seconds_per_day,
            ),
            automations: run_limits::lower(self.automations, upper.automations),
            // A default, not a ceiling: each tier keeps its own.
            catalog_models: self.catalog_models,
            // Each tier keeps its own, except that a tier above which excludes Auto-plus
            // excludes it for every tier below.
            auto_plus: match upper.auto_plus {
                Some(false) => Some(false),
                _ => self.auto_plus,
            },
            widgets: match (self.widgets, upper.widgets) {
                (None, None) => None,
                _ => Some(self.widgets().min(upper.widgets())),
            },
            widget_trial_days: run_limits::lower(self.widget_trial_days, upper.widget_trial_days),
            widget_trial_notice_days: self
                .widget_trial_notice_days
                .or(upper.widget_trial_notice_days),
            visitor_daily_turns: run_limits::lower(
                self.visitor_daily_turns,
                upper.visitor_daily_turns,
            ),
            member_daily_turns: run_limits::lower(
                self.member_daily_turns,
                upper.member_daily_turns,
            ),
            new_guests_per_agent_per_day: run_limits::lower(
                self.new_guests_per_agent_per_day,
                upper.new_guests_per_agent_per_day,
            ),
            guest_retention_days: run_limits::lower(
                self.guest_retention_days,
                upper.guest_retention_days,
            ),
            run_steps: run_limits::lower(self.run_steps, upper.run_steps),
            run_seconds: run_limits::lower(self.run_seconds, upper.run_seconds),
        }
    }
}

impl Tier {
    pub fn validate(&self) -> Result<()> {
        if let Some(policy) = &self.model_policy {
            if policy.max_byo_entries > 256 {
                bail!("Invalid model policy");
            }
        }
        if !valid_id(&self.id)
            || self.revision == 0
            || self.max_sessions > 10_000
            || self.max_active_runs > 200
            || self
                .daily_turns
                .is_some_and(|turns| turns == 0 || turns > 1_000_000)
            || !self.owner_limits.valid()
        {
            bail!("Invalid entitlement tier");
        }
        Ok(())
    }
    /// Whether an owner on this tier may run models through connections they added themselves
    /// (no limit on which; the number of entries keeps `max_byo_entries`' hard cap).
    pub fn allows_own_models(&self) -> bool {
        self.model_policy
            .as_ref()
            .is_none_or(|policy| policy.allow_byo)
    }
    /// Downgrades must permit removals/revocations, never new over-quota entries.
    pub fn allows_byo_growth(&self, previous: usize, next: usize) -> bool {
        if next <= previous {
            return true;
        }
        self.model_policy
            .as_ref()
            .is_none_or(|policy| policy.allow_byo && next <= policy.max_byo_entries as usize)
    }
}
pub fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
pub fn valid_agent_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

#[derive(Clone, Debug)]
pub struct Principal {
    pub user_id: String,
    pub status: AccountStatus,
    pub role: Role,
    pub tier_id: String,
    pub access_revision: u64,
    /// A test account (Diagnostics `test_login`), from its record's flag.
    pub test_account: bool,
}
impl Principal {
    /// Absent fields are allowed only for the original administrator record.
    pub fn from_account(account: &Value) -> Result<Self> {
        let user_id = account["user_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Account has no stable identity"))?;
        if !valid_id(user_id) {
            bail!("Invalid account identity");
        }
        let legacy_admin = user_id == "admin";
        let status = webagent_accounts::account_status(account)?;
        let tier_id = match account["tier_id"].as_str() {
            Some(value) if valid_id(value) => value.to_owned(),
            None if legacy_admin => ADMINISTRATOR_TIER.into(),
            _ => bail!("Account has no valid tier"),
        };
        let role = Role::for_tier(&tier_id);
        let access_revision = match account["access_revision"].as_u64() {
            Some(value) if value > 0 => value,
            None if legacy_admin => 1,
            _ => bail!("Account has no access revision"),
        };
        Ok(Self {
            user_id: user_id.into(),
            status,
            role,
            tier_id,
            access_revision,
            test_account: webagent_accounts::is_test_account(account),
        })
    }
    pub fn active(&self) -> bool {
        self.status == AccountStatus::Active
    }
    pub fn administrator(&self) -> bool {
        self.active() && self.role == Role::Administrator
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ToolFactors {
    pub tier: Permission,
    pub agent: Permission,
    pub ability: Permission,
    pub account_active: bool,
    pub relationship: bool,
    pub agent_enabled: bool,
    pub available: bool,
    pub visible: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Allowed,
    ApprovalRequired,
    TierDenied,
    AgentDenied,
    AbilityDenied,
    AccountInactive,
    CallerDenied,
    AgentDisabled,
    CapabilityDenied,
    Unavailable,
    Hidden,
    /// The tool's or ability's `role_access` excludes the caller's level: hidden.
    RoleDenied,
    /// The chat is somebody else's and people who joined it do not have the tool: hidden.
    NotInThisChat,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct ToolDecision {
    pub permission: Permission,
    pub reason: Reason,
}
impl ToolFactors {
    pub fn resolve(self) -> ToolDecision {
        use Permission::*;
        let denial = if self.tier == Off {
            Some(Reason::TierDenied)
        } else if self.agent == Off {
            Some(Reason::AgentDenied)
        } else if self.ability == Off {
            Some(Reason::AbilityDenied)
        } else if !self.account_active {
            Some(Reason::AccountInactive)
        } else if !self.relationship {
            Some(Reason::CallerDenied)
        } else if !self.agent_enabled {
            Some(Reason::AgentDisabled)
        } else if !self.available {
            Some(Reason::Unavailable)
        } else if !self.visible {
            Some(Reason::Hidden)
        } else {
            None
        };
        if let Some(reason) = denial {
            return ToolDecision {
                permission: Off,
                reason,
            };
        }
        let permission = self.tier.meet(self.agent).meet(self.ability);
        ToolDecision {
            permission,
            reason: if permission == Ask {
                Reason::ApprovalRequired
            } else {
                Reason::Allowed
            },
        }
    }
}
impl ToolDecision {
    /// Whether the agent is shown the tool: only when it may run. A tool the owner's tier
    /// blocks is hidden like any other Off tool; dispatch still refuses it as Off.
    #[must_use]
    pub fn offered(&self) -> bool {
        self.permission != Permission::Off
    }
    /// Auto waives a human tool checkpoint after every independent denial has
    /// been resolved. Ask, Plan and custom modes keep it, except in a session the server
    /// marked `unattended` when it made it (a hidden Chat designer session): nobody can
    /// answer there, so its mode only chooses instructions and model. A chat other people take
    /// part in (`shared`, set with the mode) never waives.
    pub fn for_execution_mode(self, mode: &Value) -> Self {
        let waived = mode["shared"] != true
            && (mode["execution_mode"] == "auto" || mode["unattended"] == true);
        if waived && self.permission == Permission::Ask {
            Self {
                permission: Permission::Auto,
                reason: Reason::Allowed,
            }
        } else {
            self
        }
    }
}

impl ToolDecision {
    /// The Main Chat's scheduling-approval setting, injected into its session mode as
    /// `schedule_approval`, overrides the mode for its scheduling tools only: "each" always
    /// asks, "recurring" asks for cron schedules, "free" never asks. Denials still win, and in a
    /// chat other people take part in the setting may ask but never waives.
    #[must_use]
    pub fn for_schedule_approval(self, mode: &Value, name: &str, args: &Value) -> Self {
        let policy = mode["schedule_approval"].as_str().unwrap_or("tool");
        if self.permission == Permission::Off
            || !matches!(name, "schedule_task" | "remind_me" | "update_automation")
        {
            return self;
        }
        let ask = match policy {
            "each" => true,
            "recurring" => args["trigger"]["kind"] == "cron",
            "free" => false,
            _ => return self,
        };
        if ask {
            Self {
                permission: Permission::Ask,
                reason: Reason::ApprovalRequired,
            }
        } else if mode["shared"] == true {
            self
        } else {
            Self {
                permission: Permission::Auto,
                reason: Reason::Allowed,
            }
        }
    }
}

#[cfg(test)]
mod schedule_approval_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn main_chat_schedule_approval_overrides_the_mode_for_scheduling_only() {
        let auto = ToolDecision {
            permission: Permission::Auto,
            reason: Reason::Allowed,
        };
        let ask = ToolDecision {
            permission: Permission::Ask,
            reason: Reason::ApprovalRequired,
        };
        let cron = json!({"trigger":{"kind":"cron"}});
        let once = json!({"trigger":{"kind":"once"}});
        // With other people in the chat neither the mode nor this setting waives a question.
        for policy in ["free", "recurring"] {
            let shared = json!({"execution_mode":"auto","schedule_approval":policy,"shared":true,
                "unattended":true});
            assert_eq!(ask.for_execution_mode(&shared), ask);
            assert_eq!(
                ask.for_schedule_approval(&shared, "schedule_task", &once),
                ask
            );
        }
        let shared_each = json!({"schedule_approval":"each","shared":true});
        assert_eq!(
            auto.for_schedule_approval(&shared_each, "schedule_task", &once),
            ask
        );
        let mode = |p: &str| json!({"schedule_approval":p});
        assert_eq!(
            auto.for_schedule_approval(&mode("each"), "schedule_task", &once),
            ask
        );
        assert_eq!(
            auto.for_schedule_approval(&mode("recurring"), "schedule_task", &cron),
            ask
        );
        assert_eq!(
            ask.for_schedule_approval(&mode("recurring"), "remind_me", &once),
            auto
        );
        assert_eq!(
            ask.for_schedule_approval(&mode("free"), "update_automation", &cron),
            auto
        );
        assert_eq!(
            ask.for_schedule_approval(&mode("tool"), "schedule_task", &cron),
            ask
        );
        assert_eq!(
            ask.for_schedule_approval(&json!({}), "schedule_task", &cron),
            ask
        );
        assert_eq!(
            ask.for_schedule_approval(&mode("free"), "web_search", &cron),
            ask
        );
        let denied = ToolDecision {
            permission: Permission::Off,
            reason: Reason::Allowed,
        };
        assert_eq!(
            denied.for_schedule_approval(&mode("free"), "schedule_task", &cron),
            denied
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn legacy_admin_is_active_but_new_accounts_need_explicit_access_fields() {
        let admin = Principal::from_account(&json!({"user_id":"admin"})).unwrap();
        assert!(admin.administrator());
        assert_eq!(admin.tier_id, "administrator");
        assert!(Principal::from_account(&json!({"user_id":"second"})).is_err());
        let suspended = Principal::from_account(&json!({"user_id":"second",
            "status":"suspended","role":"administrator","tier_id":"administrator",
            "access_revision":2}))
        .unwrap();
        assert!(!suspended.administrator());
    }
    #[test]
    fn strictest_permission_and_independent_denials_win() {
        let base = ToolFactors {
            tier: Permission::Auto,
            agent: Permission::Auto,
            ability: Permission::Auto,
            account_active: true,
            relationship: true,
            agent_enabled: true,
            available: true,
            visible: true,
        };
        assert_eq!(base.resolve().permission, Permission::Auto);
        assert_eq!(
            ToolFactors {
                tier: Permission::Ask,
                ..base
            }
            .resolve()
            .reason,
            Reason::ApprovalRequired
        );
        assert_eq!(
            ToolFactors {
                tier: Permission::Off,
                ..base
            }
            .resolve()
            .reason,
            Reason::TierDenied
        );
        // Tier-blocked tools are hidden, not offered with a tier error.
        assert!(!ToolFactors {
            tier: Permission::Off,
            ..base
        }
        .resolve()
        .offered());
        assert_eq!(
            ToolFactors {
                ability: Permission::Off,
                ..base
            }
            .resolve()
            .reason,
            Reason::AbilityDenied
        );
        assert_eq!(
            ToolFactors {
                ability: Permission::Ask,
                ..base
            }
            .resolve()
            .reason,
            Reason::ApprovalRequired
        );
        assert_eq!(
            ToolFactors {
                account_active: false,
                ..base
            }
            .resolve()
            .reason,
            Reason::AccountInactive
        );
        assert_eq!(
            ToolFactors {
                relationship: false,
                ..base
            }
            .resolve()
            .reason,
            Reason::CallerDenied
        );
        assert_eq!(
            ToolFactors {
                available: false,
                ..base
            }
            .resolve()
            .reason,
            Reason::Unavailable
        );
        assert_eq!(
            ToolFactors {
                visible: false,
                ..base
            }
            .resolve()
            .reason,
            Reason::Hidden
        );
    }
    #[test]
    fn off_permission_is_saved_as_off_and_reads_the_older_deny() {
        assert_eq!(serde_json::to_value(Permission::Off).unwrap(), json!("off"));
        for saved in ["off", "deny"] {
            assert_eq!(
                serde_json::from_value::<Permission>(json!(saved)).unwrap(),
                Permission::Off
            );
            assert_eq!(Permission::from_policy(saved).unwrap(), Permission::Off);
        }
    }
    #[test]
    fn auto_mode_skips_only_approval_and_keeps_denials() {
        let ask = ToolDecision {
            permission: Permission::Ask,
            reason: Reason::ApprovalRequired,
        };
        let denied = ToolDecision {
            permission: Permission::Off,
            reason: Reason::TierDenied,
        };
        let auto = json!({"execution_mode":"auto"});
        assert_eq!(ask.for_execution_mode(&auto).permission, Permission::Auto);
        assert_eq!(ask.for_execution_mode(&auto).reason, Reason::Allowed);
        assert_eq!(denied.for_execution_mode(&auto), denied);
        assert!(!denied.offered());
        assert_eq!(
            ask.for_execution_mode(&json!({"execution_mode":"ask"})),
            ask
        );
        assert_eq!(
            ask.for_execution_mode(&json!({"execution_mode":"plan"})),
            ask
        );
        assert_eq!(ask.for_execution_mode(&json!({})), ask);
        // A session nobody can answer in: any mode, and a denial still wins.
        let unattended = json!({"execution_mode":"picture","unattended":true});
        assert_eq!(
            ask.for_execution_mode(&unattended).permission,
            Permission::Auto
        );
        assert_eq!(denied.for_execution_mode(&unattended), denied);
        assert_eq!(
            ask.for_execution_mode(&json!({"execution_mode":"picture","unattended":"yes"})),
            ask
        );
    }
    #[test]
    fn byo_downgrade_blocks_use_and_growth_but_allows_reduction() {
        let mut tier = Tier {
            id: "free".into(),
            revision: 1,
            model_policy: None,
            max_sessions: 10,
            max_active_runs: 2,
            daily_turns: None,
            owner_limits: Default::default(),
        };
        assert!(tier.allows_own_models());
        assert!(tier.allows_byo_growth(0, 1));
        tier.model_policy = Some(ModelPolicy {
            allow_byo: false,
            max_byo_entries: 0,
        });
        assert!(!tier.allows_own_models());
        assert!(!tier.allows_byo_growth(0, 1));
        assert!(tier.allows_byo_growth(3, 3));
        assert!(tier.allows_byo_growth(3, 2));
        let policy = tier.model_policy.as_mut().unwrap();
        policy.allow_byo = true;
        policy.max_byo_entries = 2;
        assert!(tier.allows_byo_growth(1, 2));
        assert!(!tier.allows_byo_growth(2, 3));
        assert!(!tier.allows_byo_growth(3, 4));
    }
    #[test]
    fn tier_is_explicit_and_bounded() {
        let mut tier = Tier {
            id: "free".into(),
            revision: 1,
            model_policy: None,
            max_sessions: 10,
            max_active_runs: 2,
            daily_turns: None,
            owner_limits: Default::default(),
        };
        tier.validate().unwrap();
        // Tiers no longer list models: every tier may use every catalog model.
        let mut listed = serde_json::to_value(&tier).unwrap();
        listed["allowed_models"] = json!(["gpt-6-luna"]);
        assert!(serde_json::from_value::<Tier>(listed).is_err());
        tier.max_active_runs = 201;
        assert!(tier.validate().is_err());
        tier.max_active_runs = 2;
        tier.daily_turns = Some(0);
        assert!(tier.validate().is_err());
        tier.daily_turns = Some(300);
        tier.validate().unwrap();
        // The open app holds no money limits (plus tier spec 8.1): a dollar field is refused.
        let mut value = serde_json::to_value(&tier).unwrap();
        value["daily_cost_usd"] = json!(1.0);
        assert!(serde_json::from_value::<Tier>(value).is_err());
    }
    #[test]
    fn guest_limits_are_bounded_and_capped_by_the_tier_above() {
        let limits = |guests, days| OwnerLimits {
            new_guests_per_agent_per_day: guests,
            guest_retention_days: days,
            ..Default::default()
        };
        let tier = |owner_limits| Tier {
            id: "free".into(),
            revision: 1,
            model_policy: None,
            max_sessions: 10,
            max_active_runs: 2,
            daily_turns: None,
            owner_limits,
        };
        tier(limits(Some(10), Some(30))).validate().unwrap();
        tier(limits(Some(0), Some(3650))).validate().unwrap();
        tier(limits(Some(1_000_000), Some(1))).validate().unwrap();
        assert!(tier(limits(Some(1_000_001), None)).validate().is_err());
        assert!(tier(limits(None, Some(0))).validate().is_err());
        assert!(tier(limits(None, Some(3651))).validate().is_err());
        // The lower value of a tier and the one above it applies; absent means no ceiling.
        let plus = limits(Some(200), Some(365));
        let free = limits(Some(10), Some(30));
        assert_eq!(free.within(&plus), free);
        let wide = limits(Some(500), Some(400)).within(&plus);
        assert_eq!(wide, plus);
        assert_eq!(OwnerLimits::default().within(&plus), plus);
        assert_eq!(free.within(&OwnerLimits::default()), free);
        // Both fields read from policy JSON and stay out of a tier that does not set them.
        let read: OwnerLimits = serde_json::from_value(
            json!({"new_guests_per_agent_per_day":10,"guest_retention_days":30}),
        )
        .unwrap();
        assert_eq!(read, free);
        assert!(
            serde_json::to_value(OwnerLimits::default()).unwrap()["guest_retention_days"].is_null()
        );
    }
    #[test]
    fn auto_plus_is_each_tiers_own_unless_a_tier_above_excludes_it() {
        let on = OwnerLimits {
            auto_plus: Some(true),
            ..OwnerLimits::default()
        };
        let off = OwnerLimits {
            auto_plus: Some(false),
            ..OwnerLimits::default()
        };
        let unset = OwnerLimits::default();
        assert_eq!(on.within(&unset).auto_plus, Some(true));
        assert_eq!(
            unset.within(&on).auto_plus,
            None,
            "a tier above grants nothing"
        );
        assert_eq!(on.within(&off).auto_plus, Some(false));
        assert_eq!(on.within(&on).auto_plus, Some(true));
        // The key reads from policy JSON and stays out of a tier that does not set it.
        let read: OwnerLimits = serde_json::from_value(json!({"auto_plus": true})).unwrap();
        assert_eq!(read, on);
        assert!(serde_json::to_value(unset)
            .unwrap()
            .get("auto_plus")
            .is_none());
    }
    #[test]
    fn run_limits_of_a_plan_are_bounded_capped_by_the_tier_above_and_met_with_the_agents() {
        let limits = |steps, seconds| OwnerLimits {
            run_steps: steps,
            run_seconds: seconds,
            ..Default::default()
        };
        let tier = |owner_limits| Tier {
            id: "free".into(),
            revision: 1,
            model_policy: None,
            max_sessions: 10,
            max_active_runs: 2,
            daily_turns: None,
            owner_limits,
        };
        tier(limits(Some(100), Some(1800))).validate().unwrap();
        assert!(tier(limits(Some(0), None)).validate().is_err());
        assert!(tier(limits(None, Some(604_801))).validate().is_err());
        // A lower tier never gets more than the tier above; absent means no ceiling.
        let plus = limits(Some(500), Some(14_400));
        let free = limits(Some(100), Some(1800));
        assert_eq!(free.within(&plus), free);
        assert_eq!(limits(Some(900), None).within(&plus), plus);
        assert_eq!(free.within(&OwnerLimits::default()), free);
        // Met with an agent's level limits: the stricter of each, absent = none on either side.
        let plan = runtime::RuntimeLimits {
            max_steps: free.run_steps,
            max_run_seconds: free.run_seconds,
            ..Default::default()
        };
        let agent = runtime::RuntimeLimits {
            max_steps: Some(20),
            ..Default::default()
        };
        let met = agent.meet(&plan);
        assert_eq!((met.max_steps, met.max_run_seconds), (Some(20), Some(1800)));
        let none = runtime::RuntimeLimits::default();
        assert_eq!(
            none.meet(&none),
            none,
            "no plan and no agent limit: unlimited"
        );
        assert_eq!(
            agent.meet(&none),
            agent,
            "an administrator's empty plan leaves the agent's"
        );
    }
    #[test]
    fn tiers_hold_no_tool_or_ability_grants() {
        let tier = json!({"id":"free","revision":1,
            "tools":{"*":"auto"},"max_sessions":10,"max_active_runs":2});
        assert!(serde_json::from_value::<Tier>(tier).is_err());
        // Without installed manifests no ability is granted and tools add no limit.
        let free = [FREE_TIER.to_owned()];
        assert!(!ability_tier_allowed("web_access", &free, "free"));
        assert!(tool_tier_allowed("file_write", &free));
    }
}

pub mod account_looks;
pub mod authority;
pub mod billing;
pub mod billing_link;
pub mod billing_store;
pub mod browser_choice;
pub mod capabilities;
pub mod chat_people;
pub mod client_accounts;
pub mod credential_authorization;
pub mod outside_access;
pub mod personal_reach;
pub mod policy_file;
pub mod repository;
pub mod run_limits;
pub mod runtime;
pub mod saved_approvals;
pub mod secret_guard;
pub mod storage;
pub mod widget_trial;
pub fn require_administrator(account: &serde_json::Value) -> anyhow::Result<()> {
    if !Principal::from_account(account)?.administrator() {
        anyhow::bail!("Administrator access required");
    }
    Ok(())
}
pub fn validate_self_administration(
    actor: &str,
    target: &str,
    status: AccountStatus,
    tier_id: &str,
) -> anyhow::Result<()> {
    if actor == target && (status != AccountStatus::Active || tier_id != ADMINISTRATOR_TIER) {
        anyhow::bail!("You cannot restrict or demote your own administrator account");
    }
    Ok(())
}

#[cfg(test)]
mod ladder_tests;
#[cfg(test)]
mod own_level_tests;

#[cfg(test)]
mod client_accounts_tests;
pub mod membership;

pub mod account_ladder;

/// Current installation defaults are authorization assignments, not credential policy.
pub const fn initial_user_access() -> webagent_accounts::InitialAccess<'static> {
    webagent_accounts::InitialAccess {
        role: "user",
        tier_id: FREE_TIER,
        profile_is_admin: false,
    }
}
pub const fn initial_guest_access() -> webagent_accounts::InitialAccess<'static> {
    webagent_accounts::InitialAccess {
        role: "guest",
        tier_id: ANONYMOUS_TIER,
        profile_is_admin: false,
    }
}
pub const fn initial_admin_access() -> webagent_accounts::InitialAccess<'static> {
    webagent_accounts::InitialAccess {
        role: "administrator",
        tier_id: ADMINISTRATOR_TIER,
        profile_is_admin: true,
    }
}
