//! Ladder behavior and malformed-order regression tests.
use crate::{
    capabilities::{membership_level, CapabilityLevels, Exposure},
    Permission, Relationship,
};
use serde_json::json;

#[test]
fn intermediate_ceiling_limits_every_lower_level_without_rewriting_configuration() {
    let mut levels = CapabilityLevels::default();
    for level in levels.levels.values_mut() {
        level
            .ability_permissions
            .insert("web_access".into(), Permission::Auto);
    }
    levels
        .levels
        .get_mut("member")
        .unwrap()
        .ability_permissions
        .insert("web_access".into(), Permission::Ask);
    levels
        .levels
        .get_mut("member")
        .unwrap()
        .tool_exposure
        .insert("web_search".into(), Exposure::Off);
    assert_eq!(
        levels
            .effective("visitor")
            .unwrap()
            .ability_permission("web_access"),
        Permission::Ask
    );
    assert_eq!(
        levels.effective("visitor").unwrap().tool_exposure["web_search"],
        Exposure::Off
    );
    assert_eq!(
        levels.levels["visitor"].ability_permission("web_access"),
        Permission::Auto
    );
    assert_eq!(
        levels
            .effective("operator")
            .unwrap()
            .ability_permission("web_access"),
        Permission::Auto
    );
}

#[test]
fn wildcard_is_ignored_and_exact_entries_intersect_across_the_ladder() {
    let mut levels = CapabilityLevels::default();
    levels
        .levels
        .get_mut("operator")
        .unwrap()
        .tool_permissions
        .insert("*".into(), Permission::Ask);
    levels
        .levels
        .get_mut("member")
        .unwrap()
        .tool_permissions
        .insert("file_write".into(), Permission::Off);
    let result = levels.effective("visitor").unwrap();
    // The retired wildcard no longer overrides tool defaults.
    assert_eq!(result.tool_permission("file_read"), Permission::Auto);
    assert_eq!(result.tool_permission("file_write"), Permission::Off);
}

#[test]
fn malformed_order_and_level_names_cannot_grant_operator_authority() {
    let mut levels = CapabilityLevels::default();
    levels.order.swap(0, 1);
    assert!(levels.effective("visitor").is_err());
    levels = CapabilityLevels::default();
    levels.order[1] = "operator".into();
    assert!(levels.validate().is_err());
    assert!(membership_level(
        Some(&json!({"capability_level_id":"operator"})),
        Relationship::Member
    )
    .is_err());
    assert_eq!(
        membership_level(
            Some(&json!({"agent_administrator":true})),
            Relationship::Member
        )
        .unwrap(),
        "operator"
    );
    for reserved in ["administrator", "base"] {
        let mut levels = CapabilityLevels::default();
        let mut level = levels.levels["member"].clone();
        level.id = reserved.into();
        levels.levels.insert(reserved.into(), level);
        levels.order.insert(1, reserved.into());
        assert!(levels.validate().is_err());
    }
}

#[test]
fn legacy_levels_receive_a_complete_bounded_order() {
    let mut old = serde_json::to_value(CapabilityLevels::default()).unwrap();
    old.as_object_mut().unwrap().remove("order");
    let mut admin = old["levels"]
        .as_object_mut()
        .unwrap()
        .remove("operator")
        .unwrap();
    admin["id"] = json!("administrator");
    old["levels"]["administrator"] = admin;
    let levels = CapabilityLevels::from_metadata(&json!({"capability_levels":old})).unwrap();
    assert_eq!(levels.order, vec!["operator", "member", "visitor"]);
}

#[test]
fn raising_an_ancestor_keeps_explicit_lower_restrictions() {
    let mut levels = CapabilityLevels::default();
    levels
        .levels
        .get_mut("operator")
        .unwrap()
        .tool_permissions
        .insert("file_write".into(), Permission::Off);
    levels
        .levels
        .get_mut("member")
        .unwrap()
        .tool_permissions
        .insert("file_write".into(), Permission::Ask);
    assert_eq!(
        levels
            .effective("visitor")
            .unwrap()
            .tool_permission("file_write"),
        Permission::Off
    );
    levels
        .levels
        .get_mut("operator")
        .unwrap()
        .tool_permissions
        .insert("file_write".into(), Permission::Auto);
    assert_eq!(
        levels
            .effective("visitor")
            .unwrap()
            .tool_permission("file_write"),
        Permission::Ask
    );
}

#[test]
fn abilities_follow_tool_json_and_legacy_grants_are_dropped() {
    // Unsaved levels, a legacy base map, and saved grants with a tool wildcard.
    let saved = json!({"capability_levels":{"revision":2,"order":["operator","member","visitor"],"levels":{
        "operator":{"id":"operator","name":"Operator","revision":1,"ability_permissions":{"web_access":"auto","terminal_control":"deny"},"tool_permissions":{"*":"auto","shell":"deny"}},
        "member":{"id":"member","name":"Member","revision":1,"ability_permissions":{"web_access":"auto"},"tool_permissions":{}},
        "visitor":{"id":"visitor","name":"Visitor","revision":1,"ability_permissions":{},"tool_permissions":{}}}}});
    for metadata in [
        json!({}),
        json!({"ability_permissions":{"codebase_admin":"auto","*":"auto"}}),
        saved,
    ] {
        let levels = CapabilityLevels::from_metadata(&metadata).unwrap();
        for id in ["operator", "member", "visitor"] {
            assert!(levels.levels[id].ability_permissions.is_empty(), "{id}");
            assert!(
                !levels.levels[id].tool_permissions.contains_key("*"),
                "{id}"
            );
            let level = levels.effective(id).unwrap();
            for ability in [
                "codebase_admin",
                "web_access",
                "new_plugin",
                "terminal_control",
            ] {
                assert_eq!(
                    level.ability_permission(ability),
                    Permission::Auto,
                    "{id} {ability}"
                );
            }
        }
    }
    // Specific tool overrides stay.
    let levels = CapabilityLevels::from_metadata(&json!({"capability_levels":{"revision":2,"order":["operator","member","visitor"],"levels":{
        "operator":{"id":"operator","name":"Operator","revision":1,"ability_permissions":{},"tool_permissions":{"*":"auto","shell":"deny"}},
        "member":{"id":"member","name":"Member","revision":1,"ability_permissions":{},"tool_permissions":{}},
        "visitor":{"id":"visitor","name":"Visitor","revision":1,"ability_permissions":{},"tool_permissions":{}}}}})).unwrap();
    assert_eq!(
        levels
            .effective("operator")
            .unwrap()
            .tool_permission("shell"),
        Permission::Off
    );
}

/// Only `fixture_` tools have definitions here, so other tests keep the legacy Auto.
/// Every test that needs tool defaults installs this same function (it is set once).
fn defaults(id: &str, rungs: &[String]) -> Option<Permission> {
    let access = match id {
        "fixture_write" => [("operator", Permission::Auto), ("member", Permission::Ask)].as_slice(),
        "fixture_read" => [("visitor", Permission::Auto)].as_slice(),
        _ => return None,
    };
    Some(
        rungs
            .iter()
            .find_map(|rung| {
                access
                    .iter()
                    .find(|(role, _)| role == rung)
                    .map(|(_, p)| *p)
            })
            .unwrap_or(Permission::Off),
    )
}

#[test]
fn defined_tools_fall_back_to_role_defaults_then_deny() {
    crate::capabilities::install_tool_defaults(defaults);
    let mut levels = CapabilityLevels::default();
    let mut trusted = levels.levels["member"].clone();
    trusted.id = "trusted".into();
    trusted.name = "Trusted".into();
    levels.levels.insert("trusted".into(), trusted);
    levels.order.insert(1, "trusted".into());
    let level = |levels: &CapabilityLevels, id: &str| levels.effective(id).unwrap();
    assert_eq!(
        level(&levels, "operator").tool_permission("fixture_write"),
        Permission::Auto
    );
    // A custom level without its own default takes the next rung down.
    assert_eq!(
        level(&levels, "trusted").tool_permission("fixture_write"),
        Permission::Ask
    );
    assert_eq!(
        level(&levels, "visitor").tool_permission("fixture_write"),
        Permission::Off
    );
    // Every level meets the levels above it, each at its own default.
    assert_eq!(
        level(&levels, "member").tool_permission("fixture_read"),
        Permission::Auto
    );
    levels
        .levels
        .get_mut("operator")
        .unwrap()
        .tool_permissions
        .insert("fixture_read".into(), Permission::Ask);
    assert_eq!(
        level(&levels, "visitor").tool_permission("fixture_read"),
        Permission::Ask
    );
    // A saved permission replaces the default; undefined tools keep Auto.
    levels
        .levels
        .get_mut("visitor")
        .unwrap()
        .tool_permissions
        .insert("fixture_write".into(), Permission::Auto);
    assert_eq!(
        level(&levels, "visitor").tool_permission("fixture_write"),
        Permission::Ask
    );
    assert_eq!(
        level(&levels, "visitor").tool_permission("unrelated"),
        Permission::Auto
    );
}

#[test]
fn saves_refuse_only_new_out_of_order_cases() {
    let mut levels = CapabilityLevels::default();
    for level in levels.levels.values_mut() {
        level
            .ability_permissions
            .insert("web_access".into(), Permission::Ask);
    }
    let ordered = levels.clone();
    levels.check_order(&ordered).unwrap();
    let raise = |levels: &mut CapabilityLevels, id: &str, key: &str, to: Permission| {
        levels
            .levels
            .get_mut(id)
            .unwrap()
            .ability_permissions
            .insert(key.into(), to);
    };
    raise(&mut levels, "visitor", "web_access", Permission::Auto);
    let error = levels.check_order(&ordered).unwrap_err().to_string();
    assert!(
        error.contains("Visitor") && error.contains("Member"),
        "{error}"
    );
    // Reads still clamp the out-of-order level instead of failing.
    assert_eq!(
        levels
            .effective("visitor")
            .unwrap()
            .ability_permission("web_access"),
        Permission::Ask
    );
    // An out-of-order ladder saved earlier: Operator denies what both lower levels allow.
    let mut legacy = ordered.clone();
    raise(&mut legacy, "operator", "web_access", Permission::Off);
    // Unrelated saves and step-by-step fixes from the bottom up go through.
    let mut next = legacy.clone();
    raise(&mut next, "operator", "notes", Permission::Auto);
    next.check_order(&legacy).unwrap();
    let mut fixed = legacy.clone();
    raise(&mut fixed, "visitor", "web_access", Permission::Off);
    fixed.check_order(&legacy).unwrap();
    // A new case is still refused.
    let mut worse = legacy.clone();
    raise(&mut worse, "operator", "browser", Permission::Off);
    assert!(worse.check_order(&legacy).is_err());
    levels
        .levels
        .get_mut("visitor")
        .unwrap()
        .tool_exposure
        .insert("web_search".into(), Exposure::Off);
    raise(&mut levels, "visitor", "web_access", Permission::Off);
    levels.check_order(&ordered).unwrap();
    levels
        .levels
        .get_mut("member")
        .unwrap()
        .skill_exposure
        .insert("notes".into(), Exposure::Off);
    assert!(levels.check_order(&ordered).is_err());
}

#[test]
fn lower_levels_follow_an_upper_level_off_and_back_on() {
    crate::capabilities::install_tool_defaults(defaults);
    let mut levels = CapabilityLevels::default();
    let set = |levels: &mut CapabilityLevels, id: &str, tool: &str, to: Permission| {
        let mut next = levels.clone();
        next.levels
            .get_mut(id)
            .unwrap()
            .tool_permissions
            .insert(tool.into(), to);
        next.follow_upper(levels, id);
        next.check_order(levels).unwrap();
        *levels = next;
    };
    let own = |levels: &CapabilityLevels, id: &str, tool: &str| {
        levels.levels[id].tool_permissions.get(tool).copied()
    };
    // Operator turns an undefined tool off: Member and Visitor follow instead of a refusal.
    set(&mut levels, "operator", "python", Permission::Off);
    assert_eq!(own(&levels, "member", "python"), Some(Permission::Off));
    assert_eq!(own(&levels, "visitor", "python"), Some(Permission::Off));
    assert_eq!(levels.levels["member"].revision, 2);
    // Back on: lower levels keep Off and are reported so the page can offer to update them.
    let mut next = levels.clone();
    next.levels
        .get_mut("operator")
        .unwrap()
        .tool_permissions
        .insert("python".into(), Permission::Ask);
    let kept = next.follow_upper(&levels, "operator");
    assert_eq!(kept, vec![("member".to_string(), "python".to_string())]);
    levels = next;
    assert_eq!(own(&levels, "member", "python"), Some(Permission::Off));
    assert_eq!(own(&levels, "visitor", "python"), Some(Permission::Off));
    // Visibility follows the same way, a skill off on Member and back on.
    let mut next = levels.clone();
    next.levels
        .get_mut("member")
        .unwrap()
        .skill_exposure
        .insert("notes".into(), Exposure::Off);
    next.follow_upper(&levels, "member");
    next.check_order(&levels).unwrap();
    assert_eq!(
        next.levels["visitor"].skill_exposure["notes"],
        Exposure::Off
    );
    let off = next.clone();
    next.levels
        .get_mut("member")
        .unwrap()
        .skill_exposure
        .insert("notes".into(), Exposure::OnRequest);
    let kept = next.follow_upper(&off, "member");
    assert_eq!(kept, vec![("visitor".to_string(), "notes".to_string())]);
    assert_eq!(
        next.levels["visitor"].skill_exposure["notes"],
        Exposure::Off
    );
    // Raising a lower level above the one over it is still refused.
    let mut raised = next.clone();
    raised
        .levels
        .get_mut("visitor")
        .unwrap()
        .skill_exposure
        .insert("notes".into(), Exposure::Loaded);
    raised.follow_upper(&next, "visitor");
    assert!(raised.check_order(&next).is_err());
}

fn ability_defaults(id: &str, rungs: &[String]) -> Option<Exposure> {
    let roles: &[(&str, Exposure)] = match id {
        "fixture_all" => &[
            ("operator", Exposure::Loaded),
            ("member", Exposure::Loaded),
            ("visitor", Exposure::Loaded),
        ],
        "fixture_operator" => &[("operator", Exposure::Loaded)],
        "fixture_roles" => &[
            ("operator", Exposure::Loaded),
            ("member", Exposure::Loaded),
            ("visitor", Exposure::Off),
        ],
        "fixture_request" => &[
            ("operator", Exposure::OnRequest),
            ("member", Exposure::OnRequest),
            ("visitor", Exposure::Off),
        ],
        _ => return None,
    };
    rungs.iter().find_map(|rung| {
        roles
            .iter()
            .find(|(role, _)| *role == rung)
            .map(|(_, exposure)| *exposure)
    })
}

fn ability_default_map(rungs: &[String]) -> std::collections::BTreeMap<String, Exposure> {
    [
        "fixture_all",
        "fixture_operator",
        "fixture_roles",
        "fixture_request",
    ]
    .into_iter()
    .map(|id| {
        (
            id.to_owned(),
            ability_defaults(id, rungs).unwrap_or(Exposure::Off),
        )
    })
    .collect()
}

fn install_ability_test_defaults() {
    crate::capabilities::install_ability_defaults(ability_defaults, ability_default_map);
}

#[test]
fn ability_availability_follows_manifest_defaults_for_the_level_role_and_base_stays_loaded() {
    install_ability_test_defaults();
    let mut levels = CapabilityLevels::default();
    let mut trusted = levels.levels["member"].clone();
    trusted.id = "trusted".into();
    trusted.name = "Trusted".into();
    trusted.revision = 1;
    levels.levels.insert("trusted".into(), trusted);
    levels.order.insert(1, "trusted".into());
    let availability = |levels: &CapabilityLevels, level: &str, id: &str| {
        levels.effective(level).unwrap().ability_availability(id)
    };
    // Base has no manifest and is always loaded, even on Visitor.
    assert_eq!(availability(&levels, "visitor", "base"), Exposure::Loaded);
    // An ability whose manifest names no role default is off everywhere.
    assert_eq!(availability(&levels, "operator", "unlisted"), Exposure::Off);
    // Each role's default applies independently.
    assert_eq!(
        availability(&levels, "operator", "fixture_operator"),
        Exposure::Loaded
    );
    assert_eq!(
        availability(&levels, "member", "fixture_operator"),
        Exposure::Off
    );
    assert_eq!(
        availability(&levels, "trusted", "fixture_operator"),
        Exposure::Off
    );
    assert_eq!(
        availability(&levels, "visitor", "fixture_operator"),
        Exposure::Off
    );
    // A custom level uses the first built-in rung the manifest names.
    assert_eq!(
        availability(&levels, "trusted", "fixture_roles"),
        Exposure::Loaded
    );
    assert_eq!(
        availability(&levels, "member", "fixture_roles"),
        Exposure::Loaded
    );
    assert_eq!(
        availability(&levels, "visitor", "fixture_roles"),
        Exposure::Off
    );
    // On-request defaults are available (not off).
    assert_eq!(
        availability(&levels, "operator", "fixture_request"),
        Exposure::OnRequest
    );
    assert!(levels
        .effective("operator")
        .unwrap()
        .ability_enabled("fixture_request"));
    assert!(!levels
        .effective("visitor")
        .unwrap()
        .ability_enabled("fixture_request"));
    // A level's saved choice overrides the manifest default.
    levels
        .levels
        .get_mut("member")
        .unwrap()
        .ability_exposure
        .insert("fixture_operator".into(), Exposure::Loaded);
    levels
        .levels
        .get_mut("member")
        .unwrap()
        .ability_exposure
        .insert("fixture_all".into(), Exposure::Off);
    assert_eq!(
        availability(&levels, "member", "fixture_operator"),
        Exposure::Loaded
    );
    assert_eq!(
        availability(&levels, "member", "fixture_all"),
        Exposure::Off
    );
    assert_eq!(
        availability(&levels, "visitor", "fixture_all"),
        Exposure::Off
    );
    // A saved Base choice never turns Base off.
    levels
        .levels
        .get_mut("operator")
        .unwrap()
        .ability_exposure
        .insert("base".into(), Exposure::Off);
    assert_eq!(availability(&levels, "operator", "base"), Exposure::Loaded);
    // The decorated visibility carries the same resolved map.
    let mut visibility = json!({
        "visibility": {"unrelated": "off"},
        "skill_visibility": {"codebase_admin": "loaded"}
    });
    levels
        .effective("member")
        .unwrap()
        .decorate_visibility(&mut visibility);
    assert_eq!(visibility["visibility"]["base"], "loaded");
    assert_eq!(visibility["visibility"]["fixture_operator"], "loaded");
    assert_eq!(visibility["visibility"]["fixture_all"], "off");
    assert_eq!(visibility["visibility"]["fixture_roles"], "loaded");
    assert_eq!(
        visibility["_capability_exposure"]["visibility"]["fixture_operator"],
        "loaded"
    );
    assert_eq!(
        visibility["skill_visibility"],
        json!({"codebase_admin": "loaded"})
    );
}

#[test]
fn upper_ability_off_caps_unset_lower_levels_without_rewriting_them() {
    install_ability_test_defaults();
    let mut levels = CapabilityLevels::default();
    levels
        .levels
        .get_mut("operator")
        .unwrap()
        .ability_exposure
        .insert("fixture_all".into(), Exposure::Off);
    // No saved lower choice: still in order, capped only when resolved, lower maps stay empty.
    assert!(
        levels.order_problems().unwrap().is_empty(),
        "{:?}",
        levels.order_problems()
    );
    assert_eq!(
        levels
            .effective("member")
            .unwrap()
            .ability_availability("fixture_all"),
        Exposure::Off
    );
    assert!(levels.levels["member"].ability_exposure.is_empty());
    assert!(levels
        .effective("member")
        .unwrap()
        .ability_exposure
        .is_empty());
    // An explicit lower choice above the upper off is out of order and refused on save.
    let before = levels.clone();
    let mut raised = levels.clone();
    raised
        .levels
        .get_mut("member")
        .unwrap()
        .ability_exposure
        .insert("fixture_all".into(), Exposure::Loaded);
    assert!(raised.order_problems().unwrap().iter().any(|problem| {
        problem.contains("Member")
            && problem.contains("Operator")
            && problem.contains("fixture_all")
    }));
    let error = raised.check_order(&before).unwrap_err().to_string();
    assert!(
        error.contains("Member") && error.contains("Operator") && error.contains("fixture_all"),
        "{error}"
    );
    // Reads still clamp the lowered level to the saved cap above it.
    assert_eq!(
        raised
            .effective("member")
            .unwrap()
            .ability_availability("fixture_all"),
        Exposure::Off
    );
    // A saved lower off is fine and caps the levels below it.
    let mut fixed = before.clone();
    fixed
        .levels
        .get_mut("operator")
        .unwrap()
        .ability_exposure
        .insert("fixture_all".into(), Exposure::Loaded);
    fixed
        .levels
        .get_mut("member")
        .unwrap()
        .ability_exposure
        .insert("fixture_all".into(), Exposure::Off);
    fixed.check_order(&before).unwrap();
    assert_eq!(
        fixed
            .effective("visitor")
            .unwrap()
            .ability_availability("fixture_all"),
        Exposure::Off
    );
}

#[test]
fn ability_override_saves_carry_lower_levels_down_but_never_back_on() {
    install_ability_test_defaults();
    let mut levels = CapabilityLevels::default();
    levels
        .levels
        .get_mut("member")
        .unwrap()
        .ability_exposure
        .insert("fixture_all".into(), Exposure::Loaded);
    levels
        .levels
        .get_mut("member")
        .unwrap()
        .ability_exposure
        .insert("fixture_operator".into(), Exposure::Off);
    levels
        .levels
        .get_mut("visitor")
        .unwrap()
        .ability_exposure
        .insert("fixture_all".into(), Exposure::Loaded);
    let mut off = levels.clone();
    off.levels
        .get_mut("operator")
        .unwrap()
        .ability_exposure
        .insert("fixture_all".into(), Exposure::Off);
    off.levels
        .get_mut("operator")
        .unwrap()
        .ability_exposure
        .insert("fixture_operator".into(), Exposure::Off);
    off.follow_upper(&levels, "operator");
    off.check_order(&levels).unwrap();
    // Explicit loaded choices follow the upper off down.
    assert_eq!(
        off.levels["member"].ability_exposure["fixture_all"],
        Exposure::Off
    );
    assert_eq!(
        off.levels["visitor"].ability_exposure["fixture_all"],
        Exposure::Off
    );
    // A Member already off stays off; Visitor has no explicit choice so it is not rewritten.
    assert_eq!(
        off.levels["member"].ability_exposure["fixture_operator"],
        Exposure::Off
    );
    assert!(!off.levels["visitor"]
        .ability_exposure
        .contains_key("fixture_operator"));
    assert!(off.levels["member"].revision > levels.levels["member"].revision);
    assert!(off.levels["visitor"].revision > levels.levels["visitor"].revision);
    // Back on: lower levels keep Off and are reported for the 'Update lower levels' offer.
    let mut on = off.clone();
    on.levels
        .get_mut("operator")
        .unwrap()
        .ability_exposure
        .insert("fixture_all".into(), Exposure::Loaded);
    on.levels
        .get_mut("operator")
        .unwrap()
        .ability_exposure
        .insert("fixture_operator".into(), Exposure::Loaded);
    let kept = on.follow_upper(&off, "operator");
    on.check_order(&off).unwrap();
    assert_eq!(
        kept,
        vec![
            ("member".to_string(), "fixture_all".to_string()),
            ("member".to_string(), "fixture_operator".to_string()),
        ]
    );
    assert_eq!(
        on.effective("member")
            .unwrap()
            .ability_availability("fixture_all"),
        Exposure::Off
    );
    assert_eq!(
        on.levels["member"].ability_exposure["fixture_operator"],
        Exposure::Off
    );
    // Visitor had no explicit choice, so its manifest default (none = off) still applies.
    assert!(!on.levels["visitor"]
        .ability_exposure
        .contains_key("fixture_operator"));
    assert_eq!(
        on.effective("visitor")
            .unwrap()
            .ability_availability("fixture_operator"),
        Exposure::Off
    );
}

#[test]
/// Issue Reporting follows the saved level choice alone (docs/issue-reporting.md): off at every
/// level until saved, on for exactly the levels saved on, and an upper level saved off holds the
/// levels below it off.
fn issue_reporting_follows_each_saved_level() {
    let on = |levels: &CapabilityLevels, id: &str| {
        levels
            .effective(id)
            .unwrap()
            .ability_enabled("issue_reporting")
    };
    let mut levels = CapabilityLevels::default();
    for id in ["operator", "member", "visitor"] {
        assert!(!on(&levels, id), "{id} starts off");
    }
    for id in ["operator", "member", "visitor"] {
        levels
            .levels
            .get_mut(id)
            .unwrap()
            .ability_exposure
            .insert("issue_reporting".into(), Exposure::Loaded);
    }
    for id in ["operator", "member", "visitor"] {
        assert!(on(&levels, id), "{id} saved on");
    }
    levels
        .levels
        .get_mut("visitor")
        .unwrap()
        .ability_exposure
        .insert("issue_reporting".into(), Exposure::Off);
    assert!(on(&levels, "member") && !on(&levels, "visitor"));
    levels
        .levels
        .get_mut("member")
        .unwrap()
        .ability_exposure
        .insert("issue_reporting".into(), Exposure::Off);
    levels
        .levels
        .get_mut("visitor")
        .unwrap()
        .ability_exposure
        .insert("issue_reporting".into(), Exposure::Loaded);
    assert!(on(&levels, "operator"));
    assert!(
        !on(&levels, "member") && !on(&levels, "visitor"),
        "member off holds visitor off"
    );
}
