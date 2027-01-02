//! Agent-owned capability levels narrow use without appointing administrators.
//! Compatibility projects explicit grants for existing adapters; new plugins fail closed.
use crate::outside_access::OutsideAccess;
use crate::storage::{RecordCodec, Repository};
use crate::{self as access, Permission, Relationship};
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityLevel {
    pub id: String,
    pub name: String,
    pub revision: u64,
    pub ability_permissions: BTreeMap<String, Permission>,
    pub tool_permissions: BTreeMap<String, Permission>,
    #[serde(default)]
    pub ability_exposure: BTreeMap<String, Exposure>,
    /// Set by `CapabilityLevels::effective`: saved ability availability caps from the
    /// levels above this one, kept apart from this level's own saved choices.
    #[serde(skip)]
    pub ability_ceilings: BTreeMap<String, Exposure>,
    #[serde(default)]
    pub tool_exposure: BTreeMap<String, Exposure>,
    #[serde(default)]
    pub skill_exposure: BTreeMap<String, Exposure>,
    /// Optional per-user caps on this agent's user messages over rolling
    /// 24-hour and 30-day windows; Operators are never limited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_turns: Option<u32>,
    /// Optional per-user cap over a rolling 7-day window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly_turns: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_turns: Option<u32>,
    /// Runs one user at this level may have going at once on this agent; the owner's tier's
    /// `max_active_runs` caps it (absent: that cap). Operators are not limited by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs_at_once: Option<u32>,
    /// Runtime settings (run limits, guards, model retries); `effective` caps them by every
    /// level above.
    #[serde(default)]
    pub runtime: crate::runtime::RuntimeLimits,
    /// The ways in this level has open for outside agents; not saved while all are off.
    #[serde(default, skip_serializing_if = "OutsideAccess::is_off")]
    pub outside_access: OutsideAccess,
    /// Set by `CapabilityLevels::effective`: this level's rungs (it, then the levels
    /// below it) and saved tool permissions, followed by each level above it.
    #[serde(skip)]
    pub chain: Vec<(Vec<String>, BTreeMap<String, Permission>)>,
    /// The same rungs with each level's saved ability permissions.
    #[serde(skip)]
    pub ability_chain: Vec<(Vec<String>, BTreeMap<String, Permission>)>,
}
impl CapabilityLevel {
    /// The level of a refused access (#432): every ability, tool and skill off, no turns and no
    /// runs, and an id no built-in level or saved grant uses, so no default applies to it.
    #[must_use]
    pub fn refused() -> Self {
        fn off<T>(value: T) -> BTreeMap<String, T> {
            BTreeMap::from([("*".to_owned(), value)])
        }
        Self {
            id: "refused".into(),
            name: "Refused".into(),
            revision: 0,
            ability_permissions: off(Permission::Off),
            tool_permissions: off(Permission::Off),
            ability_exposure: off(Exposure::Off),
            ability_ceilings: off(Exposure::Off),
            tool_exposure: off(Exposure::Off),
            skill_exposure: off(Exposure::Off),
            daily_turns: Some(0),
            weekly_turns: Some(0),
            monthly_turns: Some(0),
            runs_at_once: Some(0),
            runtime: crate::runtime::RuntimeLimits::default(),
            outside_access: OutsideAccess::default(),
            chain: vec![(vec!["refused".into()], off(Permission::Off))],
            ability_chain: vec![(vec!["refused".into()], off(Permission::Off))],
        }
    }
}
/// A level's saved ability permission; an ability it does not name follows its
/// tool.json (`owner_tier`, `role_access`, `default_policy`).
fn level_ability_permission(saved: &BTreeMap<String, Permission>, id: &str) -> Permission {
    saved.get(id).copied().unwrap_or(Permission::Auto)
}
/// Default access for a tool with a definition, given a level's rungs; `None` for a
/// tool without one. The app installs it from the tool definitions.
pub type ToolDefaults = fn(&str, &[String]) -> Option<Permission>;
static TOOL_DEFAULTS: std::sync::OnceLock<ToolDefaults> = std::sync::OnceLock::new();
pub fn install_tool_defaults(defaults: ToolDefaults) {
    let _ = TOOL_DEFAULTS.set(defaults);
}
/// Default ability availability for one ability and a level's rungs; `None` means off.
/// The app installs it from ability manifests.
pub type AbilityDefaults = fn(&str, &[String]) -> Option<Exposure>;
/// Every manifest ability's default availability for a level's rungs.
pub type AbilityDefaultMap = fn(&[String]) -> BTreeMap<String, Exposure>;
static ABILITY_DEFAULTS: std::sync::OnceLock<AbilityDefaults> = std::sync::OnceLock::new();
static ABILITY_DEFAULT_MAP: std::sync::OnceLock<AbilityDefaultMap> = std::sync::OnceLock::new();
pub fn install_ability_defaults(defaults: AbilityDefaults, all: AbilityDefaultMap) {
    let _ = ABILITY_DEFAULTS.set(defaults);
    let _ = ABILITY_DEFAULT_MAP.set(all);
}
/// A level's saved permission, else the tool's default for its rungs. Tools without a
/// definition keep the earlier Auto until they move to a tool folder.
fn level_tool_permission(
    saved: &BTreeMap<String, Permission>,
    rungs: &[String],
    id: &str,
) -> Permission {
    saved
        .get(id)
        .copied()
        .or_else(|| TOOL_DEFAULTS.get().and_then(|defaults| defaults(id, rungs)))
        .unwrap_or(Permission::Auto)
}
/// A level's own-browser permission `own` (`own_<tool>`): the one it saved, else the stricter
/// of that level's own permission for `tool` and `browser_choice::own_ceiling`, so a level that
/// saved none never gains from one saved above it. `None` for a name that is not own-browser.
fn level_own_permission(
    saved: &BTreeMap<String, Permission>,
    rungs: &[String],
    own: &str,
) -> Option<Permission> {
    let tool = own.strip_prefix("own_")?;
    crate::browser_choice::own_name(tool)?;
    Some(saved.get(own).copied().unwrap_or_else(|| {
        crate::browser_choice::stricter(
            level_tool_permission(saved, rungs, tool),
            crate::browser_choice::own_ceiling(tool),
        )
    }))
}
/// `level_tool_permission`, with an own-browser name's per-level default.
fn level_permission(
    saved: &BTreeMap<String, Permission>,
    rungs: &[String],
    id: &str,
) -> Permission {
    level_own_permission(saved, rungs, id)
        .unwrap_or_else(|| level_tool_permission(saved, rungs, id))
}
impl CapabilityLevel {
    pub fn validate(&self) -> Result<()> {
        if !access::valid_id(&self.id)
            || self.name.trim().is_empty()
            || self.name.len() > 100
            || self.revision == 0
            || self.daily_turns == Some(0)
            || self.weekly_turns == Some(0)
            || self.monthly_turns == Some(0)
            || self
                .runs_at_once
                .is_some_and(|runs| runs == 0 || runs > 200)
            || self.ability_permissions.len() > 128
            || self.tool_permissions.len() > 256
            || self
                .ability_permissions
                .keys()
                .chain(self.tool_permissions.keys())
                .any(|id| id != "*" && !access::valid_id(id))
        {
            bail!("Invalid capability level");
        }
        // Sign-in in the person's own browser cannot be raised until it exists there.
        for (id, permission) in &self.tool_permissions {
            if crate::browser_choice::own_names().any(|own| own == *id)
                && crate::browser_choice::stricter(
                    *permission,
                    crate::browser_choice::own_level_cap(id),
                ) != *permission
            {
                bail!("{id} cannot be raised yet: signing in is not available in the person's own browser");
            }
        }
        for map in [
            &self.ability_exposure,
            &self.tool_exposure,
            &self.skill_exposure,
        ] {
            if map.len() > 1024
                || map.keys().any(|key| {
                    key.is_empty() || key.len() > 256 || key.chars().any(char::is_control)
                })
            {
                bail!("Invalid capability exposure map");
            }
        }
        Ok(())
    }
    /// The rungs this level resolves its built-in role from.
    fn rungs(&self) -> Vec<String> {
        self.chain
            .first()
            .map(|(rungs, _)| rungs.clone())
            .unwrap_or_else(|| vec![self.id.clone()])
    }
    /// Whether ability `id` is available at this level: its saved choice or the manifest
    /// default for this level's role, capped by saved choices above it.
    pub fn ability_availability(&self, id: &str) -> Exposure {
        if id == access::BUILT_IN_ABILITY {
            return Exposure::Loaded;
        }
        let rungs = self.rungs();
        let chosen = self
            .ability_exposure
            .get(id)
            .or_else(|| self.ability_exposure.get("*"))
            .copied()
            .or_else(|| {
                ABILITY_DEFAULTS
                    .get()
                    .and_then(|defaults| defaults(id, &rungs))
            })
            .unwrap_or(Exposure::Off);
        let ceiling = self
            .ability_ceilings
            .get(id)
            .or_else(|| self.ability_ceilings.get("*"))
            .copied()
            .unwrap_or(Exposure::Loaded);
        chosen.meet(ceiling)
    }
    pub fn decorate_visibility(&self, visibility: &mut Value) {
        let rungs = self.rungs();
        let mut resolved = ABILITY_DEFAULT_MAP
            .get()
            .map(|defaults| defaults(&rungs))
            .unwrap_or_default();
        let keys: std::collections::BTreeSet<String> = resolved
            .keys()
            .chain(self.ability_exposure.keys())
            .chain(self.ability_ceilings.keys())
            .filter(|key| key.as_str() != "*")
            .cloned()
            .chain(std::iter::once(access::BUILT_IN_ABILITY.to_owned()))
            .collect();
        for id in keys {
            resolved.insert(id.clone(), self.ability_availability(&id));
        }
        visibility["visibility"] = json!(resolved);
        visibility["_capability_exposure"] = json!({"visibility":self.ability_exposure,"tool_modes":self.tool_exposure,"skill_visibility":self.skill_exposure});
    }
    pub fn ability_enabled(&self, id: &str) -> bool {
        self.ability_availability(id) != Exposure::Off
    }
    pub fn tool_enabled(&self, id: &str) -> bool {
        exposure(&self.tool_exposure, id) != Exposure::Off
    }
    pub fn ability_permission(&self, id: &str) -> Permission {
        if self.ability_chain.is_empty() {
            return level_ability_permission(&self.ability_permissions, id);
        }
        self.ability_chain
            .iter()
            .fold(Permission::Auto, |permission, (_, saved)| {
                permission.meet(level_ability_permission(saved, id))
            })
    }
    /// The permission a level of this chain saved for `id`, the strictest of them; `None` when
    /// none saved one (no tool default counts). An own-browser permission is set only then.
    pub fn saved_tool_permission(&self, id: &str) -> Option<Permission> {
        if self.chain.is_empty() {
            return self.tool_permissions.get(id).copied();
        }
        self.chain
            .iter()
            .filter_map(|(_, saved)| saved.get(id).copied())
            .reduce(Permission::meet)
    }
    /// This level with `tool` decided as in the own browser: each level of the chain gets its
    /// own `own_<tool>` permission (`level_own_permission`) in place of its `tool` one, so the
    /// strictest level still wins and an unsaved level keeps its own server limit.
    pub fn for_own_browser(&self, tool: &str, own: &str) -> Self {
        let mut level = self.clone();
        let rungs = std::slice::from_ref(&self.id);
        if let Some(permission) = level_own_permission(&self.tool_permissions, rungs, own) {
            level.tool_permissions.insert(tool.into(), permission);
        }
        for (rungs, saved) in &mut level.chain {
            if let Some(permission) = level_own_permission(saved, rungs, own) {
                saved.insert(tool.into(), permission);
            }
        }
        level
    }
    pub fn tool_permission(&self, id: &str) -> Permission {
        if self.chain.is_empty() {
            return level_tool_permission(
                &self.tool_permissions,
                std::slice::from_ref(&self.id),
                id,
            );
        }
        self.chain
            .iter()
            .fold(Permission::Auto, |permission, (rungs, saved)| {
                permission.meet(level_tool_permission(saved, rungs, id))
            })
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityLevels {
    pub revision: u64,
    pub levels: BTreeMap<String, CapabilityLevel>,
    #[serde(default)]
    pub order: Vec<String>,
}

/// Exposure narrows independently of execution permission.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Exposure {
    Off,
    OnRequest,
    Loaded,
}
impl Exposure {
    pub fn meet(self, other: Self) -> Self {
        self.min(other)
    }
}
fn exposure(map: &BTreeMap<String, Exposure>, id: &str) -> Exposure {
    map.get(id)
        .or_else(|| map.get("*"))
        .copied()
        .unwrap_or(Exposure::Loaded)
}
pub(crate) fn meet_permissions(
    target: &mut BTreeMap<String, Permission>,
    upper: &BTreeMap<String, Permission>,
    default: Permission,
) {
    let keys: std::collections::BTreeSet<_> = target
        .keys()
        .chain(upper.keys())
        .cloned()
        .chain(std::iter::once("*".into()))
        .collect();
    let previous = target.clone();
    for key in keys {
        let left = previous
            .get(&key)
            .or_else(|| previous.get("*"))
            .copied()
            .unwrap_or(default);
        let right = upper
            .get(&key)
            .or_else(|| upper.get("*"))
            .copied()
            .unwrap_or(default);
        target.insert(key, left.meet(right));
    }
}
fn meet_exposure(target: &mut BTreeMap<String, Exposure>, upper: &BTreeMap<String, Exposure>) {
    let keys: std::collections::BTreeSet<_> = target
        .keys()
        .chain(upper.keys())
        .cloned()
        .chain(std::iter::once("*".into()))
        .collect();
    let previous = target.clone();
    for key in keys {
        target.insert(
            key.clone(),
            exposure(&previous, &key).meet(exposure(upper, &key)),
        );
    }
}
impl Default for CapabilityLevels {
    fn default() -> Self {
        // Unsaved levels (revision 0) hold no overrides: tool.json decides access.
        Self {
            revision: 0,
            order: vec!["operator".into(), "member".into(), "visitor".into()],
            levels: [
                ("visitor", "Visitor"),
                ("member", "Member"),
                ("operator", "Operator"),
            ]
            .into_iter()
            .map(|(id, name)| {
                (
                    id.into(),
                    CapabilityLevel {
                        id: id.into(),
                        name: name.into(),
                        revision: 1,
                        ability_permissions: BTreeMap::new(),
                        tool_permissions: BTreeMap::new(),
                        ability_exposure: BTreeMap::new(),
                        ability_ceilings: BTreeMap::new(),
                        tool_exposure: BTreeMap::new(),
                        skill_exposure: BTreeMap::new(),
                        daily_turns: None,
                        weekly_turns: None,
                        monthly_turns: None,
                        runs_at_once: None,
                        runtime: Default::default(),
                        outside_access: OutsideAccess::default(),
                        chain: Vec::new(),
                        ability_chain: Vec::new(),
                    },
                )
            })
            .collect(),
        }
    }
}
impl CapabilityLevels {
    /// Levels were never saved for this agent, so they grant nothing.
    pub fn unset(&self) -> bool {
        self.revision == 0
    }
    pub fn from_metadata(metadata: &Value) -> Result<Self> {
        let mut value = match metadata.get("capability_levels") {
            Some(v) => serde_json::from_value::<Self>(v.clone())?,
            None => Self::default(),
        };
        // One-time legacy projection; persisted writes use Operator and explicit order.
        if let Some(mut level) = value.levels.remove("administrator") {
            if value.levels.contains_key("operator") {
                bail!("Conflicting operator levels");
            }
            level.id = "operator".into();
            level.name = "Operator".into();
            value.levels.insert("operator".into(), level);
        }
        if value.order.is_empty() {
            value.order.push("operator".into());
            value.order.extend(
                value
                    .levels
                    .keys()
                    .filter(|id| !["operator", "member", "visitor"].contains(&id.as_str()))
                    .cloned(),
            );
            value.order.extend(["member".into(), "visitor".into()]);
        }
        // The agent-wide tool and ability maps are not folded in here: live access meets them
        // with the level itself (`LiveAccess::tool_decision`), and levels read here are also
        // served to the pages and saved back, so a fold would make the agent-wide Offs stick in
        // the stored levels (#737).
        // Retired: per-level ability grants and the tool wildcard overrode tool.json.
        // Specific tool overrides stay; the rest is dropped on read and on the next save.
        for level in value.levels.values_mut() {
            level.ability_permissions.clear();
            level.tool_permissions.remove("*");
        }
        value.validate()?;
        for (id, level) in &value.levels {
            level.validate()?;
            if id != &level.id {
                bail!("Capability level identity mismatch");
            }
        }
        if ["visitor", "member", "operator"]
            .iter()
            .any(|id| !value.levels.contains_key(*id))
        {
            bail!("Built-in capability levels must remain present");
        }
        Ok(value)
    }
    pub fn validate(&self) -> Result<()> {
        if self.levels.contains_key("administrator")
            || self.levels.contains_key("base")
            || self.levels.len() > 64
            || self.order.len() != self.levels.len()
            || self.order.first().map(String::as_str) != Some("operator")
            || self.order.last().map(String::as_str) != Some("visitor")
            || !self.levels.contains_key("member")
        {
            bail!("Invalid capability ladder");
        }
        let unique: std::collections::BTreeSet<_> = self.order.iter().collect();
        if unique.len() != self.order.len()
            || self.order.iter().any(|id| !self.levels.contains_key(id))
        {
            bail!("Capability order must contain each level exactly once");
        }
        for (id, level) in &self.levels {
            level.validate()?;
            if id != &level.id {
                bail!("Capability level identity mismatch");
            }
        }
        Ok(())
    }
    /// Each place the ladder is out of order: a level that gets more of an ability, tool or
    /// visibility than the level above it. Reads never call this, so an out-of-order ladder
    /// still works through `effective`'s ceilings.
    pub fn order_problems(&self) -> Result<Vec<String>> {
        self.validate()?;
        let mut problems = Vec::new();
        for pair in self.order.windows(2) {
            let (upper, lower) = (&self.levels[&pair[0]], &self.levels[&pair[1]]);
            let rungs = |id: &String| {
                let at = self.order.iter().position(|item| item == id).unwrap_or(0);
                self.order[at..].to_vec()
            };
            let (upper_rungs, lower_rungs) = (rungs(&upper.id), rungs(&lower.id));
            let mut above = |what: &str, key: &str| {
                let problem = format!(
                    "{} can't get more {what} {key} than {} above it",
                    lower.name, upper.name
                );
                if !problems.contains(&problem) {
                    problems.push(problem);
                }
            };
            for key in lower
                .ability_permissions
                .keys()
                .chain(upper.ability_permissions.keys())
            {
                let low = level_ability_permission(&lower.ability_permissions, key);
                let high = level_ability_permission(&upper.ability_permissions, key);
                if low.meet(high) != low {
                    above("access to ability", key);
                }
            }
            for key in lower
                .tool_permissions
                .keys()
                .chain(upper.tool_permissions.keys())
            {
                let low = level_permission(&lower.tool_permissions, &lower_rungs, key);
                let high = level_permission(&upper.tool_permissions, &upper_rungs, key);
                if low.meet(high) != low {
                    above("access to tool", key);
                }
            }
            for (low_map, high_map) in [
                (&lower.tool_exposure, &upper.tool_exposure),
                (&lower.skill_exposure, &upper.skill_exposure),
            ] {
                for key in low_map.keys().chain(high_map.keys()) {
                    if exposure(low_map, key) > exposure(high_map, key) {
                        above("visibility of", key);
                    }
                }
            }
            // Saved ability choices are explicit overrides over manifest defaults: a level
            // with no saved choice is not out of order with a cap above it.
            for key in lower
                .ability_exposure
                .keys()
                .chain(upper.ability_exposure.keys())
            {
                let low = lower
                    .ability_exposure
                    .get(key)
                    .or_else(|| lower.ability_exposure.get("*"))
                    .copied()
                    .unwrap_or(Exposure::Off);
                let high = upper
                    .ability_exposure
                    .get(key)
                    .or_else(|| upper.ability_exposure.get("*"))
                    .copied()
                    .unwrap_or(Exposure::Loaded);
                if low > high {
                    above("visibility of", key);
                }
            }
        }
        Ok(problems)
    }
    /// Carries a save of level `saved` down the ladder. A level below that would now get
    /// more of a tool or more visibility than the level above it follows it down. A raise
    /// never flows down: a lower level that matched the upper level's old value keeps it and
    /// is returned as `(level, key)` so the page can offer to update it. `before` is the
    /// ladder as saved; each changed level's revision moves on.
    pub fn follow_upper(&mut self, before: &Self, saved: &str) -> Vec<(String, String)> {
        let mut kept = Vec::new();
        let Some(start) = self.order.iter().position(|id| id == saved) else {
            return kept;
        };
        let order = self.order.clone();
        for at in start + 1..order.len() {
            let upper = self.levels[&order[at - 1]].clone();
            let upper_before = before.levels.get(&order[at - 1]);
            let (upper_rungs, lower_rungs) = (order[at - 1..].to_vec(), order[at..].to_vec());
            let Some(lower) = self.levels.get_mut(&order[at]) else {
                continue;
            };
            let mut changed = false;
            let keys: std::collections::BTreeSet<String> = upper
                .tool_permissions
                .keys()
                .chain(
                    upper_before
                        .into_iter()
                        .flat_map(|l| l.tool_permissions.keys()),
                )
                .chain(lower.tool_permissions.keys())
                .cloned()
                .collect();
            let none = BTreeMap::new();
            for key in keys {
                let high = level_tool_permission(&upper.tool_permissions, &upper_rungs, &key);
                let high_before = upper_before
                    .map(|l| level_tool_permission(&l.tool_permissions, &upper_rungs, &key));
                let low = level_tool_permission(&lower.tool_permissions, &lower_rungs, &key);
                let low_default = level_tool_permission(&none, &lower_rungs, &key);
                let target = if low.meet(high) != low {
                    low.meet(high)
                } else {
                    if high_before
                        .is_some_and(|was| was != high && was.meet(high) == was && low == was)
                    {
                        kept.push((order[at].clone(), key));
                    }
                    continue;
                };
                // The lower level's tool.json default needs no saved override.
                if target == low_default {
                    lower.tool_permissions.remove(&key);
                } else {
                    lower.tool_permissions.insert(key, target);
                }
                changed |= target != low;
            }
            for (low_map, high_map, high_before) in [
                (
                    &mut lower.tool_exposure,
                    &upper.tool_exposure,
                    upper_before.map(|l| &l.tool_exposure),
                ),
                (
                    &mut lower.skill_exposure,
                    &upper.skill_exposure,
                    upper_before.map(|l| &l.skill_exposure),
                ),
            ] {
                let keys: std::collections::BTreeSet<String> = high_map
                    .keys()
                    .chain(high_before.into_iter().flat_map(BTreeMap::keys))
                    .chain(low_map.keys())
                    .cloned()
                    .collect();
                for key in keys {
                    let (high, low) = (exposure(high_map, &key), exposure(low_map, &key));
                    let target = if low > high {
                        high
                    } else {
                        if high_before
                            .map(|map| exposure(map, &key))
                            .is_some_and(|was| was < high && low == was)
                        {
                            kept.push((order[at].clone(), key));
                        }
                        continue;
                    };
                    let fallback = if key == "*" {
                        Exposure::Loaded
                    } else {
                        exposure(low_map, "*")
                    };
                    if target == fallback {
                        low_map.remove(&key);
                    } else {
                        low_map.insert(key, target);
                    }
                    changed = true;
                }
            }
            // Only explicit saved ability choices follow an upper level; an unset level
            // keeps following the manifest default and is capped when resolved.
            let keys: std::collections::BTreeSet<String> = upper
                .ability_exposure
                .keys()
                .chain(
                    upper_before
                        .into_iter()
                        .flat_map(|l| l.ability_exposure.keys()),
                )
                .chain(lower.ability_exposure.keys())
                .cloned()
                .collect();
            for key in keys {
                let Some(low) = lower
                    .ability_exposure
                    .get(&key)
                    .or_else(|| lower.ability_exposure.get("*"))
                    .copied()
                else {
                    continue;
                };
                let high = exposure(&upper.ability_exposure, &key);
                let high_was = upper_before.map(|l| exposure(&l.ability_exposure, &key));
                let target = if low > high {
                    high
                } else {
                    if high_was.is_some_and(|was| was < high && low == was) {
                        kept.push((order[at].clone(), key));
                    }
                    continue;
                };
                let fallback = if key == "*" {
                    None
                } else {
                    lower.ability_exposure.get("*").copied()
                }
                .or_else(|| {
                    ABILITY_DEFAULTS
                        .get()
                        .and_then(|defaults| defaults(&key, &lower_rungs))
                })
                .unwrap_or(Exposure::Off);
                if target == fallback {
                    lower.ability_exposure.remove(&key);
                } else {
                    lower.ability_exposure.insert(key, target);
                }
                changed = true;
            }
            let runtime_before = upper_before.map(|l| l.runtime.clone()).unwrap_or_default();
            let mut runtime_kept = Vec::new();
            changed |= lower
                .runtime
                .follow(&upper.runtime, &runtime_before, &mut runtime_kept);
            kept.extend(
                runtime_kept
                    .into_iter()
                    .map(|key| (order[at].clone(), format!("runtime.{key}"))),
            );
            if changed {
                lower.revision = lower.revision.saturating_add(1);
            }
        }
        kept
    }
    /// Switches outside access off on every level that `before` (the saved ladder) does not
    /// have: a new level copied from another one never starts with a way in.
    pub fn close_new_levels(&mut self, before: &Self) {
        for (id, level) in &mut self.levels {
            if !before.levels.contains_key(id) {
                level.outside_access = OutsideAccess::default();
            }
        }
    }
    /// Saves keep the ladder in order: a save is refused when it adds an out-of-order case
    /// that `before` (the saved ladder) did not have. Cases saved before this rule stay
    /// until an Operator fixes them, which can be done one level at a time.
    pub fn check_order(&self, before: &Self) -> Result<()> {
        let existing = before.order_problems().unwrap_or_default();
        match self
            .order_problems()?
            .into_iter()
            .find(|problem| !existing.contains(problem))
        {
            Some(problem) => bail!("{problem}"),
            None => Ok(()),
        }
    }
    pub fn effective(&self, id: &str) -> Result<CapabilityLevel> {
        self.validate()?;
        let position = self
            .order
            .iter()
            .position(|item| item == id)
            .ok_or_else(|| anyhow!("Capability level not found"))?;
        let mut result = self.levels[id].clone();
        result.ability_ceilings.clear();
        result.chain = self.order[..=position]
            .iter()
            .rev()
            .map(|level| {
                let at = self
                    .order
                    .iter()
                    .position(|item| item == level)
                    .unwrap_or(position);
                (
                    self.order[at..].to_vec(),
                    self.levels[level].tool_permissions.clone(),
                )
            })
            .collect();
        result.ability_chain = self.order[..=position]
            .iter()
            .rev()
            .map(|level| {
                let at = self
                    .order
                    .iter()
                    .position(|item| item == level)
                    .unwrap_or(position);
                (
                    self.order[at..].to_vec(),
                    self.levels[level].ability_permissions.clone(),
                )
            })
            .collect();
        for upper_id in &self.order[..position] {
            let upper = &self.levels[upper_id];
            meet_permissions(
                &mut result.ability_permissions,
                &upper.ability_permissions,
                Permission::Auto,
            );
            meet_permissions(
                &mut result.tool_permissions,
                &upper.tool_permissions,
                Permission::Auto,
            );
            meet_exposure(&mut result.ability_ceilings, &upper.ability_exposure);
            meet_exposure(&mut result.tool_exposure, &upper.tool_exposure);
            meet_exposure(&mut result.skill_exposure, &upper.skill_exposure);
            result.runtime = result.runtime.meet(&upper.runtime);
        }
        Ok(result)
    }
}
pub fn membership_level(membership: Option<&Value>, relationship: Relationship) -> Result<String> {
    // A named level never appoints an Operator; the membership authority does.
    if relationship == Relationship::Owner
        || membership.is_some_and(|v| {
            v["agent_administrator"] == true && relationship == Relationship::Member
        })
    {
        return Ok("operator".into());
    }
    if let Some(id) = membership.and_then(|v| v.get("capability_level_id")) {
        let id = id
            .as_str()
            .ok_or_else(|| anyhow!("Invalid membership level"))?;
        if !access::valid_id(id) || id == "operator" || id == "administrator" {
            bail!("Invalid membership level");
        }
        return Ok(id.into());
    }
    Ok(match relationship {
        Relationship::Owner => "operator",
        Relationship::Member => "member",
        Relationship::Caller | Relationship::Revoked => "visitor",
    }
    .into())
}
impl<C: RecordCodec> Repository<'_, C> {
    pub async fn capability_levels(&self, agent: &str) -> Result<CapabilityLevels> {
        let view = self.for_agent(agent).await?;
        let blob: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
            .bind(agent)
            .fetch_one(view.agent_pool)
            .await?;
        CapabilityLevels::from_metadata(&self.unseal_agent(&blob)?)
    }
    pub async fn save_capability_level(
        &self,
        agent: &str,
        mut level: CapabilityLevel,
        expected: u64,
    ) -> Result<CapabilityLevels> {
        level.validate()?;
        level.runtime.validate()?;
        // Retired fields, as `from_metadata` drops them on read.
        level.ability_permissions.clear();
        level.tool_permissions.remove("*");
        let view = self.for_agent(agent).await?;
        let mut tx = view.agent_pool.begin().await?;
        // Take the writer lock before reading either the catalog or record revision.
        sqlx::query("UPDATE agents SET revision=revision WHERE id=?")
            .bind(agent)
            .execute(&mut *tx)
            .await?;
        let row = sqlx::query("SELECT metadata,revision FROM agents WHERE id=?")
            .bind(agent)
            .fetch_one(&mut *tx)
            .await?;
        let mut metadata = self.unseal_agent(&row.get::<Vec<u8>, _>("metadata"))?;
        let mut levels = CapabilityLevels::from_metadata(&metadata)?;
        if levels.revision != expected {
            bail!("Capability levels revision changed");
        }
        if let Some(old) = levels.levels.get(&level.id) {
            if level.revision != old.revision {
                bail!("Capability level revision changed");
            }
            level.revision = old
                .revision
                .checked_add(1)
                .ok_or_else(|| anyhow!("Level revision overflow"))?;
        } else if level.revision != 1 || levels.levels.len() >= 64 {
            bail!("Invalid new capability level");
        }
        levels.revision = expected
            .checked_add(1)
            .ok_or_else(|| anyhow!("Level revision overflow"))?;
        if !levels.levels.contains_key(&level.id) {
            let before = levels.order.len() - 1;
            levels.order.insert(before, level.id.clone());
        }
        let before = levels.clone();
        levels.levels.insert(level.id.clone(), level.clone());
        levels.close_new_levels(&before);
        // Levels below follow this one, so turning something off here is not refused.
        levels.follow_upper(&before, &level.id);
        levels.check_order(&before)?;
        // The agent-wide tool and ability maps (the Abilities page's agent ceiling, saved by
        // `set_agent_permissions` and read by live access) are their own record: a level save
        // keeps them. Removing them here turned tools the owner had switched off back on (#737).
        if !metadata.is_object() {
            bail!("Invalid agent metadata");
        }
        metadata["capability_levels"] = serde_json::to_value(&levels)?;
        sqlx::query("UPDATE agents SET metadata=?,revision=revision+1,updated_at=strftime('%s','now') WHERE id=?")
            .bind(self.seal_agent(&metadata)?).bind(agent).execute(&mut *tx).await?;
        // The agent-owned audit receipt commits with its policy, not in another tenant's DB.
        let receipt = json!({"agent_id":agent,"actor_id":self.current_user_id(),"level_id":level.id,"revision":levels.revision});
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(format!(
                "agent:{agent}:capability_audit:{}",
                levels.revision
            ))
            .bind(self.seal_agent(&receipt)?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(levels)
    }
    pub async fn assign_capability_level(
        &self,
        actor: &str,
        user: &str,
        agent: &str,
        level: &str,
        expected: u64,
    ) -> Result<Value> {
        validate_level_id(level)?;
        if level == "operator" || level == "administrator" {
            bail!("Use explicit Operator appointment");
        }
        let owner = self.agent_owner(agent).await?;
        let (group, target) = self.account_in_its_group(user).await?;
        let target = target.ok_or_else(|| anyhow!("Account not found"))?;
        let mut tx = self.agent_pool.begin().await?;
        sqlx::query("UPDATE agents SET revision=revision WHERE id=?")
            .bind(agent)
            .execute(&mut *tx)
            .await?;
        let metadata: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
            .bind(agent)
            .fetch_one(&mut *tx)
            .await?;
        let levels = CapabilityLevels::from_metadata(&self.unseal_agent(&metadata)?)?;
        if !levels.levels.contains_key(level) {
            bail!("Capability level not found");
        }
        let account = self
            .account_by_id(actor)
            .await?
            .ok_or_else(|| anyhow!("Actor not found"))?;
        let actor_blob: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT value FROM agent_memberships WHERE user_id=? AND agent_id=?",
        )
        .bind(actor)
        .bind(agent)
        .fetch_optional(&mut *tx)
        .await?;
        let delegated = actor_blob
            .as_ref()
            .map(|b| self.unseal_agent(b))
            .transpose()?
            .is_some_and(|v| v["relationship"] == "member" && v["agent_administrator"] == true);
        if !access::Principal::from_account(&account)?.active()
            || !(actor == owner || delegated)
            || owner == user
        {
            bail!("Agent Operator required; owner is protected");
        }
        let blob: Vec<u8> = sqlx::query_scalar(
            "SELECT value FROM agent_memberships WHERE user_id=? AND agent_id=?",
        )
        .bind(user)
        .bind(agent)
        .fetch_one(&mut *tx)
        .await?;
        self.check_may_be_given(&mut tx, agent, &group, &target, false)
            .await?;
        let mut membership = self.unseal_agent(&blob)?;
        if membership["revision"] != expected
            || membership["relationship"] == "revoked"
            || membership["agent_administrator"] == true
        {
            bail!("Membership changed; remove Operator appointment explicitly");
        }
        membership["revision"] = json!(expected
            .checked_add(1)
            .ok_or_else(|| anyhow!("Membership revision overflow"))?);
        membership["capability_level_id"] = json!(level);
        sqlx::query("UPDATE agent_memberships SET value=? WHERE user_id=? AND agent_id=?")
            .bind(self.seal_agent(&membership)?)
            .bind(user)
            .bind(agent)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE agents SET revision=revision+1 WHERE id=?")
            .bind(agent)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)").bind(format!("agent:{agent}:membership_audit:{}",uuid::Uuid::new_v4()))
            .bind(self.seal_agent(&json!({"actor_id":actor,"user_id":user,"level_id":level,"revision":membership["revision"]}))?).execute(&mut *tx).await?;
        tx.commit().await?;
        self.list_membership_change(
            &json!({"agent_id":agent,"user_id":user,"actor_id":actor,"level_id":level,
            "relationship":membership["relationship"],"revision":membership["revision"]}),
        )
        .await;
        Ok(membership)
    }
}

pub fn validate_level_id(level: &str) -> Result<()> {
    if !crate::valid_id(level) {
        bail!("Invalid capability level");
    }
    Ok(())
}
