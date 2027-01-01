//! What each ability declares about access, as tools declare theirs in `<tool>.tool.json`: its
//! manifest's `default_policy` availability by built-in role, `owner_tier` (the app tiers
//! whose owners' agents may have it) and `role_access` (the built-in roles that may ever
//! have it). Read once per process from the same abilities folder as the tool definitions.
//! A capability level with no saved ability availability uses the manifest default for its
//! role; an ability with no declared default is off. A manifest without `owner_tier` grants
//! no tier and is reported. A listed tier also grants every tier ranked above it in the
//! policy's `tier_order` (a tier gets what any tier below it gets), so a new tier needs no
//! manifest change.
use crate::tool_definitions::ROLES;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};
use webagent_access::{capabilities::Exposure, ADMINISTRATOR_TIER};

/// The group whose abilities only an administrator owner and caller may use.
pub const ADMINISTRATOR_GROUP: &str = "Administrator";

/// The lowest tier whose owners' agents get the built-in Base ability, which has no manifest;
/// every tier ranked above it gets Base too.
pub const BUILT_IN_TIER: &str = webagent_access::FREE_TIER;

/// One ability's declared access.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AbilityAccess {
    pub default_policy: BTreeMap<String, Exposure>,
    /// Tiers whose owners' agents may have this ability, with every tier ranked above them;
    /// empty grants none.
    pub owner_tier: Vec<String>,
    /// Built-in roles that may ever have this ability; `None` means every role. A hard
    /// limit: no level setting widens it.
    pub role_access: Option<Vec<String>>,
    /// Which agents may ever have this ability ([`AGENTS`]); `None` means every agent.
    /// Narrows `role_access`; no setting widens it.
    pub agent_access: Option<Vec<String>>,
    /// In the Administrator group: hard-coded to administrators, whatever `owner_tier` says.
    pub administrator: bool,
}

impl AbilityAccess {
    /// The default availability for the first of `rungs` (a level, then the levels below
    /// it) this ability names; `None` when it names none.
    #[must_use]
    pub fn default_for(&self, rungs: &[String]) -> Option<Exposure> {
        rungs
            .iter()
            .find_map(|rung| self.default_policy.get(rung))
            .copied()
    }

    /// Whether an agent whose owner holds `owner_tiers` (the owner's tier first, then every
    /// tier ranked below it) may use this ability for a caller on `caller_tier`: it may when
    /// the ability lists any of them. Administrator abilities need both on the administrator
    /// tier itself, whatever the ranking.
    #[must_use]
    pub fn allows(&self, owner_tiers: &[String], caller_tier: &str) -> bool {
        if self.administrator {
            owner_tiers.first().map(String::as_str) == Some(ADMINISTRATOR_TIER)
                && caller_tier == ADMINISTRATOR_TIER
        } else {
            self.owner_tier
                .iter()
                .any(|tier| owner_tiers.contains(tier))
        }
    }
}

/// Declared access by ability, and manifests that are missing or wrong.
#[derive(Debug, Default)]
pub struct Registry {
    pub abilities: BTreeMap<String, AbilityAccess>,
    pub problems: Vec<String>,
}

/// Read every ability under `root` (`<Group>/<ability>/<ability>.json`).
#[must_use]
pub fn load_all(root: &Path) -> Registry {
    let mut registry = Registry::default();
    let mut groups = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .collect::<Vec<_>>();
    groups.sort_by_key(fs::DirEntry::file_name);
    for group in groups {
        let administrator = group.file_name() == ADMINISTRATOR_GROUP;
        for ability in fs::read_dir(group.path()).into_iter().flatten().flatten() {
            let folder = ability.path();
            let id = ability.file_name().to_string_lossy().into_owned();
            let Ok(bytes) = fs::read(folder.join(format!("{id}.json"))) else {
                continue;
            };
            let declared = serde_json::from_slice::<Value>(&bytes)
                .map_err(|_| "unreadable manifest".to_owned())
                .and_then(|manifest| {
                    Ok((
                        defaults(&manifest["default_policy"])?,
                        tiers(&manifest["owner_tier"])?,
                        roles(&manifest["role_access"])?,
                        agents(&manifest["agent_access"])?,
                    ))
                });
            let (default_policy, owner_tier, role_access, agent_access) = match declared {
                Ok(declared) => declared,
                Err(reason) => {
                    registry.problems.push(format!("{id}: {reason}"));
                    continue;
                }
            };
            if administrator && owner_tier != [ADMINISTRATOR_TIER] {
                registry.problems.push(format!(
                    "{id}: owner_tier must be [\"{ADMINISTRATOR_TIER}\"]"
                ));
            }
            // Administrator-only abilities live in the Administrator group, whose code check
            // also needs an administrator caller; elsewhere such a list is refused.
            if !administrator
                && !owner_tier.is_empty()
                && owner_tier.iter().all(|tier| tier == ADMINISTRATOR_TIER)
            {
                registry.problems.push(format!(
                    "{id}: only Administrator-group abilities may name only \"{ADMINISTRATOR_TIER}\""
                ));
                continue;
            }
            registry.abilities.insert(
                id,
                AbilityAccess {
                    default_policy,
                    owner_tier,
                    role_access,
                    agent_access,
                    administrator,
                },
            );
        }
    }
    registry
}

/// `default_policy`: absent, or an object of known roles to `loaded` or `off` availability.
fn defaults(value: &Value) -> Result<BTreeMap<String, Exposure>, String> {
    if value.is_null() {
        return Ok(BTreeMap::new());
    }
    let roles = value
        .as_object()
        .ok_or("default_policy must be an object")?;
    let mut defaults = BTreeMap::new();
    for (role, exposure) in roles {
        if !ROLES.contains(&role.as_str()) {
            return Err(format!("default_policy names an unknown role: {role}"));
        }
        let exposure = match exposure.as_str() {
            Some("loaded") => Exposure::Loaded,
            Some("off") => Exposure::Off,
            _ => return Err("default_policy values are loaded or off".into()),
        };
        defaults.insert(role.clone(), exposure);
    }
    Ok(defaults)
}

/// `owner_tier`: a required list of tier IDs.
pub fn tiers(value: &Value) -> Result<Vec<String>, String> {
    let tiers = value
        .as_array()
        .ok_or("owner_tier must list the tiers that may have it")?;
    tiers
        .iter()
        .map(|tier| {
            tier.as_str()
                .filter(|tier| webagent_access::valid_id(tier))
                .map(str::to_owned)
                .ok_or_else(|| format!("owner_tier names an invalid tier: {tier}"))
        })
        .collect()
}

/// `role_access`: absent (every role), or a non-empty list of built-in roles.
pub fn roles(value: &Value) -> Result<Option<Vec<String>>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let roles = value
        .as_array()
        .filter(|roles| !roles.is_empty())
        .ok_or("role_access must list at least one role")?;
    roles
        .iter()
        .map(|role| {
            role.as_str()
                .filter(|role| ROLES.contains(role))
                .map(str::to_owned)
                .ok_or_else(|| format!("role_access names an unknown role: {role}"))
        })
        .collect::<Result<_, _>>()
        .map(Some)
}

/// What `agent_access` may list: `own`, an agent the caller owns (an operator, invited or not, is
/// not its owner; an agent the app made itself is nobody's), and `app`, the app's own agent.
pub const AGENTS: &[&str] = &["own", "app"];

/// `agent_access`: absent (every agent), or a non-empty list of [`AGENTS`].
pub fn agents(value: &Value) -> Result<Option<Vec<String>>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let list = value
        .as_array()
        .filter(|list| !list.is_empty())
        .ok_or("agent_access must list own, app or both")?;
    list.iter()
        .map(|agent| {
            agent
                .as_str()
                .filter(|agent| AGENTS.contains(agent))
                .map(str::to_owned)
                .ok_or_else(|| format!("agent_access names an unknown agent: {agent}"))
        })
        .collect::<Result<_, _>>()
        .map(Some)
}

/// Whether an `agent_access` list admits an agent the caller owns (`own`) or the app's (`app`).
#[must_use]
pub fn agent_admitted(list: Option<&Vec<String>>, own: bool, app: bool) -> bool {
    list.is_none_or(|list| {
        list.iter()
            .any(|agent| (agent == "own" && own) || (agent == "app" && app))
    })
}

/// The registry of the abilities root it was read from. Each root is read once and kept, as
/// callers hold `'static` references; publishes and live edits are rare.
static LOADED: Mutex<Option<(Option<PathBuf>, &'static Registry)>> = Mutex::new(None);

/// Process-wide registry from the current abilities root (`tool_definitions::root`), read
/// again when that root changes, so a publish or live ability edit applies without a restart.
pub fn registry() -> &'static Registry {
    let root = crate::tool_definitions::root();
    let mut held = LOADED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((read_from, loaded)) = held.as_ref() {
        if *read_from == root {
            return loaded;
        }
    }
    let loaded: &'static Registry =
        Box::leak(Box::new(root.as_deref().map(load_all).unwrap_or_default()));
    *held = Some((root, loaded));
    loaded
}

/// An ability's declared default availability for a level's rungs.
pub fn default_for(id: &str, rungs: &[String]) -> Option<Exposure> {
    registry().abilities.get(id)?.default_for(rungs)
}

/// Every manifest ability's default availability for a level's rungs; an ability that
/// declares no default for them is off.
pub fn default_map(rungs: &[String]) -> BTreeMap<String, Exposure> {
    registry()
        .abilities
        .iter()
        .map(|(id, ability)| {
            (
                id.clone(),
                ability.default_for(rungs).unwrap_or(Exposure::Off),
            )
        })
        .collect()
}

/// Whether ability `id` works on an agent whose owner holds `owner_tiers` for a caller on
/// `caller_tier` (installed into the access layer). Unknown abilities never do.
pub fn ability_allows(id: &str, owner_tiers: &[String], caller_tier: &str) -> bool {
    // Built-in Base has no manifest; it is a normal ability for every signed-in tier.
    if id == webagent_access::BUILT_IN_ABILITY {
        return owner_tiers.iter().any(|tier| tier == BUILT_IN_TIER);
    }
    registry()
        .abilities
        .get(id)
        .is_some_and(|ability| ability.allows(owner_tiers, caller_tier))
}

/// The built-in role a capability level counts as: the first built-in role among its
/// rungs (it, then the levels below it); a level below every built-in role is a visitor.
#[must_use]
pub fn built_in_role(rungs: &[String]) -> &'static str {
    rungs
        .iter()
        .find_map(|rung| ROLES.iter().find(|role| **role == rung.as_str()))
        .copied()
        .unwrap_or("visitor")
}

/// Whether ability `id`'s `role_access` admits a level with these rungs. Abilities
/// without a manifest (built-in Base) and without a list admit every role.
pub fn ability_role_allows(id: &str, rungs: &[String]) -> bool {
    let role = built_in_role(rungs);
    registry()
        .abilities
        .get(id)
        .and_then(|ability| ability.role_access.as_ref())
        .is_none_or(|roles| roles.iter().any(|allowed| allowed == role))
}

/// Whether ability `id`'s `agent_access` admits this agent (installed into the access layer).
pub fn ability_agent_allows(id: &str, own: bool, app: bool) -> bool {
    let ability = registry().abilities.get(id);
    agent_admitted(
        ability.and_then(|ability| ability.agent_access.as_ref()),
        own,
        app,
    )
}

/// Whether ability `id` is in the Administrator group (installed into the access layer).
pub fn administrator_ability(id: &str) -> bool {
    registry()
        .abilities
        .get(id)
        .is_some_and(|ability| ability.administrator)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn agent_access_narrows_to_the_owners_and_the_apps_agent() {
        let parsed = |value| agents(&value);
        assert_eq!(parsed(Value::Null).unwrap(), None);
        for bad in [
            serde_json::json!([]),
            serde_json::json!("own"),
            serde_json::json!(["operator"]),
        ] {
            assert!(parsed(bad).is_err());
        }
        let both = parsed(serde_json::json!(["own", "app"])).unwrap();
        let own = parsed(serde_json::json!(["own"])).unwrap();
        assert!(agent_admitted(None, false, false));
        assert!(agent_admitted(both.as_ref(), true, false));
        assert!(agent_admitted(both.as_ref(), false, true));
        assert!(!agent_admitted(both.as_ref(), false, false));
        assert!(!agent_admitted(own.as_ref(), false, true));
    }

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn manifests_declare_defaults_and_tiers() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        write(
            root,
            "Web/web_search/web_search.json",
            r#"{"default_policy":{"operator":"loaded","member":"off"},"owner_tier":["free"]}"#,
        );
        write(root, "Core/plain/plain.json", "{}");
        write(
            root,
            "Core/broken/broken.json",
            r#"{"default_policy":{"admin":"loaded"},"owner_tier":[]}"#,
        );
        write(
            root,
            "Administrator/shell/shell.json",
            r#"{"owner_tier":["free","administrator"]}"#,
        );
        write(
            root,
            "Web/admin_only/admin_only.json",
            r#"{"owner_tier":["administrator"]}"#,
        );
        let registry = load_all(root);
        let search = &registry.abilities["web_search"];
        let rungs = |names: &[&str]| {
            names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            search.default_for(&rungs(&["member", "visitor"])),
            Some(Exposure::Off)
        );
        assert_eq!(search.default_for(&rungs(&["visitor"])), None);
        assert!(search.allows(&rungs(&["free", "anonymous"]), "anonymous"));
        // Ranked above free: plus and administrator owners inherit it.
        assert!(search.allows(&rungs(&["plus", "free", "anonymous"]), "free"));
        assert!(search.allows(&rungs(&["administrator", "plus", "free"]), "administrator"));
        // Ranked below it, unknown (the lowest tier) or no tier at all: refused.
        assert!(!search.allows(&rungs(&["anonymous"]), "anonymous"));
        assert!(!search.allows(&[], "free"));
        // Missing and wrong lists are reported; the abilities stay closed.
        assert!(!registry.abilities.contains_key("plain"));
        assert!(!registry.abilities.contains_key("broken"));
        let shell = &registry.abilities["shell"];
        let admin = rungs(&["administrator", "plus", "free", "anonymous"]);
        assert!(shell.allows(&admin, "administrator"));
        assert!(!shell.allows(&admin, "free"));
        assert!(!shell.allows(&admin, "plus"));
        // Plus never reaches an Administrator ability, whatever its manifest lists.
        assert!(!shell.allows(&rungs(&["plus", "free", "anonymous"]), "administrator"));
        assert!(!shell.allows(&rungs(&["free", "anonymous"]), "administrator"));
        // Outside the Administrator group, an administrator-only list fails at load.
        assert!(!registry.abilities.contains_key("admin_only"));
        assert_eq!(registry.problems.len(), 4, "{:?}", registry.problems);
    }

    #[test]
    fn a_plus_only_ability_works_for_plus_and_above_and_never_below() {
        let root = tempfile::tempdir().unwrap();
        write(
            root.path(),
            "Developer/github/github.json",
            r#"{"owner_tier":["plus","administrator"]}"#,
        );
        let registry = load_all(root.path());
        let github = &registry.abilities["github"];
        let rungs = |names: &[&str]| {
            names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        assert!(github.allows(&rungs(&["plus", "free", "anonymous"]), "free"));
        assert!(github.allows(&rungs(&["administrator", "plus", "free"]), "plus"));
        assert!(!github.allows(&rungs(&["free", "anonymous"]), "plus"));
        assert!(!github.allows(&rungs(&["anonymous"]), "plus"));
    }

    /// The shipped Plus-only groups name `plus` as their lowest tier: Plus owners have them,
    /// Free owners do not.
    #[test]
    fn shipped_plus_only_groups_need_a_plus_owner() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../abilities");
        let registry = load_all(&root);
        let plus = ["plus", "free", "anonymous"].map(String::from);
        let free = ["free", "anonymous"].map(String::from);
        let mut seen = 0;
        for group in [
            "Commerce",
            "CRM",
            "Social",
            "Communication",
            "Productivity",
            "Developer",
            "Payments",
        ] {
            for ability in fs::read_dir(root.join(group)).unwrap().flatten() {
                let id = ability.file_name().to_string_lossy().into_owned();
                let Some(access) = registry.abilities.get(&id) else {
                    continue;
                };
                seen += 1;
                assert!(access.allows(&plus, "free"), "{group}/{id}");
                assert!(!access.allows(&free, "free"), "{group}/{id}");
            }
        }
        assert!(seen >= 7, "{seen}");
    }

    /// Release check: every shipped ability declares its tiers, and Administrator
    /// abilities exactly `["administrator"]`.
    #[test]
    fn shipped_manifests_declare_owner_tier() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../abilities");
        let registry = load_all(&root);
        assert!(registry.abilities.len() > 10);
        assert!(registry.problems.is_empty(), "{:?}", registry.problems);
        // A tool's own list may only narrow its ability's.
        for (id, ability) in &registry.abilities {
            for group in fs::read_dir(&root).unwrap().flatten() {
                let tools = group.path().join(id).join("tools");
                for tool in fs::read_dir(tools).into_iter().flatten().flatten() {
                    let Ok(bytes) =
                        fs::read(tool.path().join(crate::tool_definitions::definition_file(
                            &tool.file_name().to_string_lossy(),
                        )))
                    else {
                        continue;
                    };
                    let manifest: Value = serde_json::from_slice(&bytes).unwrap();
                    if manifest["owner_tier"].is_null() {
                        continue;
                    }
                    let own = tiers(&manifest["owner_tier"]).unwrap();
                    assert!(
                        own.iter().all(|tier| ability.owner_tier.contains(tier)),
                        "{id}/{:?} widens owner_tier",
                        tool.file_name()
                    );
                }
            }
        }
    }

    #[test]
    fn manifest_default_policy_accepts_only_loaded_and_off_and_absent_defaults_to_off() {
        let root = tempfile::tempdir().unwrap();
        write(
            root.path(),
            "Web/room/room.json",
            r#"{"default_policy":{"operator":"loaded","member":"off"},"owner_tier":["free"]}"#,
        );
        write(
            root.path(),
            "Web/plain/plain.json",
            r#"{"owner_tier":["free"]}"#,
        );
        write(
            root.path(),
            "Web/bad/bad.json",
            r#"{"default_policy":{"member":"allow"},"owner_tier":["free"]}"#,
        );
        write(
            root.path(),
            "Web/unknown/unknown.json",
            r#"{"default_policy":{"admin":"loaded"},"owner_tier":["free"]}"#,
        );
        write(
            root.path(),
            "Web/shape/shape.json",
            r#"{"default_policy":["loaded"],"owner_tier":["free"]}"#,
        );
        let registry = load_all(root.path());
        assert!(registry.abilities.contains_key("room"));
        assert!(registry.abilities.contains_key("plain"));
        assert!(registry.abilities["plain"].default_policy.is_empty());
        assert!(!registry.abilities.contains_key("bad"));
        assert!(!registry.abilities.contains_key("unknown"));
        assert!(!registry.abilities.contains_key("shape"));
        assert_eq!(registry.problems.len(), 3, "{:?}", registry.problems);
        assert!(registry
            .problems
            .iter()
            .any(|problem| problem.contains("default_policy values are loaded or off")));
        assert!(registry
            .problems
            .iter()
            .any(|problem| problem.contains("unknown role")));
        assert!(registry
            .problems
            .iter()
            .any(|problem| problem.contains("must be an object")));
        let room = &registry.abilities["room"];
        let rungs = |names: &[&str]| {
            names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            room.default_for(&rungs(&["operator", "member"])),
            Some(Exposure::Loaded)
        );
        assert_eq!(
            room.default_for(&rungs(&["member", "visitor"])),
            Some(Exposure::Off)
        );
        assert_eq!(room.default_for(&rungs(&["visitor"])), None);
    }
}
