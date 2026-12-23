//! Human escalation tests across the tool family.
use super::*;
#[test]
fn schemas_match_owned_tools() {
    let names: Vec<_> = crate::schemas(TOOLS)
        .iter()
        .map(|s| s["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names.len(), 4);
    assert!(names.iter().all(|n| owns(n)));
}

#[test]
/// Only the operator level (owner, appointed agent administrator) opens the staff tools: not an
/// app-login or invited member, a named member-level grant, a visitor or guest, or an unreadable
/// level.
fn staff_tools_need_the_operator_level() {
    use webagent_access::capabilities::membership_level;
    use webagent_access::Relationship;
    let level = |membership: Option<serde_json::Value>, relationship| {
        membership_level(membership.as_ref(), relationship).ok()
    };
    // Owner, and a member appointed agent administrator.
    assert!(staff_allowed(level(None, Relationship::Owner).as_deref()));
    let appointed = serde_json::json!({"agent_administrator": true});
    assert!(staff_allowed(
        level(Some(appointed), Relationship::Member).as_deref()
    ));
    // An app-login member, an invited plain member, a member with a saved named level.
    let app_login = serde_json::json!({"origin": "app_login", "capability_level_id": "member"});
    assert!(!staff_allowed(
        level(Some(app_login), Relationship::Member).as_deref()
    ));
    assert!(!staff_allowed(level(None, Relationship::Member).as_deref()));
    let named = serde_json::json!({"capability_level_id": "trusted_members"});
    assert!(!staff_allowed(
        level(Some(named), Relationship::Member).as_deref()
    ));
    // A visitor or guest, a revoked caller, and an unreadable level.
    assert!(!staff_allowed(level(None, Relationship::Caller).as_deref()));
    assert!(!staff_allowed(
        level(None, Relationship::Revoked).as_deref()
    ));
    assert!(!staff_allowed(None));
    // A refused caller is not told whether messages exist.
    assert!(!REFUSED.to_lowercase().contains("message"));
}
