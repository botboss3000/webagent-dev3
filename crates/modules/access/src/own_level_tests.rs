//! Own-browser permissions across the ladder: a level that saved none keeps the stricter of
//! its own server permission and the own-browser ceiling (docs/roadmap/browser-control-merge.md).
use crate::{capabilities::CapabilityLevels, Permission};
use Permission::{Ask, Auto, Off};

fn save(levels: &mut CapabilityLevels, level: &str, id: &str, permission: Permission) {
    levels
        .levels
        .get_mut(level)
        .unwrap()
        .tool_permissions
        .insert(id.into(), permission);
}

/// The own-browser permission a member gets for `tool`.
fn member_own(levels: &CapabilityLevels, tool: &str) -> Permission {
    levels
        .effective("member")
        .unwrap()
        .for_own_browser(tool, &format!("own_{tool}"))
        .tool_permission(tool)
}

#[test]
fn an_unsaved_level_never_gains_from_an_own_level_saved_above_it() {
    for (tool, member_server, expected) in [
        ("browser_test", Auto, Off),
        ("browser_input", Auto, Ask),
        ("browser_read", Ask, Ask),
        ("browser_test", Off, Off),
        ("browser_read", Off, Off),
    ] {
        let mut levels = CapabilityLevels::default();
        for level in ["operator", "member", "visitor"] {
            save(&mut levels, level, tool, Auto);
        }
        save(&mut levels, "member", tool, member_server);
        save(&mut levels, "operator", &format!("own_{tool}"), Auto);
        assert_eq!(
            member_own(&levels, tool),
            expected,
            "{tool} {member_server:?}"
        );
        let operator = levels
            .effective("operator")
            .unwrap()
            .for_own_browser(tool, &format!("own_{tool}"))
            .tool_permission(tool);
        assert_eq!(operator, Auto, "the level that saved it gets it");
    }
}

#[test]
fn an_own_level_saved_on_one_level_alone_is_in_order() {
    let mut levels = CapabilityLevels::default();
    save(&mut levels, "operator", "own_browser_input", Ask);
    assert!(levels.order_problems().unwrap().is_empty());
    // A lower level saved above the upper level's own permission is out of order.
    save(&mut levels, "member", "own_browser_input", Auto);
    assert!(!levels.order_problems().unwrap().is_empty());
}
