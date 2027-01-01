//! Work over several accounts while the record of one cannot be read (#984): the others are
//! served, and nothing takes the damaged one for an account that is gone.
use super::unreadable_account_tests::{damage, person, stored};
use super::*;
use crate::plus_tier_moved_tests::{call, sign_in_as};
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts_host::{AccountsStore, ListedAccount};
use webagent_notifications_host_storage::UserNotices;

const AGENT: &str = "shared_default";

async fn active(app: &App, name: &str) -> String {
    let id = person(&app.store, name).await;
    app.store
        .update_account_access(&id, 1, crate::access::AccountStatus::Active, "free")
        .await
        .unwrap();
    id
}

pub(super) async fn operator(app: &App, name: &str) -> String {
    let id = active(app, name).await;
    app.store
        .assign_agent_membership(
            "admin",
            &id,
            AGENT,
            crate::access::Relationship::Member,
            true,
            0,
        )
        .await
        .unwrap();
    id
}

async fn admin_call(app: &App, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let token = sign_in_as(app, "admin").await;
    call(app, method, &format!("/api/v3{path}"), &token, body).await
}

#[tokio::test]
async fn only_a_record_that_cannot_be_read_is_unreadable() {
    let (_root, app) = fixture().await;
    let (broken, whole) = (
        active(&app, "broken").await,
        active(&app, "whole-one").await,
    );
    damage(&app.store, &broken).await;
    let listed = |id: String| {
        let store = app.store.clone();
        async move { store.listed_account(&id).await }
    };
    assert_eq!(listed(broken).await.unwrap(), ListedAccount::Unreadable);
    assert_eq!(listed("nobody".into()).await.unwrap(), ListedAccount::Gone);
    let found = listed(whole.clone()).await.unwrap().whole().unwrap();
    assert_eq!(found["username"], "whole-one");
    // A database that does not answer says nothing about a record.
    app.store.accounts_pool.close().await;
    assert!(listed(whole).await.is_err());
}

#[tokio::test]
async fn the_lists_show_the_unreadable_account_by_its_id_and_everybody_else() {
    let (_root, app) = fixture().await;
    let (broken, whole) = (
        operator(&app, "broken").await,
        operator(&app, "whole-one").await,
    );
    let message = json!({"user_id":broken,"subject":"Hello","text":"Hello","reference":"one"});
    let sent = admin_call(&app, "POST", "/admin/messages", message).await;
    assert_eq!(sent.0, StatusCode::OK, "{}", sent.1);
    damage(&app.store, &broken).await;

    let (status, users) = admin_call(&app, "GET", "/admin/access/accounts", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{users}");
    assert_eq!(users["unreadable"], json!([broken]));
    let ids: Vec<&Value> = users["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|account| &account["user_id"])
        .collect();
    assert!(ids.contains(&&json!(whole)) && !ids.contains(&&json!(broken)));

    let path = format!("/agents/{AGENT}/members");
    let (status, page) = admin_call(&app, "GET", &path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let member = |id: &str| {
        let rows = page["members"].as_array().unwrap();
        rows.iter().find(|row| row["user_id"] == id).unwrap()
    };
    assert_eq!(member(&whole)["account_status"], "active");
    assert_eq!(member(&broken)["account_status"], "unreadable");
    assert_eq!(member(&broken)["access_origin"], "none");
    assert_eq!(member(&broken)["username"], Value::Null);

    let path = "/admin/messages?state=open";
    let (status, page) = admin_call(&app, "GET", path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let user = &page["conversations"][0]["user"];
    assert_eq!(user["id"], json!(broken));
    assert_eq!(user["unreadable"], true);
    assert_eq!(user["username"], Value::Null);
}

#[tokio::test]
async fn a_model_outage_is_told_to_everybody_who_can_be_read() {
    use webagent_models::health::{own_target, HealthReason};
    let (_root, app) = fixture().await;
    let (broken, whole) = (
        operator(&app, "broken").await,
        operator(&app, "whole-one").await,
    );
    let model = app.store.agent_model().await.unwrap()["model"]
        .as_str()
        .unwrap()
        .to_owned();
    let target = own_target("default-subscription", &model);
    let repo = app.store.models_repository();
    repo.record_model_failure(&target, HealthReason::QuotaExhausted, 1_000)
        .await
        .unwrap();
    app.store.sync_model_notices(1_000).await.unwrap();
    let rows = |user: String| {
        let store = app.store.clone();
        async move {
            let rows = store.models_repository().model_health_notices().await;
            let rows = rows.unwrap();
            rows.iter().filter(|row| row.user_id == user).count()
        }
    };
    assert_eq!(rows(broken.clone()).await, 1);
    damage(&app.store, &broken).await;
    let late = operator(&app, "late-one").await;
    app.store.sync_model_notices(1_100).await.unwrap();
    // Not taken for an account that is gone: its entry stays.
    assert_eq!(rows(broken).await, 1);
    for user in [whole, late] {
        let store = app.store.for_user(&user).await.unwrap();
        let notices = store.notices().await.unwrap();
        assert_eq!(notices["notices"].as_array().unwrap().len(), 1, "{user}");
    }
}

#[tokio::test]
async fn a_level_save_is_refused_before_anything_changes() {
    let (_root, app) = fixture().await;
    let broken = active(&app, "broken").await;
    let damaged = damage(&app.store, &broken).await;
    let before = app.store.read_access_policy().unwrap();
    let tier = before["tiers"]["free"].clone();
    let body = json!({"tier":tier,"expected_revision":tier["revision"]});
    let (status, answer) = admin_call(&app, "PUT", "/admin/access/tiers/free", body).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    let text = answer["error"].as_str().unwrap();
    assert!(
        text.starts_with("Nothing was saved.") && text.contains(&broken),
        "{text}"
    );
    assert_eq!(app.store.read_access_policy().unwrap(), before);
    assert_eq!(stored(&app.store, &broken).await, damaged);
}

/// The first administrator cannot be read: the background watches read as another one, and never
/// as an account that is no administrator.
#[cfg(feature = "administrator")]
#[tokio::test]
async fn the_watches_go_on_as_another_administrator() {
    use crate::api::host_admin::watch_administrator;
    let (_root, app) = fixture().await;
    active(&app, "a-member").await;
    damage(&app.store, "admin").await;
    assert!(watch_administrator(&app).await.is_err());
    let second = person(&app.store, "second-admin").await;
    app.store
        .update_account_access(
            &second,
            1,
            crate::access::AccountStatus::Active,
            "administrator",
        )
        .await
        .unwrap();
    assert_eq!(watch_administrator(&app).await.unwrap(), second);
}
