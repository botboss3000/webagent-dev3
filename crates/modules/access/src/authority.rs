//! Answer "may this person use this agent or tool right now?" Account status,
//! tier, agent relationship, and permission all matter. Visibility only decides
//! what the model sees; it never grants execution. A fresh access snapshot is
//! required at each checkpoint because an earlier approval can become stale.
use crate::account_looks::{self, Looks};
use crate::billing_link::{self, OwnerCatalog};
use crate::client_accounts::CallerAccounts;
use crate::storage::{RecordCodec, Repository};
use crate::{
    self as access, AccountStatus, Permission, Principal, Relationship, Role, Tier, ToolDecision,
    ToolFactors,
};
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::Row;
use webagent_accounts::groups::AccountsId;

/// An own-browser permission may not go above its cap (`browser_choice::own_level_cap`):
/// sign-in in the person's own browser stays off until it exists there.
fn own_level_allowed(name: &str, mode: Permission) -> Result<()> {
    if crate::browser_choice::own_names().any(|own| own == name)
        && crate::browser_choice::stricter(mode, crate::browser_choice::own_level_cap(name)) != mode
    {
        return Err(anyhow!(
            "{name} cannot be raised yet: signing in is not available in the person's own browser"
        ));
    }
    Ok(())
}

pub fn permission_map(value: &Value) -> Result<()> {
    if value.is_null() {
        return Ok(());
    }
    let map = value
        .as_object()
        .ok_or_else(|| anyhow!("Invalid permission map"))?;
    if map.len() > 128 {
        return Err(anyhow!("Permission map exceeds limit"));
    }
    for (name, mode) in map {
        if name != "*" && !access::valid_id(name) {
            return Err(anyhow!("Invalid permission name: {}", shown(name)));
        }
        let mode = Permission::from_policy(
            mode.as_str()
                .ok_or_else(|| anyhow!("Invalid permission mode for {}", shown(name)))?,
        )
        .map_err(|_| anyhow!("Invalid permission mode for {}", shown(name)))?;
        own_level_allowed(name, mode)?;
    }
    Ok(())
}

/// A name from a request, shown in a refusal: quoted and at most 64 characters.
fn shown(name: &str) -> String {
    format!("{:?}", name.chars().take(64).collect::<String>())
}

pub fn caller_map(value: &Value) -> Result<()> {
    if value.is_null() {
        return Ok(());
    }
    let map = value
        .as_object()
        .ok_or_else(|| anyhow!("Invalid tool caller map"))?;
    if map.len() > 128 {
        return Err(anyhow!("Tool caller map exceeds limit"));
    }
    for (name, roles) in map {
        if name != "*" && !access::valid_id(name) {
            return Err(anyhow!("Invalid tool caller name"));
        }
        let roles = roles
            .as_array()
            .ok_or_else(|| anyhow!("Invalid tool caller roles"))?;
        if roles.len() > 3 {
            return Err(anyhow!("Too many tool caller roles"));
        }
        let mut seen = std::collections::BTreeSet::new();
        for role in roles {
            let role = role
                .as_str()
                .ok_or_else(|| anyhow!("Invalid tool caller role"))?;
            if !matches!(role, "owner" | "member" | "caller") || !seen.insert(role) {
                return Err(anyhow!("Invalid tool caller role"));
            }
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessRevision {
    pub account: u64,
    pub tier: u64,
    pub membership: u64,
    pub agent: u64,
    #[serde(default)]
    pub policy: String,
    #[serde(default)]
    pub capability_level: u64,
}

/// What this agent serves the caller under: its owner's tier ceilings, lowered by the owner's
/// own per-agent values (`None`: no limit). Operators and administrators are not limited.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AgentLimits {
    /// People active on the agent in the last 30 days.
    pub users: Option<u32>,
    /// People with a run going on the agent at once.
    pub users_at_once: Option<u32>,
    /// The caller's runs going at once on this agent: their level's value, capped by the
    /// owner's tier's `max_active_runs`.
    pub runs_at_once: Option<u32>,
}

/// Why an access that is not admitted is refused, as far as a waiting run is concerned (#440).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Refusal {
    /// The person lost access for good: their account is suspended or disabled, or their
    /// membership was left, blocked or removed.
    AccessLost,
    /// The agent is archived: it serves nobody until its owner brings it back.
    AgentGone,
    /// Anything that can be over again soon: a pending account, an agent policy that does not
    /// admit them now, or a page setting.
    Passing,
}

/// Why an access is refused whatever the caller's own rights (`LiveAccess::blocked`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum AccessBlock {
    /// The agent's owner account is suspended, disabled or gone: its agents serve nobody else
    /// (#432). A pending owner does not block.
    OwnerNotActive,
    /// The agent uses accounts the caller is not among (`membership::group_admits`).
    OtherAccounts,
}

/// Every tool a hidden Chat designer session may have: the Designer's own, the skill readers and
/// picture making (docs/designer-agent.md). Its access decides no other tool, and the run loop
/// refuses any other call as well; the agent's and level's settings still apply to these.
pub const DESIGNER_RUN_TOOLS: &[&str] = &[
    "designer_propose",
    "designer_read_element",
    "designer_add_picture",
    "list_skills",
    "load_skill",
    "generate_image",
];

/// Tools nobody but the chat's owner has, in any chat (docs/shared-conversations.md): the
/// owner's private saved files, the compacted history, registering accounts and what users wrote to
/// the administrators. The tools refuse the call themselves too.
pub const OWNER_ONLY_TOOLS: &[&str] = &[
    "read_account",
    "change_account",
    "end_account_access",
    "list_models",
    "change_model",
    "save_file",
    "list_user_files",
    "read_user_file",
    "attach_file",
    "recall_compacted",
    "register_user",
    "user_messages_read",
    "user_message_send",
];

/// Tools that reach what a chat gathered before somebody joined it (its lists, records, folder,
/// browser and terminals), so a person who sees only the part from joining has none of them.
/// The test `every_tool_is_reviewed_for_people_who_joined` fails on a new tool until it is
/// reviewed.
pub const EARLIER_PART_TOOLS: &[&str] = &[
    "action_ledger_read",
    "agent_review",
    "background_calls_cancel",
    "background_calls_read",
    "browser_input",
    "browser_read",
    "browser_record",
    "browser_sign_in",
    "browser_status",
    "browser_test",
    "build_edit",
    "build_release",
    "build_status",
    "build_work",
    "checkout_edit",
    "commit_and_push",
    "context_assets",
    "file_edit",
    "file_list",
    "file_read",
    "file_search",
    "file_write",
    "git_tool",
    "host_admin",
    "performance_work",
    "python",
    "read_diagnostics",
    "resolve_conflict",
    "sandbox_delete",
    "sandbox_elements",
    "sandbox_file",
    "sandbox_present",
    "sandbox_python",
    "sandbox_save",
    "sandbox_share",
    "sandbox_shell",
    "score_directory_with_jev",
    "script_list",
    "script_run",
    "script_save",
    "shell",
    "source_patch",
    "source_preview_start",
    "source_preview_stop",
    "source_publish",
    "source_remote_commit",
    "source_remote_read",
    "source_review",
    "source_rollback",
    "source_site_create",
    "source_site_status",
    "state_inspect",
    "task_list_read",
    "task_list_write",
    "terminal_close",
    "terminal_list",
    "terminal_open",
    "terminal_read",
    "terminal_send",
    "terminal_wait",
    "workspace_seed",
];

/// Tools that change an agent: its prompt, skills, settings, tools and abilities. Staff in
/// somebody else's chat have none of them ([`LiveAccess::staff_in_chat`]): what a customer
/// writes there, or approves, must not change the agent with a staff member's rights.
pub const AGENT_CHANGE_TOOLS: &[&str] = &[
    "change_agent_setting",
    "edit_agent_prompt",
    "edit_own_prompt",
    "manage_agent_chat_config",
    "manage_agent_skills",
    "manage_widget_triggers",
    "prompt_slot_write",
    "remove_own_skill",
    "save_own_skill",
    "set_agent_ability",
    "set_agent_tool",
    "update_agent",
    "widget_settings_write",
];

/// Tools that write only what the chat itself shows: its task list, reply buttons and the page the
/// caller is on. They run for staff in somebody else's chat without a question to its owner.
pub const CHAT_ONLY_TOOLS: &[&str] = &[
    "offer_choices",
    // Opens a panel that only the asking editor sees and answers; the answer decides.
    "request_site",
    "set_app_view",
    "task_list_write",
];

/// [`LiveAccess::not_here`] of a person who joined a chat and sees all of it.
pub const NOT_FOR_JOINED: &[&[&str]] = &[OWNER_ONLY_TOOLS];
/// [`LiveAccess::not_here`] of a person who sees a chat only from joining it.
pub const NOT_FROM_JOINING: &[&[&str]] = &[OWNER_ONLY_TOOLS, EARLIER_PART_TOOLS];

#[derive(Clone, Debug)]
pub struct LiveAccess {
    pub principal: Principal,
    pub tier: Tier,
    pub agent_id: String,
    pub relationship: Relationship,
    pub agent_enabled: bool,
    pub agent_administrator: bool,
    /// The agent's owner (directory record); empty when unreadable.
    pub agent_owner_id: String,
    /// The agent owner's app tier: it decides which of the agent's abilities work.
    pub owner_tier_id: String,
    /// The owner's effective tier, from the same policy read: the owner pays, so it decides
    /// which models the agent may run. `None` (no owner, unknown tier) allows no model.
    pub owner_tier: Option<Tier>,
    /// The owner's tier and every tier ranked below it, from the same policy read: a tier
    /// gets each ability and tool any tier below it gets (`account_ladder::inherited`).
    pub owner_tiers: Vec<String>,
    /// Who pays for this access's catalog calls ([`billing_link::payer`]): the agent's owner,
    /// or on the built-in Designer the person it works for. Empty when nobody can. It decides
    /// no right; `agent_owner_id` does.
    pub payer_id: String,
    /// Whether the payer's agents may use catalog models now, and whether calls are charged
    /// (`billing_link`). Shapes no context, so it is not in [`Self::context_fingerprint`].
    pub owner_catalog: OwnerCatalog,
    /// Where the caller's membership came from (`membership::membership_from`): `owner`,
    /// `explicit` (an assignment, and a stored membership without an origin), `app_login`
    /// or `visitor` (from the agent's joining settings). `None` without a membership.
    pub membership_origin: Option<String>,
    /// The stored membership says the caller left, was blocked or was removed, whatever the
    /// agent's joining settings now give them (#440).
    pub membership_gone: bool,
    pub revision: AccessRevision,
    pub capability_level: crate::capabilities::CapabilityLevel,
    /// The policy's run-sharing limits, read with the tier from the same policy document.
    pub run_limits: crate::run_limits::RunLimits,
    /// The policy's saved-approval switches, read with the tier from the same policy document.
    pub saved_approvals: crate::saved_approvals::Settings,
    /// The agent's limits on people and runs for this caller.
    pub agent_limits: AgentLimits,
    /// Why this access is refused (`None` while admitted), from records already read here.
    pub refusal: Option<Refusal>,
    /// Set when the access is refused whatever the caller's own rights ([`AccessBlock`]);
    /// every other field then holds its most restrictive value.
    pub blocked: Option<AccessBlock>,
    /// The caller is a visitor of an outside agent. It takes none of the agent's places for
    /// people, wherever its run starts; the daily number of new ones is its limit.
    pub outside_visitor: bool,
    /// Set for a hidden Chat designer session (by the chat's `live_access`, from the session's
    /// server-written mark): the only tools this access may decide on. Every other tool is Off
    /// before any other rule, so it only narrows; the rules below still apply to these.
    pub only_tools: Option<&'static [&'static str]>,
    /// Tools the caller does not have in this chat, because it is somebody else's: set by the
    /// chat's `live_access` ([`NOT_FOR_JOINED`], [`NOT_FROM_JOINING`]). Off before any other rule.
    pub not_here: &'static [&'static [&'static str]],
    /// The caller is staff in somebody else's chat, or the chat could not be found: a tool that
    /// changes anything but the chat itself ([`CHAT_ONLY_TOOLS`]) asks the chat's owner where it
    /// would run without asking, and
    /// [`AGENT_CHANGE_TOOLS`] are Off. Set by the chat's `live_access`; it only narrows.
    pub staff_in_chat: bool,
    tool_permissions: Value,
    ability_permissions: Value,
    tool_callers: Value,
}

impl LiveAccess {
    /// CONTEXT-AUTH-FINGERPRINT: explicit shaping inputs, not Debug formatting.
    /// This private value is hashed by the run-local cache and never sent to the
    /// provider or browser. Include grants as well as revisions so malformed
    /// revision updates cannot retain stale guidance or tool exposure.
    pub fn context_fingerprint(&self) -> Value {
        serde_json::json!([
            self.principal.user_id,
            self.principal.status,
            self.principal.role,
            self.principal.tier_id,
            self.principal.access_revision,
            self.tier,
            self.agent_id,
            self.relationship,
            self.agent_enabled,
            self.revision,
            self.agent_administrator,
            self.agent_owner_id,
            self.owner_tier_id,
            self.owner_tier,
            self.owner_tiers,
            self.capability_level,
            self.agent_limits,
            self.tool_permissions,
            self.ability_permissions,
            self.tool_callers,
            self.blocked,
            self.only_tools,
            self.not_here,
            self.staff_in_chat
        ])
    }

    pub fn admitted(&self) -> bool {
        self.principal.status == AccountStatus::Active
            && self.relationship != Relationship::Revoked
            && self.agent_enabled
            && self.blocked.is_none()
    }

    /// This access refused for `block`: Revoked, agent off, no administrator rights, no owner
    /// tier or models, no people or runs, no saved approvals, a capability level with every
    /// ability, tool and skill off and zero turns and runs ([`CapabilityLevel::refused`]), zero
    /// owner totals ([`Self::owner_totals`]) and no permissions. Readers that use a field
    /// without asking [`Self::admitted`] still get nothing. Callers see an ordinary refusal,
    /// never the reason.
    #[must_use]
    pub fn refused(mut self, block: AccessBlock) -> Self {
        self.blocked = Some(block);
        // A blocked owner can become active again, so a waiting run keeps its place until the
        // refused-run expiry (#440) unless the caller's own refusal already lasts.
        // An agent that uses other accounts stays closed to this person.
        if block == AccessBlock::OtherAccounts {
            self.refusal = Some(Refusal::AccessLost);
        }
        self.refusal.get_or_insert(Refusal::Passing);
        self.relationship = Relationship::Revoked;
        self.agent_enabled = false;
        self.agent_administrator = false;
        self.owner_tier = None;
        self.owner_tiers = Vec::new();
        self.owner_catalog = OwnerCatalog::default();
        self.agent_limits = AgentLimits {
            users: Some(0),
            users_at_once: Some(0),
            runs_at_once: Some(0),
        };
        self.saved_approvals.enabled = false;
        self.saved_approvals.agent_wide = false;
        self.capability_level = crate::capabilities::CapabilityLevel::refused();
        self.tool_permissions = Value::Null;
        self.ability_permissions = Value::Null;
        self.tool_callers = Value::Null;
        self
    }

    /// Whether a run on this agent may use `model` through a connection `model_owner` owns.
    /// The agent's owner pays, so the owner's tier decides for every caller: the owner's own
    /// connected models need only the tier's own-model permission, any other (catalog) model
    /// only that the payer has catalog models ([`OwnerCatalog::included`]): tiers do not limit
    /// catalog models. A choice, so it does not ask whether billing is away right now.
    pub fn model_allowed(&self, model: &str, model_owner: &str) -> bool {
        self.admitted() && self.owner_tier_allows_model(model, model_owner)
    }
    /// Whether the agent's owner is on a paid tier: ranked above Free, below Administrator.
    /// Their agents' runs go first and are not held back by `run_limits.plus_reserved_runs`.
    pub fn owner_paid(&self) -> bool {
        self.owner_tier_id != crate::FREE_TIER
            && self.owner_tier_id != crate::ADMINISTRATOR_TIER
            && self.owner_tiers.iter().any(|tier| tier == crate::FREE_TIER)
    }
    /// QUEUE-LEVELS: this run's level in the scheduler's line, by the agent owner's plan and,
    /// on an administrator's agent, whether the caller is an administrator
    /// ([`crate::run_limits::queue_level`]).
    pub fn queue_level(&self) -> i64 {
        crate::run_limits::queue_level(
            &self.owner_tier_id,
            &self.owner_tiers,
            self.principal.administrator(),
        )
    }
    /// The owner's limits shared across all their agents that apply to this caller: none for
    /// an administrator caller or on an administrator's agents (unlimited).
    pub fn owner_totals(&self) -> crate::OwnerLimits {
        if self.blocked.is_some() {
            return crate::OwnerLimits::refused();
        }
        match &self.owner_tier {
            _ if self.principal.administrator() => crate::OwnerLimits::default(),
            Some(tier) if self.owner_tier_id != crate::ADMINISTRATOR_TIER => tier.owner_limits,
            _ => crate::OwnerLimits::default(),
        }
    }
    /// Whether the agent owner's plan includes Auto-plus (`owner_limits.auto_plus`), read from
    /// the owner's tier at every use: the owner pays. Administrator owners always have it;
    /// the caller's own tier never decides.
    pub fn owner_auto_plus(&self) -> bool {
        auto_plus_included(&self.owner_tier_id, self.owner_tier.as_ref())
    }
    /// Whether this caller's chats on this agent may move up to Auto-plus (docs/auto-plus.md):
    /// an admitted access (a blocked one never is), an owner whose plan includes it, and the
    /// owner or a member someone added. Guests, callers, app-login and visitor memberships
    /// never are, and an origin this code does not know is refused until someone decides.
    pub fn auto_plus_eligible(&self) -> bool {
        self.admitted()
            && self.owner_auto_plus()
            && auto_plus_member(
                self.principal.role,
                self.relationship,
                self.membership_origin.as_deref(),
            )
    }
    /// The run limits of the agent owner's plan (`owner_limits.run_steps`, `run_seconds`) as
    /// runtime limits, to be met with the agent's own level limits (the stricter wins). Empty, so
    /// no limit, for an administrator caller and on an administrator's agents, like
    /// [`Self::owner_totals`].
    pub fn run_limits_of_plan(&self) -> crate::runtime::RuntimeLimits {
        let plan = self.owner_totals();
        crate::runtime::RuntimeLimits {
            max_steps: plan.run_steps,
            max_run_seconds: plan.run_seconds,
            ..Default::default()
        }
    }
    /// The owner's-tier half of [`Self::model_allowed`], for model administration, which
    /// also serves agents that are not admitting runs (disabled, or the editor's own access).
    pub fn owner_tier_allows_model(&self, model: &str, model_owner: &str) -> bool {
        self.owner_tier.as_ref().is_some_and(|tier| {
            if !self.agent_owner_id.is_empty() && model_owner == self.agent_owner_id {
                tier.allows_own_models()
            } else {
                let _ = model;
                self.owner_catalog.included
            }
        })
    }
    /// Whether models the agent's owner connected are closed to this access: on the built-in
    /// Designer, once billing is charging, to everyone who is not an administrator. The person
    /// pays there, and a call on such a model would run at the owner's cost instead.
    pub fn own_models_closed(&self) -> bool {
        self.agent_id == webagent_configuration::designer::AGENT
            && self.owner_catalog.billable
            && (self.owner_catalog.charged || self.payer_id.is_empty())
    }

    pub fn max_sessions(&self) -> u32 {
        self.tier.max_sessions
    }
    /// The tier's limit; a test account also stays within the live test-account cap
    /// (`config/accounts/test-accounts.json`), so a test never starves real users.
    /// Runs a caller may have going at once across all agents: only a test account's own
    /// safety cap. A person's own tier no longer limits their runs on agents (user decision
    /// 11-23 2:40 PM): on an agent they are limited by their level's runs at once there (capped
    /// by the owner's tier), its users at once, the owner's total and the server's limit.
    pub fn account_run_limit(&self) -> Option<u32> {
        self.principal
            .test_account
            .then(|| webagent_accounts::TestAccountLimits::live().max_active_runs)
    }

    /// Every permission input behind one tool's decision for this caller: tier, agent, level
    /// and each providing ability. A saved approval stores it and lapses when it differs.
    pub fn tool_permission_fingerprint(&self, name: &str, ability_ids: &[String]) -> String {
        // An own-browser name (`browser_choice::approval_name`) is decided by its own permission
        // capped by the server tool's, so both count, and the `own:` prefix keeps it apart from
        // every server fingerprint. Server names keep their earlier fingerprint, so nothing lapses.
        // The browser inside the app has no permission of its own, so only the tool's counts.
        match crate::browser_choice::named_browser(name) {
            Some(("own", tool)) => format!(
                "own:{}|{}",
                self.permission_inputs(name, ability_ids),
                self.permission_inputs(tool, ability_ids)
            ),
            Some((browser, tool)) => {
                format!("{browser}:{}", self.permission_inputs(tool, ability_ids))
            }
            None => self.permission_inputs(name, ability_ids),
        }
    }

    /// The own browser's permission for shared tool `tool` when one was set for this caller's
    /// level (`own_<tool>` saved on the agent's capability levels, by those who may edit them):
    /// `tool` decided with that permission in place of the level's own for `tool`, so the tier,
    /// role, ability and chat gates still apply. `None` while neither a level nor the agent's permission map sets one, when the own browser
    /// takes `browser_choice::own_ceiling`. Each level that set none keeps the stricter of its
    /// own `tool` permission and that ceiling. An `own_<tool>` in the agent's permission map
    /// caps that map's `tool`, never loosening it.
    pub fn own_browser_decision(
        &self,
        tool: &str,
        ability_ids: &[String],
        available: bool,
        visible: bool,
    ) -> Option<Permission> {
        let own = crate::browser_choice::own_name(tool)?;
        let in_map = self.tool_permissions.get(&own).is_some();
        if self.capability_level.saved_tool_permission(&own).is_none() && !in_map {
            return None;
        }
        let mut access = self.clone();
        access.capability_level = self.capability_level.for_own_browser(tool, &own);
        if in_map {
            // The map's own value only ever tightens what the map gives `tool`.
            let agent = crate::browser_choice::stricter(
                self.agent_tool_permission(tool),
                self.agent_tool_permission(&own),
            );
            access.tool_permissions[tool] = serde_json::to_value(agent).ok()?;
        }
        Some(
            access
                .tool_decision_for_abilities(tool, ability_ids, available, visible)
                .permission,
        )
    }

    fn permission_inputs(&self, name: &str, ability_ids: &[String]) -> String {
        let abilities: Vec<String> = ability_ids
            .iter()
            .map(|id| {
                format!(
                    "{id}={:?}/{:?}",
                    self.ability_permission(id),
                    self.tier_ability_permission(id)
                )
            })
            .collect();
        format!(
            "{:?}|{:?}|{:?}|{}",
            self.tier_tool_permission(name),
            self.agent_tool_permission(name),
            self.capability_level.tool_permission(name),
            abilities.join(",")
        )
    }

    fn agent_tool_permission(&self, name: &str) -> Permission {
        let value = self
            .tool_permissions
            .get(name)
            .or_else(|| self.tool_permissions.get("*"));
        match value {
            None => Permission::Auto,
            Some(Value::String(value)) => Permission::from_policy(value).unwrap_or(Permission::Off),
            _ => Permission::Off,
        }
    }

    pub fn ability_permission(&self, ability_id: &str) -> Permission {
        if !self.capability_level.ability_enabled(ability_id)
            || !self.ability_role_allowed(ability_id)
        {
            return Permission::Off;
        }
        self.base_ability_permission(ability_id)
            .meet(self.tier_ability_permission(ability_id))
            .meet(self.level_ability_permission(ability_id))
    }
    /// Whether the agent is shown the ability: only when it may run. An ability the owner's
    /// tier lacks is hidden, its saved settings kept for an upgrade.
    pub fn ability_offered(&self, ability_id: &str) -> bool {
        self.ability_permission(ability_id) != Permission::Off
    }
    /// The owner's tier, from the ability's `owner_tier`; Administrator abilities also need
    /// an administrator caller. Paused, not removed: the agent keeps its saved design.
    pub fn tier_ability_permission(&self, ability_id: &str) -> Permission {
        if access::ability_tier_allowed(ability_id, &self.owner_tiers, &self.principal.tier_id) {
            Permission::Auto
        } else {
            Permission::Off
        }
    }
    /// A tool's own `owner_tier` for the owner's tier, narrowing its abilities' lists.
    pub fn tier_tool_permission(&self, name: &str) -> Permission {
        if access::tool_tier_allowed(name, &self.owner_tiers) {
            Permission::Auto
        } else {
            Permission::Off
        }
    }
    fn level_ability_permission(&self, ability_id: &str) -> Permission {
        if ability_id == access::BUILT_IN_ABILITY {
            Permission::Auto
        } else {
            self.capability_level.ability_permission(ability_id)
        }
    }
    fn base_ability_permission(&self, ability_id: &str) -> Permission {
        match self
            .ability_permissions
            .get(ability_id)
            .or_else(|| self.ability_permissions.get("*"))
        {
            None => Permission::Auto,
            Some(Value::String(value)) => Permission::from_policy(value).unwrap_or(Permission::Off),
            _ => Permission::Off,
        }
    }

    fn caller_allowed(&self, name: &str) -> bool {
        let value = self
            .tool_callers
            .get(name)
            .or_else(|| self.tool_callers.get("*"));
        match value {
            None => true,
            Some(Value::Array(items)) => items.iter().any(|item| {
                item.as_str()
                    == Some(match self.relationship {
                        Relationship::Owner => "owner",
                        Relationship::Member => "member",
                        Relationship::Caller => "caller",
                        Relationship::Revoked => "revoked",
                    })
            }),
            _ => false,
        }
    }

    /// The rungs of the caller's level: it, then the levels below it.
    fn rungs(&self) -> Vec<String> {
        self.capability_level
            .chain
            .first()
            .map(|(rungs, _)| rungs.clone())
            .unwrap_or_else(|| vec![self.capability_level.id.clone()])
    }
    /// The built-in level the caller counts as: the first of `operator`, `member` and
    /// `visitor` among its level's rungs, else `visitor` (the secret guard's Send anyway).
    pub fn built_in_level(&self) -> &'static str {
        let rungs = self.rungs();
        crate::secret_guard::LEVELS
            .into_iter()
            .find(|level| rungs.iter().any(|rung| rung == level))
            .unwrap_or("visitor")
    }
    /// Whether the caller's level may ever have the ability, by its `role_access`.
    /// `agent_access` narrows it to the agents it names.
    pub fn ability_role_allowed(&self, ability_id: &str) -> bool {
        let (own, app) = self.agent_reach();
        access::ability_role_allowed(ability_id, &self.rungs())
            && access::ability_agent_allowed(ability_id, own, app)
    }
    /// A tool's own `role_access`, else any of its abilities' (every role without one); its
    /// own `agent_access` and its abilities' both narrow it.
    fn tool_role_allowed(&self, name: &str, ability_ids: &[String]) -> bool {
        let (own, app) = self.agent_reach();
        if !access::tool_agent_allowed(name, own, app)
            || !(ability_ids.is_empty()
                || ability_ids
                    .iter()
                    .any(|id| access::ability_agent_allowed(id, own, app)))
        {
            return false;
        }
        let rungs = self.rungs();
        access::tool_role_allowed(name, &rungs).unwrap_or_else(|| {
            ability_ids.is_empty()
                || ability_ids
                    .iter()
                    .any(|id| access::ability_role_allowed(id, &rungs))
        })
    }
    /// Whether this is one of the caller's own agents, and whether it is the app's own agent: what
    /// an `agent_access` limit is judged by. The agents the app makes itself (the Designer and the
    /// build agents) are nobody's own, although the platform owner is their owner on record.
    fn agent_reach(&self) -> (bool, bool) {
        (
            !self.agent_owner_id.is_empty()
                && self.agent_owner_id == self.principal.user_id
                && !webagent_configuration::built_in::is(&self.agent_id),
            self.agent_id == "shared_default",
        )
    }

    /// Whether the caller sees all of this chat, not only the part from joining it.
    pub fn sees_whole_chat(&self) -> bool {
        !self.not_here.contains(&EARLIER_PART_TOOLS)
    }

    /// Off for a tool in [`Self::not_here`], for one that changes the agent while
    /// [`Self::staff_in_chat`], or outside [`Self::only_tools`], when that is set.
    fn off_in_this_chat(&self, name: &str) -> Option<ToolDecision> {
        if self.not_here.iter().any(|tools| tools.contains(&name))
            || (self.staff_in_chat && AGENT_CHANGE_TOOLS.contains(&name))
        {
            return Some(ToolDecision {
                permission: Permission::Off,
                reason: access::Reason::NotInThisChat,
            });
        }
        self.only_tools
            .is_some_and(|only| !only.contains(&name))
            .then_some(ToolDecision {
                permission: Permission::Off,
                reason: access::Reason::AgentDenied,
            })
    }

    /// `available` must come from the installed tool catalog; `visible`
    /// must come from the agent and session visibility state. Neither grants
    /// access over a Deny in the tier, role or agent permission plane.
    pub fn tool_decision(&self, name: &str, available: bool, visible: bool) -> ToolDecision {
        if let Some(off) = self.off_in_this_chat(name) {
            return off;
        }
        if !self.tool_role_allowed(name, &[]) {
            return ToolDecision {
                permission: Permission::Off,
                reason: access::Reason::RoleDenied,
            };
        }
        self.resolve_tool(name, Permission::Auto, available, visible)
    }

    pub fn tool_decision_for_abilities(
        &self,
        name: &str,
        ability_ids: &[String],
        available: bool,
        visible: bool,
    ) -> ToolDecision {
        if let Some(off) = self.off_in_this_chat(name) {
            return off;
        }
        if matches!(
            name,
            "prompt_slot_write" | "edit_own_prompt" | "save_own_skill" | "remove_own_skill"
        ) && !self.agent_administrator
        {
            return ToolDecision {
                permission: Permission::Off,
                reason: access::Reason::CallerDenied,
            };
        }
        if !self.capability_level.tool_enabled(name) {
            return ToolDecision {
                permission: Permission::Off,
                reason: access::Reason::AgentDenied,
            };
        }
        // A hard limit from tool.json: hidden from levels its roles exclude.
        if !self.tool_role_allowed(name, ability_ids) {
            return ToolDecision {
                permission: Permission::Off,
                reason: access::Reason::RoleDenied,
            };
        }
        // A tool several abilities provide works through any the owner's tier allows.
        let allowed: Vec<&String> = ability_ids
            .iter()
            .filter(|id| self.tier_ability_permission(id) != Permission::Off)
            .collect();
        let ability = if ability_ids.is_empty() {
            if available {
                Permission::Off
            } else {
                Permission::Auto
            }
        } else if allowed.is_empty() {
            Permission::Off
        } else {
            allowed.iter().fold(Permission::Auto, |permission, id| {
                permission.meet(self.ability_permission(id))
            })
        };
        // One calculation drives discovery, guidance, schemas, previews and dispatch.
        // Report the narrowing layer without interpreting visibility as permission.
        if self.tier_tool_permission(name) != Permission::Off {
            if !ability_ids.is_empty() && allowed.is_empty() {
                // Administrator tools are hidden, not offered with a tier error.
                let reason = if ability_ids
                    .iter()
                    .all(|id| access::administrator_ability(id))
                {
                    access::Reason::CallerDenied
                } else {
                    access::Reason::TierDenied
                };
                return ToolDecision {
                    permission: Permission::Off,
                    reason,
                };
            }
            if allowed
                .iter()
                .any(|id| self.level_ability_permission(id) == Permission::Off)
            {
                return ToolDecision {
                    permission: Permission::Off,
                    reason: access::Reason::CapabilityDenied,
                };
            }
        }
        self.resolve_tool(name, ability, available, visible)
    }

    fn resolve_tool(
        &self,
        name: &str,
        ability: Permission,
        available: bool,
        visible: bool,
    ) -> ToolDecision {
        if matches!(
            name,
            "build_work" | "build_edit" | "build_release" | "build_status"
        ) && !self.principal.administrator()
        {
            return ToolDecision {
                permission: Permission::Off,
                reason: access::Reason::CallerDenied,
            };
        }
        let level = self.capability_level.tool_permission(name);
        if level == Permission::Off
            && self.tier_tool_permission(name) != Permission::Off
            && self.agent_tool_permission(name) != Permission::Off
        {
            return ToolDecision {
                permission: Permission::Off,
                reason: access::Reason::CapabilityDenied,
            };
        }
        let decision = ToolFactors {
            tier: self.tier_tool_permission(name),
            agent: self.agent_tool_permission(name).meet(level),
            ability,
            account_active: self.principal.active(),
            relationship: self.relationship != Relationship::Revoked && self.caller_allowed(name),
            agent_enabled: self.agent_enabled,
            available,
            visible,
        }
        .resolve();
        if self.staff_in_chat
            && decision.permission == Permission::Auto
            && !CHAT_ONLY_TOOLS.contains(&name)
            && access::tool_changes(name)
        {
            return ToolDecision {
                permission: Permission::Ask,
                reason: access::Reason::ApprovalRequired,
            };
        }
        decision
    }
}

/// Whether the Designer's `audience` (`config/system/designer.json`, read live) lets this account
/// use it at all. The one decision for every Designer route and run: under administrators (the
/// default, and the answer to a missing or unknown setting) only an active administrator account
/// that is not a test account (so never a guest or a test-persona sign-in, which only ever names a
/// test account); under everyone, anyone (their own rights still apply).
#[must_use]
pub fn designer_audience_admits(principal: &Principal) -> bool {
    audience_admits(webagent_configuration::designer::audience(), principal)
}

fn audience_admits(
    audience: webagent_configuration::designer::Audience,
    principal: &Principal,
) -> bool {
    audience == webagent_configuration::designer::Audience::Everyone
        || (principal.administrator() && !principal.test_account)
}

impl<C: RecordCodec> Repository<'_, C> {
    /// `user_id`'s access to the built-in Designer `agent_id` for their own hidden Designer chat:
    /// someone the agent does not admit is let in at its Member level (its turn limits and tools),
    /// never at the Visitor level a caller gets. The caller has checked, from the records, that the
    /// chat is a hidden Designer chat of this agent, that it is theirs and that the Designer is on.
    /// A blocked or suspended account stays refused; the owner and members keep their own level.
    /// Anyone outside the Designer's `audience` ([`designer_audience_admits`]) is refused outright.
    pub async fn designer_member_access(
        &self,
        user_id: &str,
        agent_id: &str,
    ) -> Result<LiveAccess> {
        let mut access = self.live_access(user_id, agent_id).await?;
        // Outside the Designer's audience nobody is let in, not even at their own level: the
        // Designer is used only through these hidden chats, so its routes and runs all refuse.
        // A passing refusal: switching the audience back lets a waiting run go on.
        if !designer_audience_admits(&access.principal) {
            access.relationship = Relationship::Revoked;
            access.refusal.get_or_insert(Refusal::Passing);
            return Ok(access);
        }
        // Only someone with no membership of the Designer at all is lifted: an owner, member or
        // caller keeps their own level, and someone who left, was blocked or was removed stays
        // refused. With the account active, the agent enabled and no membership, the only
        // refusal is "not a member" (`refusal_of` gives `Passing`), which this replaces.
        if access.blocked.is_some()
            || access.principal.status != AccountStatus::Active
            || !access.agent_enabled
            || access.membership_gone
            || access.membership_origin.is_some()
            || !matches!(
                access.relationship,
                Relationship::Caller | Relationship::Revoked
            )
        {
            return Ok(access);
        }
        let levels = self.capability_levels(agent_id).await?;
        access.capability_level = levels.effective("member")?;
        if let Some(runs) = access.capability_level.runs_at_once {
            access.agent_limits.runs_at_once = Some(
                access
                    .agent_limits
                    .runs_at_once
                    .map_or(runs, |own| own.min(runs)),
            );
        }
        access.relationship = Relationship::Member;
        access.refusal = None;
        Ok(access)
    }

    /// What `user_id` may do with `agent_id` now. The accounts and the agent's records may be in
    /// different databases, so no single read shows both. The answer is one that was true at one
    /// moment, never a mix of older and newer records: the accounts are read before and again
    /// after the agent's record, and when they differ everything is read once more. After three
    /// such rounds the check fails, which grants nothing. The first reading may be the last one of
    /// an earlier check ([`crate::account_looks`]).
    /// The billing record is as of its own read, at the start of the same round.
    pub async fn live_access(&self, user_id: &str, agent_id: &str) -> Result<LiveAccess> {
        validate_live_access(user_id, agent_id)?;
        let mut looks = Looks::default();
        loop {
            if let Some(access) = self.live_access_once(user_id, agent_id, &mut looks).await? {
                return Ok(access);
            }
        }
    }

    /// The stored accounts of a caller and an agent's owner, before the agent's records are read.
    /// Every decision that joins accounts with an agent's records reads the accounts here, then
    /// the agent's records, and then asks [`Self::accounts_unchanged`]. The look may be the last
    /// one of an earlier check: it was taken before the agent's records too, and it counts only
    /// if the accounts are still the same after them. So never decide from it
    /// alone, not even to refuse.
    pub async fn look_at_accounts(
        &self,
        caller: &str,
        owner: Option<&str>,
        looks: &mut Looks,
    ) -> Result<webagent_accounts::StoredAccounts> {
        self.look(&CallerAccounts::App, caller, owner, looks).await
    }

    /// [`Self::look_at_accounts`] of a caller whose account is in `from`.
    pub(crate) async fn look(
        &self,
        from: &CallerAccounts<'_>,
        caller: &str,
        owner: Option<&str>,
        looks: &mut Looks,
    ) -> Result<webagent_accounts::StoredAccounts> {
        let stored = match looks.start(self.files(from), caller, owner) {
            Some(kept) => kept,
            None => self.read_accounts(from, caller, owner).await?,
        };
        #[cfg(test)]
        between_reads::after(between_reads::Read::Accounts).await;
        Ok(stored)
    }

    /// The second look: whether the accounts are still the ones `stored` holds. Then everything
    /// read between the two looks was true together with them. Otherwise the caller reads all of
    /// it again; the third such round is an error, which grants nothing.
    pub async fn accounts_unchanged(
        &self,
        stored: &webagent_accounts::StoredAccounts,
        caller: &str,
        owner: Option<&str>,
        looks: &mut Looks,
    ) -> Result<bool> {
        self.unchanged(&CallerAccounts::App, stored, caller, owner, looks)
            .await
    }

    /// [`Self::accounts_unchanged`] of a caller whose account is in `from`. With two files each
    /// was read before and after the agent's records, so this holds for each by itself.
    pub(crate) async fn unchanged(
        &self,
        from: &CallerAccounts<'_>,
        stored: &webagent_accounts::StoredAccounts,
        caller: &str,
        owner: Option<&str>,
        looks: &mut Looks,
    ) -> Result<bool> {
        #[cfg(test)]
        between_reads::after(between_reads::Read::Agent).await;
        let now = self.read_accounts(from, caller, owner).await?;
        looks.end(self.files(from), caller, owner, &now);
        if now == *stored {
            return Ok(true);
        }
        if !looks.may_repeat() {
            return Err(anyhow!(
                "The accounts kept changing during the access check"
            ));
        }
        Ok(false)
    }

    /// [`owner_block`] of an account read by [`Self::look_at_accounts`].
    pub fn stored_owner_block(&self, stored: Option<&[u8]>) -> Result<Option<AccessBlock>> {
        let owner = self
            .accounts()
            .stored_state(stored)?
            .map(|account| Principal::from_account(&account))
            .transpose()?;
        Ok(owner_block(owner.as_ref()))
    }

    /// One round of [`Self::live_access`]; `None` when an account changed during it.
    async fn live_access_once(
        &self,
        user_id: &str,
        agent_id: &str,
        looks: &mut Looks,
    ) -> Result<Option<LiveAccess>> {
        let agent_view = self.for_agent(agent_id).await?;
        // One statement per database (statement reduction S2 item 2). The owner is a scalar
        // subquery, so a missing row is NULL, never a different row, and is refused below, after
        // the account. The billing row and the payer's switch come with it; `payer` below names
        // the same payer. The owner read here is compared with the agent's own record below.
        let first = sqlx::query(&format!(
            "SELECT (SELECT owner_id FROM agent_directory WHERE id=?2) AS owner,
                (SELECT accounts_id FROM account_index WHERE user_id=?1) AS caller_accounts,{}
            FROM billing_link l LEFT JOIN billing_catalog_access b ON b.user_id=
                CASE WHEN ?2=?3 THEN ?1 ELSE (SELECT owner_id FROM agent_directory WHERE id=?2) END
            WHERE l.id=1",
            billing_link::COLUMNS
        ))
        .bind(user_id)
        .bind(agent_id)
        .bind(webagent_configuration::designer::AGENT)
        .fetch_one(self.app_pool)
        .await?;
        let owner: Option<String> = first.try_get("owner")?;
        let group = Self::group_named(
            user_id,
            first
                .try_get::<Option<String>, _>("caller_accounts")?
                .as_deref(),
        )?;
        #[cfg(test)]
        between_reads::after(between_reads::Read::Application).await;
        let from = self.caller_accounts(group.clone()).await?;
        let stored = self.look(&from, user_id, owner.as_deref(), looks).await?;
        // The agent row and the caller's membership (decrypted only where it was read before).
        let agent = sqlx::query(
            "SELECT status,metadata,revision,accounts_id,
                (SELECT value FROM agent_memberships WHERE user_id=?1 AND agent_id=?2)
                    AS membership
            FROM agents WHERE id=?2",
        )
        .bind(user_id)
        .bind(agent_id)
        .fetch_optional(agent_view.agent_pool)
        .await?;
        // Nothing about the accounts is judged above this line, a refusal included: `stored` may
        // be a look of an earlier check, and leaving here would keep that look for the next one.
        if !self
            .unchanged(&from, &stored, user_id, owner.as_deref(), looks)
            .await?
        {
            return Ok(None);
        }
        let account = self
            .caller_state(&from, &stored, user_id)?
            .ok_or_else(|| anyhow!("Account not found"))?;
        let principal = Principal::from_account(&account)?;
        if principal.user_id != user_id {
            return Err(anyhow!("Account identity conflict"));
        }
        let outside_visitor =
            principal.role == access::Role::Guest && account["outside_visitor"] == true;
        // Guest policy is rechecked by the loop as well as HTTP authentication.
        let (policy, policy_digest) = self.read_access_policy_digested()?;
        if principal.role == access::Role::Guest && policy["registration"] != "open" {
            return Err(anyhow!("Guest access is not enabled"));
        }
        let tier = crate::account_ladder::effective(&policy, &principal.tier_id)?;
        tier.validate()?;
        let run_limits = crate::run_limits::RunLimits::from_policy(&policy)?;
        let saved_approvals = crate::saved_approvals::Settings::from_policy(&policy)?;
        if tier.id != principal.tier_id {
            return Err(anyhow!("Tier identity conflict"));
        }
        // Each record is read once here (the owner, the agent record, the membership and
        // the account); the checks are those of `resolved_membership`, `agent_owner`,
        // `agent_authority` and `capability_levels`, which used to read them again.
        // A missing directory row, then a missing agent row, fails as its own `fetch_one` did.
        let owner: String = owner.ok_or(sqlx::Error::RowNotFound)?;
        let agent = agent.ok_or(sqlx::Error::RowNotFound)?;
        let agent_accounts = AccountsId::parse(agent.try_get("accounts_id")?)?;
        let metadata = self.unseal_agent(&agent.get::<Vec<u8>, _>("metadata"))?;
        if metadata["owner_id"].as_str() != Some(owner.as_str())
            && !(agent_id == "shared_default" && owner == "admin" && metadata["owner_id"].is_null())
        {
            return Err(anyhow!("Agent owner conflict"));
        }
        // The owner's tier comes first: it decides whether visitors are let in. A missing
        // owner account leaves no tier, so no ability, model or visitor works.
        // #432: the owner account read here also decides whether the agent serves anybody else:
        // a suspended, disabled or missing owner blocks every other caller. A read error stays
        // an error (the request fails; it is not a refusal), and a pending owner does not block.
        let mut owner_block = None;
        let own_values = billing_link::account_values(&account);
        let (owner_tier_id, owner_values) = if owner == principal.user_id {
            (principal.tier_id.clone(), own_values)
        } else {
            match self.accounts().stored_state(stored.owner.as_deref())? {
                Some(account) => {
                    let owner_principal = Principal::from_account(&account)?;
                    owner_block = self::owner_block(Some(&owner_principal));
                    (
                        owner_principal.tier_id,
                        billing_link::account_values(&account),
                    )
                }
                None => {
                    owner_block = self::owner_block(None);
                    (String::new(), (None, None))
                }
            }
        };
        let (owner_tiers, owner_tier) = if owner_tier_id.is_empty() {
            (Vec::new(), None)
        } else if owner_tier_id == principal.tier_id {
            (
                crate::account_ladder::inherited(&policy, &owner_tier_id),
                Some(tier.clone()),
            )
        } else {
            (
                crate::account_ladder::inherited(&policy, &owner_tier_id),
                crate::account_ladder::effective(&policy, &owner_tier_id)
                    .ok()
                    .filter(|owner| owner.validate().is_ok()),
            )
        };
        let link = billing_link::Link::of(&first)?;
        let requester = (principal.role != Role::Guest && group.is_app()).then_some(user_id);
        let payer_id = billing_link::payer(agent_id, &owner, requester)
            .unwrap_or_default()
            .to_owned();
        let own_tiers;
        let payer = if payer_id.is_empty() {
            None
        } else if payer_id == owner {
            Some((
                &owner_tier_id,
                &owner_tiers,
                owner_tier.as_ref(),
                owner_values,
            ))
        } else {
            // The person themselves: `payer` names nobody else.
            own_tiers = crate::account_ladder::inherited(&policy, &principal.tier_id);
            Some((&principal.tier_id, &own_tiers, Some(&tier), own_values))
        };
        let owner_catalog = match payer {
            None => OwnerCatalog::nobody(&link),
            Some((tier_id, tiers, tier, (own, paid_until))) => {
                billing_link::owner_catalog_now(
                    self.app_pool,
                    billing_link::PayerAccount {
                        tier_id,
                        tiers,
                        tier,
                        own,
                        paid_until,
                    },
                    &link,
                    billing_link::Switch::of(&first)?,
                    crate::repository::unix_now(),
                )
                .await?
            }
        };
        let member_access = crate::membership::MemberAccess::from_metadata(agent_id, &metadata)?;
        // `agent_membership`'s checks: the identity (valid at the top) and the agent scope
        // (`agent_view`); the record is decrypted with the agent key as it was.
        let raw = agent
            .get::<Option<Vec<u8>>, _>("membership")
            .map(|blob| self.unseal_agent(&blob))
            .transpose()?;
        let other_accounts = !crate::membership::group_admits(
            &agent_accounts,
            &group,
            owner == user_id,
            &principal,
            raw.as_ref(),
        )?;
        let membership =
            crate::membership::membership_from(user_id, agent_id, &owner, raw.clone(), || {
                // Signed-out visitors without a widget only where the owner's tier allows.
                let plan_allows = owner_tier
                    .as_ref()
                    .is_some_and(|tier| tier.owner_limits.allows_public_visitors());
                Ok((principal.clone(), member_access.clone(), plan_allows))
            })?;
        if let Some(value) = &membership {
            if value["user_id"] != user_id
                || value["agent_id"] != agent_id
                || value["revision"]
                    .as_u64()
                    .is_none_or(|revision| revision == 0)
            {
                return Err(anyhow!("Membership identity or revision conflict"));
            }
        }
        let relationship = match membership
            .as_ref()
            .and_then(|value| value["relationship"].as_str())
        {
            Some(value) => serde_json::from_value(Value::String(value.into()))?,
            None => Relationship::Revoked,
        };
        let membership_revision = membership
            .as_ref()
            .and_then(|value| value["revision"].as_u64())
            .unwrap_or(0);
        let membership_origin = membership
            .as_ref()
            .map(|value| value["origin"].as_str().unwrap_or("explicit").to_owned());
        // #440: whether a refusal lasts, from the records read above (no new read).
        let membership_gone = raw.as_ref().is_some_and(|value| {
            matches!(
                value["origin"].as_str(),
                Some("left" | "blocked" | "removed")
            )
        });
        let agent_archived = agent.get::<String, _>("status").starts_with("archived");
        let agent = Some(agent);
        let (
            agent_enabled,
            agent_revision,
            tool_permissions,
            ability_permissions,
            tool_callers,
            owner,
        ) = if let Some(agent) = agent {
            if !metadata.is_object() {
                return Err(anyhow!("Invalid agent metadata"));
            }
            let owner = owner.clone();
            if (agent_id == "shared_default" && owner != "admin")
                || metadata["owner_id"].as_str().is_some_and(|id| id != owner)
                || (agent_id != "shared_default"
                    && metadata["owner_id"].as_str() != Some(owner.as_str()))
            {
                return Err(anyhow!("Agent owner conflict"));
            }
            let permissions = metadata
                .get("tool_permissions")
                .cloned()
                .unwrap_or(Value::Null);
            permission_map(&permissions)?;
            let abilities = metadata
                .get("ability_permissions")
                .cloned()
                .unwrap_or(Value::Null);
            permission_map(&abilities)?;
            let callers = metadata.get("tool_callers").cloned().unwrap_or(Value::Null);
            caller_map(&callers)?;
            (
                agent.get::<String, _>("status") == "active",
                agent.get::<i64, _>("revision").max(0) as u64,
                permissions,
                abilities,
                callers,
                Some(owner),
            )
        } else {
            (false, 0, Value::Null, Value::Null, Value::Null, None)
        };
        let owner_id = owner.clone().unwrap_or_default();
        // `agent_authority`'s checks of the stored membership, then its `can_manage`.
        if raw.as_ref().is_some_and(|v| {
            v["user_id"] != user_id
                || v["agent_id"] != agent_id
                || v["revision"].as_u64().is_none_or(|r| r == 0)
        }) {
            return Err(anyhow!("Invalid membership record"));
        }
        raw.as_ref()
            .map(|v| serde_json::from_value::<Relationship>(v["relationship"].clone()))
            .transpose()?;
        let agent_operator = owner_id == user_id
            || raw
                .as_ref()
                .is_some_and(|v| v["agent_administrator"] == true && v["relationship"] == "member");
        let agent_administrator = principal.active() && agent_operator;
        let levels = crate::capabilities::CapabilityLevels::from_metadata(&metadata)?;
        let level_id = crate::capabilities::membership_level(membership.as_ref(), relationship)?;
        let capability_level = levels.effective(&level_id)?;
        let agent_limits = match &owner_tier {
            _ if agent_administrator || principal.administrator() => AgentLimits::default(),
            None => AgentLimits {
                users: Some(0),
                users_at_once: Some(0),
                runs_at_once: Some(0),
            },
            Some(owner) => AgentLimits {
                users: crate::run_limits::lower(
                    owner.owner_limits.agent_users,
                    member_access.max_users,
                ),
                users_at_once: crate::run_limits::lower(
                    owner.owner_limits.agent_users_at_once,
                    member_access.max_users_at_once,
                ),
                runs_at_once: Some(
                    capability_level
                        .runs_at_once
                        .map_or(owner.max_active_runs, |runs| {
                            runs.min(owner.max_active_runs)
                        }),
                ),
            },
        };
        let revision = AccessRevision {
            account: principal.access_revision,
            tier: tier.revision,
            membership: membership_revision,
            agent: agent_revision,
            policy: policy_digest,
            capability_level: levels.revision,
        };
        let agent_enabled = agent_enabled
            && crate::configuration::page_allowed(&policy, "main", "chat", &principal);
        let admitted = principal.status == AccountStatus::Active
            && relationship != Relationship::Revoked
            && agent_enabled;
        let refusal = (!admitted).then(|| {
            refusal_of(
                principal.status,
                relationship,
                membership_gone,
                agent_archived,
            )
        });
        let access = LiveAccess {
            principal,
            tier,
            agent_id: agent_id.to_owned(),
            relationship,
            agent_enabled,
            agent_administrator,
            agent_owner_id: owner_id,
            owner_tier_id,
            owner_tier,
            owner_tiers,
            payer_id,
            owner_catalog,
            membership_origin,
            membership_gone,
            revision,
            capability_level,
            run_limits,
            saved_approvals,
            agent_limits,
            refusal,
            blocked: None,
            outside_visitor,
            only_tools: None,
            not_here: &[],
            staff_in_chat: false,
            tool_permissions,
            ability_permissions,
            tool_callers,
        };
        let block = other_accounts
            .then_some(AccessBlock::OtherAccounts)
            .or(owner_block);
        Ok(Some(match block {
            Some(block) => access.refused(block),
            None => access,
        }))
    }
}

/// Lets a test change records between two reads of one access check.
#[cfg(test)]
pub(crate) mod between_reads {
    use std::{cell::RefCell, future::Future, pin::Pin};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Read {
        Application,
        Accounts,
        Agent,
    }
    pub(crate) type Change = Pin<Box<dyn Future<Output = ()> + Send>>;
    tokio::task_local! {
        /// The changes still to make; each is made once, the first time its read is done.
        pub(crate) static CHANGES: RefCell<Vec<(Read, Change)>>;
    }

    pub(crate) async fn after(read: Read) {
        let next = CHANGES
            .try_with(|changes| {
                let mut changes = changes.borrow_mut();
                let at = changes.iter().position(|(when, _)| *when == read)?;
                Some(changes.remove(at).1)
            })
            .ok()
            .flatten();
        if let Some(change) = next {
            change.await;
        }
    }
}

/// The one rule for whether an agent whose owner account is `owner` (None: gone) serves
/// anybody else (#432; Roadmap 5's owner scope adds its own block beside it): a suspended,
/// disabled or missing owner blocks; an active or new (pending) one does not. Callers read the
/// owner account themselves (`live_access` already has it; `Repository::stored_owner_block`),
/// and a read error stays an error, never a block.
pub fn owner_block(owner: Option<&Principal>) -> Option<AccessBlock> {
    match owner {
        None => Some(AccessBlock::OwnerNotActive),
        Some(owner)
            if matches!(
                owner.status,
                AccountStatus::Suspended | AccountStatus::Disabled
            ) =>
        {
            Some(AccessBlock::OwnerNotActive)
        }
        Some(_) => None,
    }
}

/// The kind of a refusal (#440): lasting for a suspended or disabled account and a left,
/// blocked or removed membership, the agent gone when it is archived, otherwise passing.
fn refusal_of(
    status: AccountStatus,
    relationship: Relationship,
    membership_gone: bool,
    agent_archived: bool,
) -> Refusal {
    if matches!(status, AccountStatus::Suspended | AccountStatus::Disabled)
        || (relationship == Relationship::Revoked && membership_gone)
    {
        Refusal::AccessLost
    } else if agent_archived {
        Refusal::AgentGone
    } else {
        Refusal::Passing
    }
}

#[cfg(test)]
mod refusal_tests {
    use super::*;

    #[test]
    /// Lasting refusals end a waiting run; passing ones only after the expiry.
    fn refusals_are_sorted_by_whether_they_last() {
        let active = AccountStatus::Active;
        assert_eq!(
            refusal_of(AccountStatus::Suspended, Relationship::Member, false, false),
            Refusal::AccessLost
        );
        assert_eq!(
            refusal_of(AccountStatus::Disabled, Relationship::Member, false, false),
            Refusal::AccessLost
        );
        assert_eq!(
            refusal_of(active, Relationship::Revoked, true, false),
            Refusal::AccessLost
        );
        assert_eq!(
            refusal_of(active, Relationship::Member, false, true),
            Refusal::AgentGone
        );
        assert_eq!(
            refusal_of(AccountStatus::Pending, Relationship::Member, false, false),
            Refusal::Passing
        );
        assert_eq!(
            refusal_of(active, Relationship::Revoked, false, false),
            Refusal::Passing
        );
        assert_eq!(
            refusal_of(active, Relationship::Member, false, false),
            Refusal::Passing
        );
    }
}

impl<C: RecordCodec> Repository<'_, C> {
    pub async fn set_agent_permissions(
        &self,
        agent: &str,
        expected: u64,
        abilities: Value,
        tools: Value,
    ) -> Result<Value> {
        validate_set_agent_permissions(agent, expected, &abilities, &tools)?;
        let view = self.for_agent(agent).await?;
        let mut tx = view.agent_pool.begin().await?;
        sqlx::query("UPDATE agents SET revision=revision WHERE id=?")
            .bind(agent)
            .execute(&mut *tx)
            .await?;
        let row = sqlx::query("SELECT metadata,revision FROM agents WHERE id=?")
            .bind(agent)
            .fetch_one(&mut *tx)
            .await?;
        if row.get::<i64, _>("revision") as u64 != expected {
            return Err(anyhow!("Agent revision changed"));
        }
        let mut metadata = self.unseal_agent(&row.get::<Vec<u8>, _>("metadata"))?;
        metadata["ability_permissions"] = abilities.clone();
        metadata["tool_permissions"] = tools.clone();
        sqlx::query("UPDATE agents SET metadata=?,revision=revision+1,updated_at=strftime('%s','now') WHERE id=?")
            .bind(self.seal_agent(&metadata)?).bind(agent).execute(&mut *tx).await?;
        let receipt = serde_json::json!({"agent_id":agent,"actor_id":self.current_user_id(),"revision":expected+1});
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(format!(
                "agent:{agent}:ability_policy_audit:{}",
                expected + 1
            ))
            .bind(self.seal_agent(&receipt)?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(
            serde_json::json!({"revision":expected+1,"ability_permissions":abilities,"tool_permissions":tools}),
        )
    }
    pub async fn agent_tool_permissions(&self, agent_id: &str) -> Result<Value> {
        if !access::valid_agent_id(agent_id) {
            return Err(anyhow!("Invalid agent identity"));
        }
        let view = self.for_agent(agent_id).await?;
        let row = sqlx::query("SELECT metadata,revision FROM agents WHERE id=?")
            .bind(agent_id)
            .fetch_optional(view.agent_pool)
            .await?
            .ok_or_else(|| anyhow!("Agent not found"))?;
        let metadata = self.unseal_agent(&row.get::<Vec<u8>, _>("metadata"))?;
        Ok(serde_json::json!({"agent_id":agent_id,
            "revision":row.get::<i64,_>("revision"),
            "tool_permissions":metadata.get("tool_permissions")
                .cloned().unwrap_or_else(||serde_json::json!({}))}))
    }

    pub async fn set_agent_tool_permissions(
        &self,
        agent_id: &str,
        expected_revision: u64,
        permissions: std::collections::BTreeMap<String, Permission>,
    ) -> Result<Value> {
        validate_set_agent_tool_permissions(agent_id, expected_revision, &permissions)?;
        let view = self.for_agent(agent_id).await?;
        // Read-then-write: take the write lock first, so a concurrent writer makes this wait
        // (busy_timeout) instead of failing with 'database is locked'.
        let mut tx = view.agent_pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT metadata,revision FROM agents WHERE id=?")
            .bind(agent_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| anyhow!("Agent not found"))?;
        if row.get::<i64, _>("revision") as u64 != expected_revision {
            return Err(anyhow!("Agent revision changed"));
        }
        let mut metadata = self.unseal_agent(&row.get::<Vec<u8>, _>("metadata"))?;
        if !metadata.is_object() {
            return Err(anyhow!("Invalid agent metadata"));
        }
        metadata["tool_permissions"] = serde_json::to_value(&permissions)?;
        let updated = sqlx::query(
            "UPDATE agents SET metadata=?,revision=revision+1,
            updated_at=strftime('%s','now') WHERE id=? AND revision=?",
        )
        .bind(self.seal_agent(&metadata)?)
        .bind(agent_id)
        .bind(expected_revision as i64)
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() != 1 {
            return Err(anyhow!("Agent revision changed"));
        }
        tx.commit().await?;
        self.event(
            "",
            "agent_tool_permissions_changed",
            &serde_json::json!({
            "agent_id":agent_id,"revision":expected_revision+1}),
        )
        .await?;
        Ok(
            serde_json::json!({"agent_id":agent_id,"revision":expected_revision+1,
            "tool_permissions":permissions}),
        )
    }
    pub async fn agent_ability_permissions(&self, agent_id: &str) -> Result<Value> {
        let view = self.for_agent(agent_id).await?;
        let row = sqlx::query("SELECT metadata,revision FROM agents WHERE id=?")
            .bind(agent_id)
            .fetch_optional(view.agent_pool)
            .await?
            .ok_or_else(|| anyhow!("Agent not found"))?;
        let metadata = self.unseal_agent(&row.get::<Vec<u8>, _>("metadata"))?;
        Ok(serde_json::json!({"agent_id":agent_id,
            "revision":row.get::<i64,_>("revision"),
            "ability_permissions":metadata.get("ability_permissions")
                .cloned().unwrap_or_else(||serde_json::json!({}))}))
    }

    pub async fn set_agent_ability_permissions(
        &self,
        agent_id: &str,
        expected_revision: u64,
        permissions: std::collections::BTreeMap<String, Permission>,
    ) -> Result<Value> {
        validate_set_agent_ability_permissions(agent_id, expected_revision, &permissions)?;
        let view = self.for_agent(agent_id).await?;
        // Read-then-write: take the write lock first, so a concurrent writer makes this wait
        // (busy_timeout) instead of failing with 'database is locked'.
        let mut tx = view.agent_pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT metadata,revision FROM agents WHERE id=?")
            .bind(agent_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| anyhow!("Agent not found"))?;
        if row.get::<i64, _>("revision") as u64 != expected_revision {
            return Err(anyhow!("Agent revision changed"));
        }
        let mut metadata = self.unseal_agent(&row.get::<Vec<u8>, _>("metadata"))?;
        if !metadata.is_object() {
            return Err(anyhow!("Invalid agent metadata"));
        }
        metadata["ability_permissions"] = serde_json::to_value(&permissions)?;
        let updated = sqlx::query(
            "UPDATE agents SET metadata=?,revision=revision+1,
            updated_at=strftime('%s','now') WHERE id=? AND revision=?",
        )
        .bind(self.seal_agent(&metadata)?)
        .bind(agent_id)
        .bind(expected_revision as i64)
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() != 1 {
            return Err(anyhow!("Agent revision changed"));
        }
        tx.commit().await?;
        self.event(
            "",
            "agent_ability_permissions_changed",
            &serde_json::json!({
            "agent_id":agent_id,"revision":expected_revision+1}),
        )
        .await?;
        Ok(
            serde_json::json!({"agent_id":agent_id,"revision":expected_revision+1,
            "ability_permissions":permissions}),
        )
    }

    pub async fn agent_tool_callers(&self, agent_id: &str) -> Result<Value> {
        let view = self.for_agent(agent_id).await?;
        let row = sqlx::query("SELECT metadata,revision FROM agents WHERE id=?")
            .bind(agent_id)
            .fetch_optional(view.agent_pool)
            .await?
            .ok_or_else(|| anyhow!("Agent not found"))?;
        let metadata = self.unseal_agent(&row.get::<Vec<u8>, _>("metadata"))?;
        Ok(serde_json::json!({"agent_id":agent_id,
            "revision":row.get::<i64,_>("revision"),
            "tool_callers":metadata.get("tool_callers")
                .cloned().unwrap_or_else(||serde_json::json!({}))}))
    }

    pub async fn set_agent_tool_callers(
        &self,
        agent_id: &str,
        expected_revision: u64,
        callers: std::collections::BTreeMap<String, Vec<Relationship>>,
    ) -> Result<Value> {
        validate_set_agent_tool_callers(agent_id, expected_revision, &callers)?;
        let view = self.for_agent(agent_id).await?;
        // Read-then-write: take the write lock first, so a concurrent writer makes this wait
        // (busy_timeout) instead of failing with 'database is locked'.
        let mut tx = view.agent_pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT metadata,revision FROM agents WHERE id=?")
            .bind(agent_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| anyhow!("Agent not found"))?;
        if row.get::<i64, _>("revision") as u64 != expected_revision {
            return Err(anyhow!("Agent revision changed"));
        }
        let mut metadata = self.unseal_agent(&row.get::<Vec<u8>, _>("metadata"))?;
        if !metadata.is_object() {
            return Err(anyhow!("Invalid agent metadata"));
        }
        metadata["tool_callers"] = serde_json::to_value(&callers)?;
        let updated = sqlx::query(
            "UPDATE agents SET metadata=?,revision=revision+1,
            updated_at=strftime('%s','now') WHERE id=? AND revision=?",
        )
        .bind(self.seal_agent(&metadata)?)
        .bind(agent_id)
        .bind(expected_revision as i64)
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() != 1 {
            return Err(anyhow!("Agent revision changed"));
        }
        tx.commit().await?;
        self.event(
            "",
            "agent_tool_callers_changed",
            &serde_json::json!({
            "agent_id":agent_id,"revision":expected_revision+1}),
        )
        .await?;
        Ok(
            serde_json::json!({"agent_id":agent_id,"revision":expected_revision+1,
            "tool_callers":callers}),
        )
    }
}

pub fn validate_set_agent_tool_callers(
    _agent_id: &str,
    expected_revision: u64,
    callers: &std::collections::BTreeMap<String, Vec<Relationship>>,
) -> Result<()> {
    if expected_revision >= i64::MAX as u64
        || callers.len() > 128
        || callers.iter().any(|(name, roles)| {
            (name != "*" && !access::valid_id(name))
                || roles.len() > 3
                || roles.contains(&Relationship::Revoked)
                || roles
                    .iter()
                    .enumerate()
                    .any(|(i, role)| roles[..i].contains(role))
        })
    {
        return Err(anyhow!("Invalid agent tool caller rules"));
    }
    Ok(())
}

pub fn validate_set_agent_ability_permissions(
    _agent_id: &str,
    expected_revision: u64,
    permissions: &std::collections::BTreeMap<String, Permission>,
) -> Result<()> {
    if expected_revision >= i64::MAX as u64
        || permissions.len() > 128
        || permissions
            .keys()
            .any(|id| id != "*" && !access::valid_id(id))
    {
        return Err(anyhow!("Invalid agent ability permissions"));
    }
    Ok(())
}

pub fn validate_set_agent_tool_permissions(
    agent_id: &str,
    expected_revision: u64,
    permissions: &std::collections::BTreeMap<String, Permission>,
) -> Result<()> {
    if !access::valid_agent_id(agent_id)
        || expected_revision >= i64::MAX as u64
        || permissions.len() > 128
        || permissions
            .keys()
            .any(|name| name != "*" && !access::valid_id(name))
    {
        return Err(anyhow!("Invalid agent permission update"));
    }
    for (name, mode) in permissions {
        own_level_allowed(name, *mode)?;
    }
    Ok(())
}

pub fn validate_set_agent_permissions(
    _agent: &str,
    expected: u64,
    abilities: &Value,
    tools: &Value,
) -> Result<()> {
    permission_map(abilities)?;
    permission_map(tools)?;
    if !abilities.is_object() || !tools.is_object() || expected >= i64::MAX as u64 {
        return Err(anyhow!("Invalid permission maps"));
    }
    Ok(())
}

pub fn validate_live_access(user_id: &str, agent_id: &str) -> Result<()> {
    if !access::valid_id(user_id) || !access::valid_agent_id(agent_id) {
        return Err(anyhow!("Invalid access identity"));
    }
    Ok(())
}

/// Whether an owner on tier `tier_id` (effective tier `tier`) has Auto-plus.
fn auto_plus_included(tier_id: &str, tier: Option<&Tier>) -> bool {
    tier_id == crate::ADMINISTRATOR_TIER
        || tier.is_some_and(|tier| tier.owner_limits.auto_plus == Some(true))
}

/// Whether a caller with this role and membership may have a chat moved up to Auto-plus: not
/// a guest, the owner or a member, by ownership or by an assignment (an allow-list, so a new
/// origin stays out until someone decides).
fn auto_plus_member(role: Role, relationship: Relationship, origin: Option<&str>) -> bool {
    role != Role::Guest
        && matches!(relationship, Relationship::Owner | Relationship::Member)
        && matches!(origin, Some("owner" | "explicit"))
}

#[cfg(test)]
mod designer_audience_tests {
    use super::audience_admits;
    use crate::{AccountStatus, Principal, Role};
    use webagent_configuration::designer::Audience;

    fn principal(role: Role, test_account: bool) -> Principal {
        Principal {
            user_id: "user-1".into(),
            status: AccountStatus::Active,
            role,
            tier_id: "free".into(),
            access_revision: 1,
            test_account,
        }
    }

    #[test]
    fn administrators_only_admits_real_administrator_accounts() {
        let admin = principal(Role::Administrator, false);
        assert!(audience_admits(Audience::Administrators, &admin));
        for other in [
            principal(Role::User, false),
            principal(Role::Guest, false),
            principal(Role::User, true),
            // A test account is never an administrator here, whatever its role says.
            principal(Role::Administrator, true),
            Principal {
                status: AccountStatus::Suspended,
                ..principal(Role::Administrator, false)
            },
        ] {
            assert!(
                !audience_admits(Audience::Administrators, &other),
                "{other:?}"
            );
            assert!(audience_admits(Audience::Everyone, &other), "{other:?}");
        }
    }
}

#[cfg(test)]
mod auto_plus_tests {
    use super::{auto_plus_included, auto_plus_member};
    use crate::{OwnerLimits, Relationship, Role, Tier};

    fn tier(id: &str, auto_plus: Option<bool>) -> Tier {
        Tier {
            id: id.into(),
            revision: 1,
            model_policy: None,
            max_sessions: 10,
            max_active_runs: 1,
            daily_turns: None,
            owner_limits: OwnerLimits {
                auto_plus,
                ..OwnerLimits::default()
            },
        }
    }

    #[test]
    fn the_owners_plan_decides_and_administrator_owners_always_have_it() {
        let plus = tier("plus", Some(true));
        assert!(auto_plus_included("plus", Some(&plus)));
        assert!(!auto_plus_included("free", Some(&tier("free", None))));
        assert!(!auto_plus_included(
            "plus",
            Some(&tier("plus", Some(false)))
        ));
        assert!(auto_plus_included(crate::ADMINISTRATOR_TIER, None));
        // A missing or unreadable owner tier never includes it.
        assert!(!auto_plus_included("", None));
    }

    #[test]
    fn only_owners_and_added_members_who_are_not_guests_are_eligible() {
        use Relationship::{Caller, Member, Owner, Revoked};
        assert!(auto_plus_member(Role::User, Owner, Some("owner")));
        assert!(auto_plus_member(Role::Administrator, Owner, Some("owner")));
        // A member the owner or an operator added (operators are members too).
        assert!(auto_plus_member(Role::User, Member, Some("explicit")));
        // A widget guest raised to member is still a guest.
        assert!(!auto_plus_member(Role::Guest, Member, Some("explicit")));
        // A caller, even one raised by a level edit, and an account outside the owner's
        // scope (relationship Revoked, out_of_scope).
        assert!(!auto_plus_member(Role::User, Caller, Some("explicit")));
        assert!(!auto_plus_member(Role::User, Revoked, Some("explicit")));
        // Members only because every signed-in account may chat, and visitors.
        assert!(!auto_plus_member(Role::User, Member, Some("app_login")));
        assert!(!auto_plus_member(Role::User, Caller, Some("visitor")));
        // An origin this code does not know, and no membership at all.
        assert!(!auto_plus_member(Role::User, Member, Some("invited_later")));
        assert!(!auto_plus_member(Role::User, Member, None));
    }
}
