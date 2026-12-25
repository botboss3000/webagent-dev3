use crate::connections::listed;
use crate::store::{mark_stopped, unstopped};
use crate::tests::{Fixture, T0};
use crate::{end, stopped};
use serde_json::{json, Value};
use webagent_outside_agents::EndReason;
use webagent_person_requests::hold::release;

async fn shown(fixture: &Fixture, now: i64) -> Value {
    let person = fixture.store.for_user(&fixture.user).await.unwrap();
    listed(&person, now).await.unwrap()
}

#[tokio::test]
async fn the_list_names_the_client_the_agent_and_the_dates() {
    let f = Fixture::new().await;
    assert_eq!(
        shown(&f, T0).await,
        json!({"available":true,"more":false,"connections":[]})
    );
    let (tokens, connection) = f.connect(T0).await;
    let list = shown(&f, T0 + 1).await;
    let one = &list["connections"][0];
    assert_eq!(one["id"], connection.id.as_str());
    assert_eq!(one["name"], "Client");
    assert_eq!(one["host"], "client.example");
    assert_eq!(one["checked"], true);
    assert_eq!(one["way"], "mcp_agent");
    assert!(one["agent_name"].is_string());
    assert_eq!(one["created_at"], T0);
    assert_eq!(one["last_used_at"], T0);
    assert_eq!(one["expires_at"], connection.expires_at);
    assert!(one["paused"].is_null() && one["held"].is_null());
    let text = list.to_string();
    assert!(!text.contains(&tokens.access) && !text.contains(&tokens.refresh));

    // Nobody else sees it, an administrator neither.
    let admin = f.store.for_user("admin").await.unwrap();
    let others = listed(&admin, T0 + 1).await.unwrap();
    assert_eq!(others["connections"], json!([]));
}

#[tokio::test]
async fn a_paused_connection_says_why_and_an_ended_one_is_gone() {
    let f = Fixture::new().await;
    let (_, connection) = f.connect(T0).await;
    f.app_switch(false, 20);
    let list = shown(&f, T0 + 1).await;
    assert_eq!(list["available"], false);
    assert_eq!(list["connections"][0]["paused"], "app_off");
    assert!(list["connections"][0]["agent_name"].is_string());
    f.app_switch(true, 20);
    f.member_switch(false).await;
    let list = shown(&f, T0 + 1).await;
    assert_eq!(list["connections"][0]["paused"], "level_off");
    f.member_switch(true).await;
    // Its 30 days are over, though the minute pass has not written that yet.
    let over = shown(&f, connection.expires_at).await;
    assert_eq!(over["connections"], json!([]));
    // The account's password changed: looking at the list ends it.
    f.change_account(|account| account["generation"] = json!("another"))
        .await;
    assert_eq!(shown(&f, T0 + 1).await["connections"], json!([]));
    let left = unstopped(&f.store).await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].end_reason, EndReason::AccountChanged.as_str());
}

#[tokio::test]
async fn a_stopped_client_shows_its_request_until_it_may_continue() {
    let f = Fixture::new().await;
    let (_, connection) = f.connect(T0).await;
    let person = f.store.for_user(&f.user).await.unwrap();
    let chat = json!({"agent_id":connection.agent_id,
        "outside_agent":{"connection_id":connection.id}});
    stopped(&person, "chat", &chat, Vec::new()).await.unwrap();
    let held = shown(&f, T0 + 1).await["connections"][0]["held"].clone();
    assert_eq!(held["session_id"], "chat");
    let request = held["request_id"].as_str().unwrap();
    release(&person, request).await.unwrap();
    assert!(shown(&f, T0 + 1).await["connections"][0]["held"].is_null());
}

#[tokio::test]
async fn an_ended_connection_waits_until_its_work_is_marked_stopped() {
    let f = Fixture::new().await;
    let (_, connection) = f.connect(T0).await;
    // One that is open is never marked.
    mark_stopped(&f.store, &connection.id, T0).await.unwrap();
    assert!(unstopped(&f.store).await.unwrap().is_empty());
    let ended = end(&f.store, &connection.id, EndReason::Person, T0 + 1);
    assert!(ended.await.unwrap());
    let left = unstopped(&f.store).await.unwrap();
    assert_eq!(
        (left[0].id.as_str(), left[0].line_id.as_str()),
        (connection.id.as_str(), connection.line_id.as_str())
    );
    mark_stopped(&f.store, &connection.id, T0 + 2)
        .await
        .unwrap();
    assert!(unstopped(&f.store).await.unwrap().is_empty());
}

/// The statements of docs/restore-development.md for a restored backup.
#[tokio::test]
async fn the_restore_step_ends_every_connection_link_and_page() {
    let f = Fixture::new().await;
    f.connect(T0).await;
    f.connect(T0).await;
    let pool = &f.store.app_pool;
    sqlx::raw_sql(
        "INSERT INTO handover_links(token_hash,link_id,who,user_id,session_id,agent_id,\
         request_id,connection_id,created_at,expires_at) VALUES(x'01','l','account','u','s','a',\
         'r','c',1,4000000000);\
         INSERT INTO handover_pages(token_hash,user_id,generation,session_id,agent_id,\
         connection_id,created_at,expires_at) VALUES(x'02','u','g','s','a','c',1,4000000000);",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::raw_sql(
        "DELETE FROM outside_tokens; \
         UPDATE outside_connections SET ended_at=strftime('%s','now'),end_reason='person' WHERE ended_at IS NULL; \
         UPDATE handover_links SET ended_at=strftime('%s','now') WHERE ended_at IS NULL; \
         UPDATE handover_pages SET ended_at=strftime('%s','now') WHERE ended_at IS NULL;",
    )
    .execute(pool)
    .await
    .unwrap();
    for left in [
        "SELECT COUNT(*) FROM outside_tokens",
        "SELECT COUNT(*) FROM outside_connections WHERE ended_at IS NULL",
        "SELECT COUNT(*) FROM handover_links WHERE ended_at IS NULL",
        "SELECT COUNT(*) FROM handover_pages WHERE ended_at IS NULL",
    ] {
        let count: i64 = sqlx::query_scalar(left).fetch_one(pool).await.unwrap();
        assert_eq!(count, 0, "{left}");
    }
    // The app reads such rows and stops what the backup held as running.
    assert_eq!(shown(&f, T0 + 1).await["connections"], json!([]));
    assert_eq!(unstopped(&f.store).await.unwrap().len(), 2);
}
