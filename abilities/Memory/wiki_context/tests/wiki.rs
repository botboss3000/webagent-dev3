//! Tests for the Wiki argument validators shared by several tools.
use super::*;
#[test]
fn arguments_are_validated() {
    assert!(status_arg("public").is_err());
    assert!(tags_arg(&vec!["a".to_owned(); 21]).is_err());
    assert!(keywords_arg(&["x".repeat(61)]).is_err());
    assert!(title_arg("").is_err());
    assert!(body_arg(&"x".repeat(BODY_MAX_BYTES + 1)).is_err());
}

#[test]
/// #455: drafts and deleted articles show only to app administrators. An agent's owner or member
/// (not an app administrator) sees published articles only, which the old owner-or-member rule
/// did not.
fn drafts_show_only_to_app_administrators() {
    let published = serde_json::json!({"status":"published"});
    let draft = serde_json::json!({"status":"draft"});
    let deleted = serde_json::json!({"status":"published","deleted":true});
    assert!(visible_to(&published, false));
    assert!(!visible_to(&draft, false));
    assert!(visible_to(&draft, true));
    assert!(!visible_to(&deleted, true));
    assert!(!visible_to(&deleted, false));
}

#[test]
/// #455: the tool's viewer decision. An agent owner or member who is an ordinary account does not
/// see drafts (the old owner-or-member rule let them); an app administrator does.
fn only_app_administrators_see_internal_articles() {
    let principal = |role: &str, tier: &str| {
        webagent_access::Principal::from_account(&serde_json::json!({
            "user_id": format!("{role}_1"), "status": "active", "role": role,
            "tier_id": tier, "access_revision": 1
        }))
        .unwrap()
    };
    assert!(!sees_internal(&principal("user", "free")));
    assert!(sees_internal(&principal("administrator", "administrator")));
}
