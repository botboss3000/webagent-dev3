//! Knowledge file tests for helpers shared across the tool family.
use super::*;
#[test]
fn file_ids_are_bounded_hex() {
    assert!(file_id("../x").is_err());
    assert!(file_id("").is_err());
    assert_eq!(file_id("ab12").unwrap(), "ab12");
}

#[test]
/// Only the owner and an appointed agent administrator may change knowledge files: not an
/// app-login or invited member, a member with a named level, a visitor, a guest, or anyone whose
/// level cannot be read.
fn knowledge_writes_need_the_operator_level() {
    use webagent_access::capabilities::membership_level;
    use webagent_access::Relationship;
    let level = |membership: Option<serde_json::Value>, relationship| {
        membership_level(membership.as_ref(), relationship).ok()
    };
    assert!(writes_allowed(level(None, Relationship::Owner).as_deref()));
    let appointed = serde_json::json!({"agent_administrator": true});
    assert!(writes_allowed(
        level(Some(appointed), Relationship::Member).as_deref()
    ));
    let app_login = serde_json::json!({"origin": "app_login", "capability_level_id": "member"});
    assert!(!writes_allowed(
        level(Some(app_login), Relationship::Member).as_deref()
    ));
    assert!(!writes_allowed(
        level(None, Relationship::Member).as_deref()
    ));
    let named = serde_json::json!({"capability_level_id": "trusted_members"});
    assert!(!writes_allowed(
        level(Some(named), Relationship::Member).as_deref()
    ));
    assert!(!writes_allowed(
        level(None, Relationship::Caller).as_deref()
    ));
    assert!(!writes_allowed(
        level(None, Relationship::Revoked).as_deref()
    ));
    assert!(!writes_allowed(None));
}
