//! Fixed tokens: who may make one, how it ends, and who sees and cancels it.
use crate::connections::{listed, listed_of};
use crate::consent_tests::{read, Desk};
use crate::fixed::Wanted;
use crate::tests::{AGENT, RESOURCE, T0};
use crate::{check, pass, schema};
use axum::http::StatusCode;
use serde_json::{json, Value};
use webagent_accounts_host::AccountsStore;
use webagent_notifications_host_storage::UserNotices as _;
use webagent_outside_agents::{EndReason, Standing, Way};
use webagent_store_host::{store::StoreExt, Store};

const DAY: i64 = 24 * 60 * 60;
const SIGN_IN: &str = "auth:this-sign-in";

fn wanted(seconds: Option<i64>, unused_after: Option<i64>) -> Wanted {
    Wanted {
        agent: "helper".into(),
        way: Way::McpAgent,
        name: "Freebuff".into(),
        seconds,
        unused_after,
    }
}

async fn make(desk: &Desk, sent: &Wanted, person: &str) -> (StatusCode, Value) {
    let answer = desk.at(T0).create_token(sent, person, SIGN_IN).await;
    read(answer.unwrap()).await
}

/// A token that must be given: its text and the connection's id.
async fn given(desk: &Desk, sent: &Wanted) -> (String, String) {
    let (status, body) = make(desk, sent, desk.user()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let text = |name: &str| body[name].as_str().unwrap().to_owned();
    (text("token"), text("id"))
}

async fn standing(desk: &Desk, token: &str, now: i64) -> Option<Standing> {
    let store = &desk.fixture.store;
    check(store, token, RESOURCE, now).await.unwrap()
}

async fn opens(desk: &Desk, token: &str, now: i64) -> bool {
    matches!(standing(desk, token, now).await, Some(Standing::Open(_)))
}

async fn list(desk: &Desk, person: &str, now: i64) -> Value {
    let own = desk.fixture.store.for_user(person).await.unwrap();
    listed(&own, now).await.unwrap()["connections"].clone()
}

#[tokio::test]
async fn a_token_works_at_its_own_address_until_its_end_and_is_never_stored() {
    let desk = Desk::new().await;
    let (status, body) = make(&desk, &wanted(Some(DAY), None), desk.user()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["address"], RESOURCE);
    assert_eq!(body["expires_at"], T0 + DAY);
    let token = body["token"].as_str().unwrap();
    assert!(token.starts_with("wat_") && token.len() == 68);
    assert!(opens(&desk, token, T0 + DAY - 1).await);
    assert!(!opens(&desk, token, T0 + DAY).await);
    let store = &desk.fixture.store;
    let elsewhere = check(store, token, "https://app.example/a/helper/a2a", T0).await;
    assert_eq!(elsewhere.unwrap(), None);

    let shown = list(&desk, desk.user(), T0 + 1).await;
    assert_eq!(shown[0]["name"], "Freebuff");
    assert_eq!(shown[0]["token"], true);
    assert!(shown[0]["unused_ends_at"].is_null());
    assert!(!shown.to_string().contains(token));
    let stored: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM outside_tokens WHERE instr(token_hash,?1) OR instr(value,?1)",
    )
    .bind(token)
    .fetch_one(&store.app_pool)
    .await
    .unwrap();
    assert_eq!(stored, 0);
    // The person hears of it, in case it was not them.
    let own = store.for_user(desk.user()).await.unwrap();
    let notices = own.notices().await.unwrap().to_string();
    assert!(notices.contains("outside agent"));
}

#[tokio::test]
async fn forever_has_no_end_but_ends_with_the_account_or_by_cancel() {
    let desk = Desk::new().await;
    let (token, _) = given(&desk, &wanted(None, None)).await;
    let years = T0 + 20 * 365 * DAY;
    pass(&desk.fixture.store, years).await.unwrap();
    assert!(opens(&desk, &token, years).await);
    let shown = list(&desk, desk.user(), years).await;
    assert!(shown[0]["expires_at"].is_null());
    desk.fixture
        .change_account(|account| account["generation"] = json!("another"))
        .await;
    let ended = Some(Standing::Ended(EndReason::AccountChanged));
    assert_eq!(standing(&desk, &token, years).await, ended);
}

#[tokio::test]
async fn an_unused_token_cancels_itself_and_use_starts_the_count_again() {
    let desk = Desk::new().await;
    let store = &desk.fixture.store;
    let (token, id) = given(&desk, &wanted(None, Some(7 * DAY))).await;
    let shown = list(&desk, desk.user(), T0).await;
    assert_eq!(shown[0]["unused_ends_at"], T0 + 7 * DAY);
    assert!(opens(&desk, &token, T0 + 6 * DAY).await);
    pass(store, T0 + 12 * DAY).await.unwrap();
    assert_eq!(desk.fixture.ended(&id).await, None);
    let over = T0 + 13 * DAY;
    // It is over from that second, also before the minute pass writes it down.
    let ended = Some(Standing::Ended(EndReason::Unused));
    assert_eq!(standing(&desk, &token, over).await, ended);
    assert_eq!(list(&desk, desk.user(), over).await, json!([]));
    pass(store, over).await.unwrap();
    assert_eq!(desk.fixture.ended(&id).await, Some(EndReason::Unused));
}

#[tokio::test]
async fn replacing_ends_the_old_token_and_keeps_name_line_and_life() {
    let desk = Desk::new().await;
    let store = &desk.fixture.store;
    let (old, id) = given(&desk, &wanted(Some(DAY), Some(2 * DAY))).await;
    let connection = crate::store::connection(store, &id).await.unwrap().unwrap();
    let later = T0 + 1000;
    let answer = desk.at(later).replace_token(&connection, SIGN_IN).await;
    let (status, body) = read(answer.unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!opens(&desk, &old, later).await);
    assert!(opens(&desk, body["token"].as_str().unwrap(), later).await);
    let next = crate::store::connection(store, body["id"].as_str().unwrap());
    let next = next.await.unwrap().unwrap();
    assert_eq!(next.line_id, connection.line_id);
    assert_eq!(next.client, connection.client);
    assert_eq!(next.expires_at, later + DAY);
    assert_eq!(next.unused_after, Some(2 * DAY));
    // The old one is gone, so it is not replaced twice.
    let again = desk.at(later).replace_token(&connection, SIGN_IN).await;
    assert_eq!(again.unwrap().status(), StatusCode::NOT_FOUND);
    // Another token of the same name is another app.
    let (_, other) = given(&desk, &wanted(None, None)).await;
    let other = crate::store::connection(store, &other).await.unwrap();
    assert_ne!(other.unwrap().line_id, connection.line_id);
}

#[tokio::test]
async fn a_token_needs_an_open_way_a_place_and_a_sensible_request() {
    let desk = Desk::new().await;
    let user = desk.user();
    let status = |sent| {
        let desk = &desk;
        async move { make(desk, &sent, user).await.0 }
    };
    let change = |change: fn(&mut Wanted)| {
        let mut sent = wanted(None, None);
        change(&mut sent);
        sent
    };
    for (sent, code) in [
        (wanted(Some(60), None), StatusCode::BAD_REQUEST),
        (wanted(None, Some(60)), StatusCode::BAD_REQUEST),
        (
            change(|sent| sent.name = " ".into()),
            StatusCode::BAD_REQUEST,
        ),
        (
            change(|sent| sent.agent = "nobody".into()),
            StatusCode::FORBIDDEN,
        ),
        (
            change(|sent| sent.agent = "../x".into()),
            StatusCode::FORBIDDEN,
        ),
        (
            change(|sent| sent.way = Way::McpTools),
            StatusCode::FORBIDDEN,
        ),
    ] {
        assert_eq!(status(sent).await, code);
    }
    let ways = desk.at(T0).token_ways("helper", user).await.unwrap();
    assert_eq!(ways, [Way::McpAgent]);
    desk.fixture.app_switch(true, 1);
    assert_eq!(status(wanted(None, None)).await, StatusCode::OK);
    assert_eq!(status(wanted(None, None)).await, StatusCode::CONFLICT);
    desk.fixture.app_switch(false, 1);
    assert_eq!(status(wanted(None, None)).await, StatusCode::FORBIDDEN);
    let ways = desk.at(T0).token_ways("helper", user).await.unwrap();
    assert!(ways.is_empty());
}

#[tokio::test]
async fn who_manages_the_agent_sees_everybody_and_others_only_themselves() {
    let desk = Desk::new().await;
    let store = &desk.fixture.store;
    let (_, id) = given(&desk, &wanted(None, None)).await;
    let owner = store.for_user("admin").await.unwrap();
    let all = listed_of(&owner, AGENT, T0 + 1).await.unwrap();
    assert_eq!(all["manage"], true);
    assert_eq!(all["connections"][0]["id"], id.as_str());
    assert_eq!(all["connections"][0]["person"]["username"], "person");
    let member = store.for_user(desk.user()).await.unwrap();
    let own = listed_of(&member, AGENT, T0 + 1).await.unwrap();
    assert_eq!(own["manage"], false);
    assert_eq!(own["connections"].as_array().unwrap().len(), 1);
    assert!(own["connections"][0]["person"].is_null());

    let account = store.create_user_account("other", "a-fixture-hash-of-enough-length");
    let other = account.await.unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let other = store.for_user(&other).await.unwrap();
    let none = listed_of(&other, AGENT, T0 + 1).await.unwrap();
    assert_eq!(none["connections"], json!([]));
    assert_eq!(none["manage"], false);
}

/// A table an older release made gets the column, and its connections go on.
#[tokio::test]
async fn an_older_table_is_brought_up_to_date() {
    let desk = Desk::new().await;
    let store = &desk.fixture.store;
    let (tokens, connection) = desk.fixture.connect(T0).await;
    sqlx::query("ALTER TABLE outside_connections DROP COLUMN unused_after")
        .execute(&store.app_pool)
        .await
        .unwrap();
    // A process that starts on the old file, and may read before the API made the column.
    let started = Store::open(desk.fixture.root.path()).await.unwrap();
    let read = check(&started, &tokens.access, RESOURCE, T0 + 1).await;
    assert!(matches!(read.unwrap(), Some(Standing::Open(_))));
    schema(&started.app_pool).await.unwrap();
    schema(&started.app_pool).await.unwrap();
    let read = check(&started, &tokens.access, RESOURCE, T0 + 2).await;
    assert!(matches!(read.unwrap(), Some(Standing::Open(_))));
    let found = crate::store::connection(store, &connection.id).await;
    assert_eq!(found.unwrap().unwrap().unused_after, None);
    let (_, id) = given(&desk, &wanted(None, Some(DAY))).await;
    let found = crate::store::connection(store, &id).await;
    assert_eq!(found.unwrap().unwrap().unused_after, Some(DAY));
}
