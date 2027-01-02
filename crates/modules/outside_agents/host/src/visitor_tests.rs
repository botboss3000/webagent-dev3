//! Visitors: one guest for one connection, found again only by the same browser, app and agent.
use crate::consent::Query;
use crate::consent_tests::{read, Desk, BACK};
use crate::tests::{AGENT, RESOURCE, T0, VERIFIER};
use crate::visitor::between_looks::{Change, CHANGES};
use crate::visitor::{cookie, Caller};
use crate::{end, forget_guest, kept_until};
use axum::http::{header, HeaderMap, StatusCode};
use serde_json::{json, Value};
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore, CapabilityStore};
use webagent_accounts_host::AccountsStore;
use webagent_outside_agents::{Connection, EndReason, Standing, Way};

const DAY: i64 = 24 * 60 * 60;

/// What a press on one of the visitor buttons gave.
struct Pressed {
    status: StatusCode,
    body: Value,
    /// The `Set-Cookie` text, when the browser got one.
    set: Option<String>,
}

fn carrying(secret: Option<&str>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Some(secret) = secret {
        let text = format!("v3_browser=x; v3_outside={secret}");
        headers.insert(header::COOKIE, text.parse().unwrap());
    }
    headers
}

/// The value of a `Set-Cookie` text.
fn secret_of(set: &str) -> String {
    let pair = set.split(';').next().unwrap();
    pair.strip_prefix("v3_outside=").unwrap().to_owned()
}

/// Guests are let in, and "ask over MCP" is on for the Visitor level.
async fn open_desk() -> Desk {
    let desk = Desk::new().await;
    registration(&desk, "open");
    visitor_switch(&desk, true).await;
    desk
}

fn registration(desk: &Desk, mode: &str) {
    let store = &desk.fixture.store;
    let mut policy = store.read_access_policy().unwrap();
    policy["registration"] = json!(mode);
    store.write_access_policy(&policy).unwrap();
}

fn outside_setting(desk: &Desk, name: &str, value: Value) {
    let store = &desk.fixture.store;
    let mut policy = store.read_access_policy().unwrap();
    policy["outside_agents"][name] = value;
    store.write_access_policy(&policy).unwrap();
}

/// Store who can use the agent (its `member_access` record).
pub(crate) async fn who_can_use(desk: &Desk, value: Value) {
    let store = desk.fixture.store.for_agent(AGENT).await.unwrap();
    let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
        .bind(AGENT)
        .fetch_one(&store.agent_pool)
        .await
        .unwrap();
    let mut metadata = store.unseal_agent(&raw).unwrap();
    metadata["member_access"] = value;
    sqlx::query("UPDATE agents SET metadata=?,revision=revision+1 WHERE id=?")
        .bind(store.seal_agent(&metadata).unwrap())
        .bind(AGENT)
        .execute(&store.agent_pool)
        .await
        .unwrap();
}

async fn visitor_switch(desk: &Desk, on: bool) {
    let store = &desk.fixture.store;
    let levels = store.capability_levels(AGENT).await.unwrap();
    let mut level = levels.levels["visitor"].clone();
    level.outside_access.mcp_agent = on;
    store
        .save_capability_level(AGENT, level, levels.revision)
        .await
        .unwrap();
}

/// What a signed-out browser is shown.
async fn look(desk: &Desk, secret: Option<&str>, change: &[(&str, &str)], now: i64) -> Value {
    let sent = Query {
        query: desk.query(change),
        way: None,
    };
    let answer = desk.at(now).preview(&sent, None, secret).await.unwrap();
    read(answer).await.1
}

async fn press(
    desk: &Desk,
    request: &str,
    line: Option<&str>,
    secret: Option<&str>,
    now: i64,
) -> Pressed {
    let headers = carrying(secret);
    let caller = Caller {
        client: [192, 0, 2, 1].into(),
        via_edge: false,
        headers: &headers,
    };
    let answer = desk.at(now).visitor(request, line, &caller).await.unwrap();
    let set = answer.headers().get(header::SET_COOKIE);
    let set = set.map(|value| value.to_str().unwrap().to_owned());
    let (status, body) = read(answer).await;
    Pressed { status, body, set }
}

/// The connection the app makes with the code a press gave.
async fn collect(desk: &Desk, body: &Value, now: i64) -> Connection {
    let back = url::Url::parse(body["redirect"].as_str().unwrap()).unwrap();
    assert!(back.as_str().starts_with(BACK), "{body}");
    let code = back
        .query_pairs()
        .find(|(name, _)| name == "code")
        .unwrap()
        .1
        .into_owned();
    let form = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs([
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("client_id", desk.client_id.as_str()),
            ("redirect_uri", BACK),
            ("code_verifier", VERIFIER),
            ("resource", RESOURCE),
        ])
        .finish();
    let (status, tokens) = read(desk.at(now).token(form.as_bytes()).await.unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    let token = tokens["access_token"].as_str().unwrap();
    let standing = crate::check(&desk.fixture.store, token, RESOURCE, now)
        .await
        .unwrap();
    match standing {
        Some(Standing::Open(connection)) => *connection,
        other => panic!("not open: {other:?}"),
    }
}

/// A new visitor: its connection and the cookie its browser got.
async fn arrive(desk: &Desk, secret: Option<&str>, now: i64) -> (Connection, Option<String>) {
    let shown = look(desk, secret, &[], now).await;
    let request = shown["request"].as_str().unwrap();
    let pressed = press(desk, request, None, secret, now).await;
    assert_eq!(pressed.status, StatusCode::OK, "{}", pressed.body);
    let connection = collect(desk, &pressed.body, now).await;
    (connection, pressed.set.as_deref().map(secret_of))
}

async fn accounts(desk: &Desk) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM user_accounts")
        .fetch_one(&desk.fixture.store.accounts_pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_visitor_connects_as_a_guest_of_its_own() {
    let desk = open_desk().await;
    let shown = look(&desk, None, &[], T0).await;
    assert_eq!(shown["state"], "sign_in");
    assert_eq!(shown["visitor"], true);
    assert_eq!(shown["agent"]["short_name"], "helper");
    assert!(shown["agent"]["name"].is_string());
    assert!(shown["earlier_visitors"].is_null() && shown["account"].is_null());
    let request = shown["request"].as_str().unwrap();

    let pressed = press(&desk, request, None, None, T0).await;
    let set = pressed.set.unwrap();
    for part in [
        "HttpOnly",
        "Secure",
        "SameSite=Strict",
        "Path=/api/v3/oauth/consent",
    ] {
        assert!(set.contains(part), "{set}");
    }
    let connection = collect(&desk, &pressed.body, T0).await;
    let store = &desk.fixture.store;
    let account = store.account_by_id(&connection.user_id).await.unwrap();
    assert_eq!(account.unwrap()["role"], "guest");
    // Only a digest of the cookie is kept.
    let proof: Vec<u8> = sqlx::query_scalar("SELECT visitor_proof FROM outside_connections")
        .fetch_one(&store.app_pool)
        .await
        .unwrap();
    assert_eq!(proof, crate::store::digest(&secret_of(&set)));

    // Another person's browser is another guest, though the app is the same.
    let (second, _) = arrive(&desk, None, T0).await;
    assert_ne!(second.user_id, connection.user_id);
    // Nobody signed in may take over what a visitor was shown, or the other way round.
    let (status, _) = desk.allow(request, desk.user(), T0).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let own = desk.shown(desk.user()).await;
    let pressed = press(&desk, &own, None, None, T0).await;
    assert_eq!(pressed.status, StatusCode::CONFLICT);
    // An old page connects nothing.
    let pressed = press(&desk, request, None, None, T0 + 601).await;
    assert_eq!(pressed.status, StatusCode::GONE);
}

#[tokio::test]
async fn the_same_browser_finds_its_guest_again() {
    let desk = open_desk().await;
    let (first, secret) = arrive(&desk, None, T0).await;
    let secret = secret.unwrap();
    // The 30 days are over; the guest is still there.
    let later = T0 + 31 * DAY;
    crate::pass(&desk.fixture.store, later).await.unwrap();
    let shown = look(&desk, Some(&secret), &[], later).await;
    let visits = shown["earlier_visitors"].as_array().unwrap();
    assert_eq!(visits.len(), 1);
    assert_eq!(visits[0]["line"], first.line_id.as_str());
    let before = accounts(&desk).await;
    let request = shown["request"].as_str().unwrap();
    let line = Some(first.line_id.as_str());
    let pressed = press(&desk, request, line, Some(&secret), later).await;
    assert_eq!(pressed.status, StatusCode::OK, "{}", pressed.body);
    assert_eq!(pressed.set, None);
    let again = collect(&desk, &pressed.body, later).await;
    assert_eq!(
        (&again.user_id, &again.line_id),
        (&first.user_id, &first.line_id)
    );
    assert_eq!(accounts(&desk).await, before);

    // The same browser may also start afresh, and then has two visits to choose from.
    let (fresh, set) = arrive(&desk, Some(&secret), later).await;
    assert_ne!(fresh.user_id, first.user_id);
    assert_eq!(set, None);
    let shown = look(&desk, Some(&secret), &[], later).await;
    assert_eq!(shown["earlier_visitors"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn nobody_else_reaches_an_earlier_visitor() {
    let desk = open_desk().await;
    let (first, secret) = arrive(&desk, None, T0).await;
    let secret = secret.unwrap();
    let line = Some(first.line_id.as_str());
    let shown = look(&desk, None, &[], T0).await;
    let request = shown["request"].as_str().unwrap();
    let before = accounts(&desk).await;
    // Another browser that knows the line, with a cookie of its own and without one.
    for other in [None, Some("a".repeat(64))] {
        let pressed = press(&desk, request, line, other.as_deref(), T0).await;
        assert_eq!(pressed.status, StatusCode::CONFLICT);
        assert_eq!(pressed.set, None);
    }
    let pressed = press(&desk, request, Some("no-such-line"), Some(&secret), T0).await;
    assert_eq!(pressed.status, StatusCode::CONFLICT);
    assert_eq!(accounts(&desk).await, before);

    // The cookie alone opens nothing for another agent, way or app.
    let door = desk.at(T0);
    let asked = door.opened(request).unwrap().approved;
    assert_eq!(door.earlier(&secret, &asked).await.unwrap().len(), 1);
    let mut agent = asked.clone();
    agent.agent_id = "another".into();
    let mut way = asked.clone();
    way.way = Way::A2a;
    let mut app = asked;
    app.client.name = "Another".into();
    for other in [agent, way, app] {
        assert!(door.earlier(&secret, &other).await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_guest_who_registered_or_is_gone_is_not_offered() {
    let desk = open_desk().await;
    let store = &desk.fixture.store;
    let (first, secret) = arrive(&desk, None, T0).await;
    let secret = secret.unwrap();
    let line = first.line_id.as_str();
    let account = store.account_by_id(&first.user_id).await.unwrap().unwrap();
    store
        .accounts_repository()
        .upgrade_guest(
            &first.user_id,
            account["generation"].as_str().unwrap(),
            "registered",
            &"h".repeat(40),
            "Registered",
            webagent_access::initial_user_access(),
        )
        .await
        .unwrap();
    let shown = look(&desk, Some(&secret), &[], T0).await;
    assert_eq!(shown["earlier_visitors"], json!([]));
    let request = shown["request"].as_str().unwrap();
    let pressed = press(&desk, request, Some(line), Some(&secret), T0).await;
    assert_eq!(pressed.status, StatusCode::CONFLICT);

    let (second, _) = arrive(&desk, Some(&secret), T0).await;
    let now = u64::try_from(T0).unwrap();
    forget_guest(store, &second.user_id, now).await.unwrap();
    let line = Some(second.line_id.as_str());
    let pressed = press(&desk, request, line, Some(&secret), T0).await;
    assert_eq!(pressed.status, StatusCode::CONFLICT);
}

/// The page says no more than for an agent nobody knows, and an open page's press is refused.
async fn closed(desk: &Desk, request: &str) {
    let mut shown = look(desk, None, &[], T0).await;
    let unknown = [("resource", "https://app.example/agent/nobody/mcp")];
    let mut nobody = look(desk, None, &unknown, T0).await;
    // Only the name differs that the request itself carries.
    shown["sign_in_at"].take();
    nobody["sign_in_at"].take();
    assert_eq!(shown, nobody);
    assert!(shown["visitor"].is_null() && shown["agent"].is_null());
    let pressed = press(desk, request, None, None, T0).await;
    assert_eq!(pressed.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn visitors_are_refused_wherever_they_are_not_let_in() {
    let desk = open_desk().await;
    let shown = look(&desk, None, &[], T0).await;
    let request = shown["request"].as_str().unwrap();
    let before = accounts(&desk).await;
    registration(&desk, "restricted");
    closed(&desk, request).await;
    registration(&desk, "open");
    visitor_switch(&desk, false).await;
    closed(&desk, request).await;
    visitor_switch(&desk, true).await;
    for (choice, open) in [
        // Registered: an open link admits nobody without an account.
        (json!({"visitor_access":false,"share_link":true}), false),
        // Visitors: the app's own agent needs no shared link (`link_open`; other agents do).
        (json!({"visitor_access":true,"share_link":false}), true),
        (json!({"visitor_access":true,"share_link":true}), true),
    ] {
        who_can_use(&desk, choice).await;
        assert_eq!(!look(&desk, None, &[], T0).await["visitor"].is_null(), open);
        if !open {
            closed(&desk, request).await;
        }
    }
    outside_setting(&desk, "enabled", json!(false));
    let pressed = press(&desk, request, None, None, T0).await;
    assert_eq!(pressed.status, StatusCode::NOT_FOUND);
    assert_eq!(accounts(&desk).await, before);
}

/// A connection made while visitors were let in stops with Registered and works again after.
#[tokio::test]
async fn an_earlier_visitors_connection_follows_the_agents_choice() {
    let desk = open_desk().await;
    let (connection, _) = arrive(&desk, None, T0).await;
    let store = &desk.fixture.store;
    for open in [true, false, true] {
        who_can_use(&desk, json!({"visitor_access":open,"share_link":true})).await;
        let access = store.live_access(&connection.user_id, AGENT).await.unwrap();
        assert_eq!(access.admitted(), open);
        let door = desk.at(T0);
        let stands = door.stands(&connection.user_id, AGENT, Way::McpAgent);
        assert_eq!(stands.await.unwrap().is_some(), open);
    }
}

#[tokio::test]
async fn the_daily_number_counts_new_visitors_only() {
    let desk = open_desk().await;
    outside_setting(&desk, "visitors_per_agent_per_day", json!(1));
    let (first, secret) = arrive(&desk, None, T0).await;
    let secret = secret.unwrap();
    let before = accounts(&desk).await;
    let shown = look(&desk, None, &[], T0).await;
    let request = shown["request"].as_str().unwrap();
    let pressed = press(&desk, request, None, None, T0).await;
    assert_eq!(pressed.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(pressed.set, None);
    assert_eq!(accounts(&desk).await, before);
    // Coming back is not a new guest.
    let line = Some(first.line_id.as_str());
    let pressed = press(&desk, request, line, Some(&secret), T0).await;
    assert_eq!(pressed.status, StatusCode::OK);
    // The app's own guests are counted apart.
    let repository = desk.fixture.store.accounts_repository();
    let now = u64::try_from(T0).unwrap();
    assert_eq!(repository.guests_admitted(AGENT, now).await.unwrap(), 0);
    // A day later the next one is let in.
    arrive(&desk, None, T0 + DAY + 1).await;
}

#[tokio::test]
async fn a_guest_is_kept_for_its_connections_and_leaves_nothing() {
    let desk = open_desk().await;
    let store = &desk.fixture.store;
    let (connection, _) = arrive(&desk, None, T0).await;
    let user = connection.user_id.as_str();
    let at = |days: i64| u64::try_from(T0 + days * DAY).unwrap();
    let kept = kept_until(store, user, at(1)).await.unwrap();
    assert_eq!(kept, Some(at(37)));
    // Cancelled on day 2: it may come back for a week.
    let ended = end(store, &connection.id, EndReason::Person, T0 + 2 * DAY);
    assert!(ended.await.unwrap());
    assert_eq!(kept_until(store, user, at(8)).await.unwrap(), Some(at(9)));
    assert_eq!(kept_until(store, user, at(9)).await.unwrap(), None);
    assert_eq!(kept_until(store, "nobody", at(1)).await.unwrap(), None);

    // Removing one guest leaves the other's connection alone.
    let (other, _) = arrive(&desk, None, T0 + 2 * DAY).await;
    forget_guest(store, user, at(9)).await.unwrap();
    for table in ["outside_connections", "outside_tokens"] {
        let owners: Vec<String> =
            sqlx::query_scalar(&format!("SELECT DISTINCT user_id FROM {table}"))
                .fetch_all(&store.app_pool)
                .await
                .unwrap();
        assert_eq!(owners, vec![other.user_id.clone()], "{table}");
    }
}

#[test]
fn only_a_cookie_of_our_own_form_is_read() {
    let secret = "0f".repeat(32);
    assert_eq!(cookie(&carrying(Some(&secret))), Some(secret.as_str()));
    assert_eq!(cookie(&carrying(None)), None);
    for other in [String::new(), "zz".repeat(32), "0f".repeat(33)] {
        assert_eq!(cookie(&carrying(Some(&other))), None, "{other}");
    }
}

/// Saves the account of `AGENT`'s owner with `status`, as another process would.
async fn owner_becomes(store: webagent_store_host::Store, status: &'static str) {
    let owner: String = sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
        .bind(AGENT)
        .fetch_one(&store.app_pool)
        .await
        .unwrap();
    let mut account = store.account_by_id(&owner).await.unwrap().unwrap();
    account["status"] = json!(status);
    sqlx::query("UPDATE user_accounts SET value=? WHERE user_id=?")
        .bind(store.seal_account(&account).unwrap())
        .bind(&owner)
        .execute(&store.accounts_pool)
        .await
        .unwrap();
}

/// Whether visitors are let in while the owner's account gets one of `changes` in each round,
/// and how many of the changes were made.
async fn let_in_during(desk: &Desk, changes: &[&'static str]) -> (anyhow::Result<bool>, usize) {
    let store = &desk.fixture.store;
    let made: std::collections::VecDeque<Change> = changes
        .iter()
        .map(|status| -> Change { Box::pin(owner_becomes(store.clone(), status)) })
        .collect();
    CHANGES
        .scope(std::cell::RefCell::new(made), async {
            let answer = desk.at(T0).guests(AGENT).await;
            let left = CHANGES.with(|left| left.borrow().len());
            (answer.map(|target| target.is_some()), changes.len() - left)
        })
        .await
}

/// The owner's account changes after what the agent allows was read: the check starts over and
/// answers from the newer account alone; one that never stops changing is no way in (#902).
#[tokio::test]
async fn a_change_of_the_owner_during_the_visitor_check_starts_it_over() {
    let desk = open_desk().await;
    let (answer, _) = let_in_during(&desk, &[]).await;
    assert!(answer.unwrap());
    // Suspended in between: no way in, though the first round had found one.
    let (answer, made) = let_in_during(&desk, &["suspended"]).await;
    assert!(!answer.unwrap());
    assert_eq!(made, 1);
    // Suspended before, back again in between: the newer account counts here too.
    let (answer, made) = let_in_during(&desk, &["active"]).await;
    assert!(answer.unwrap());
    assert_eq!(made, 1);
    // Two rounds disturbed: the third one answers.
    let (answer, made) = let_in_during(&desk, &["suspended", "active"]).await;
    assert!(answer.unwrap());
    assert_eq!(made, 2);
    // Every round disturbed: an error, never a visitor target.
    let (answer, made) = let_in_during(&desk, &["active"; 8]).await;
    assert!(answer.is_err());
    assert!((3..8).contains(&made), "{made} rounds");
}
