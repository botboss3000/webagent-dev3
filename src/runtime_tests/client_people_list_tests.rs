//! Who signs up or signs in at an agent with accounts of its own is on its People list, so the
//! owner can find and block them (docs/account-databases.md, "Groups for clients").
use super::account_groups_tests::{me, post, with_client, CLIENT};
use super::*;
use crate::plus_tier_moved_tests::{call, sign_in_as};
use webagent_access_host_storage::AccessPolicyStore;

const WORDS: &str = concat!("words of ", "the client");
const SECOND: &str = "second-agent";

/// The entry of `user` on the People list of `agent`, as its owner reads it.
async fn listed(app: &App, owner: &str, agent: &str, user: &str) -> Option<Value> {
    let path = format!("/api/v3/agents/{agent}/members");
    let (status, body) = call(app, "GET", &path, owner, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut members = body["members"].as_array().unwrap().iter();
    members.find(|one| one["user_id"] == user).cloned()
}
async fn block(app: &App, owner: &str, agent: &str, member: &Value) -> StatusCode {
    let body = json!({"user_id":member["user_id"],"blocked":true,
        "expected_revision":member["revision"]});
    let path = format!("/api/v3/agents/{agent}/members");
    call(app, "PUT", &path, owner, body).await.0
}
async fn sign(app: &App, path: &str, agent: &str) -> super::account_groups_tests::Answer {
    let body = json!({"username":"ana","password":WORDS,"agent":agent});
    post(app, path, "", body).await
}
async fn admitted(app: &App, user: &str, agent: &str) -> bool {
    app.store.live_access(user, agent).await.unwrap().admitted()
}

#[tokio::test]
async fn who_signs_up_or_in_is_listed_and_can_be_blocked() {
    let (_root, app, group) = with_client().await;
    let owner = sign_in_as(&app, "admin").await;
    admin_agent(&app, SECOND).await;
    let open = json!({"visitor_access":true,"share_link":true});
    set_member_access(&app, SECOND, open).await;
    let view = app.store.for_agent(SECOND).await.unwrap();
    sqlx::query("UPDATE agents SET accounts_id=?,revision=revision+1 WHERE id=?")
        .bind(group.as_str())
        .bind(SECOND)
        .execute(&view.agent_pool)
        .await
        .unwrap();

    let made = sign(&app, "/auth/register", CLIENT).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    let ana = me(&app, &made.cookie.unwrap()).await.body["user_id"].clone();
    let ana = ana.as_str().unwrap();
    let entry = listed(&app, &owner, CLIENT, ana).await;
    let entry = entry.expect("who signed up is on the People list");
    assert_eq!(entry["username"], "ana");
    assert_eq!(entry["access_origin"], "app_login");

    // At another agent with the same accounts from the first sign-in there on.
    assert!(listed(&app, &owner, SECOND, ana).await.is_none());
    let back = sign(&app, "/auth/login", SECOND).await;
    assert_eq!(back.status, StatusCode::OK, "{}", back.body);
    assert!(listed(&app, &owner, SECOND, ana).await.is_some());

    // Blocked at one agent and not the other; signing in again leaves the block as it is.
    assert_eq!(block(&app, &owner, CLIENT, &entry).await, StatusCode::OK);
    assert!(!admitted(&app, ana, CLIENT).await && admitted(&app, ana, SECOND).await);
    sign(&app, "/auth/login", CLIENT).await;
    assert!(!admitted(&app, ana, CLIENT).await);
}
