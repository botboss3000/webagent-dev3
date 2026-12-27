//! Who may reach the Shop's settings, and when a change stops running chats.
use super::{manager, stops_runs};
use serde_json::{json, Value};
use webagent_access::identity::{AGENT_BROWSER, HANDOVER_PAGE, OUTSIDE_AGENT};
use webagent_access::{AccountStatus, Relationship};
use webagent_access_host_storage::{AccessRepositoryStore, AccountsInit};
use webagent_accounts_host::AccountsStore;
use webagent_shop::connection::Connection;
use webagent_shop::Kind;
use webagent_store_host::{store::StoreExt, Store};

const AGENT: &str = "shared_default";

struct Fixture {
    _root: tempfile::TempDir,
    store: Store,
}

impl Fixture {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("admin", "fixture-hash", "generation")
            .await
            .unwrap();
        Self { _root: root, store }
    }

    /// An active account that is a member of the agent, appointed operator or not.
    async fn member(&self, name: &str, operator: bool) -> String {
        let user = self
            .store
            .create_user_account(name, "a-fixture-hash-of-enough-length")
            .await
            .unwrap()["user_id"]
            .as_str()
            .unwrap()
            .to_owned();
        self.store
            .update_account_access(&user, 1, AccountStatus::Active, "free")
            .await
            .unwrap();
        self.store
            .assign_agent_membership("admin", &user, AGENT, Relationship::Member, operator, 0)
            .await
            .unwrap();
        user
    }

    async fn allowed(&self, identity: Value) -> bool {
        manager(&self.store, &identity, AGENT).await.is_ok()
    }
}

#[tokio::test]
async fn only_an_active_owner_or_operator_signed_in_as_themselves_may_change_the_shop() {
    let fixture = Fixture::new().await;
    let operator = fixture.member("operator", true).await;
    let member = fixture.member("member", false).await;
    assert!(fixture.allowed(json!({"_user_id": operator})).await);
    assert!(!fixture.allowed(json!({"_user_id": member})).await);
    assert!(!fixture.allowed(json!({"_user_id": "nobody"})).await);
    assert!(!fixture.allowed(json!({})).await);
    // The same operator, through a credential that acts for them but is not their own sign-in.
    for restricted in [
        json!({"_user_id": operator, "_credential": OUTSIDE_AGENT}),
        json!({"_user_id": operator, "_credential": "widget"}),
        json!({"_user_id": operator, "_embed_agent": AGENT}),
        json!({"_user_id": operator, "_credential": HANDOVER_PAGE}),
        json!({"_user_id": operator, "_credential": AGENT_BROWSER}),
    ] {
        assert!(!fixture.allowed(restricted.clone()).await, "{restricted}");
    }
    // A suspended account loses it at once.
    fixture
        .store
        .update_account_access(&operator, 2, AccountStatus::Suspended, "free")
        .await
        .unwrap();
    assert!(!fixture.allowed(json!({"_user_id": operator})).await);
}

fn connection(host: &str, secret: &str, enabled: bool, codes: &[&str]) -> Connection {
    Connection {
        kind: Kind::Shopify,
        host: host.into(),
        enabled,
        offered_codes: codes.iter().map(|c| (*c).to_owned()).collect(),
        credential_ref: secret.into(),
        updated_by: "u".into(),
        updated_at: 1,
    }
}

#[test]
fn only_a_change_of_shop_address_secret_or_switching_off_stops_running_chats() {
    let old = connection("a.myshopify.com", "s1", true, &["A"]);
    let codes = connection("a.myshopify.com", "s1", true, &["A", "B"]);
    let moved = connection("b.myshopify.com", "s2", true, &["A"]);
    let secret = connection("a.myshopify.com", "s2", true, &["A"]);
    let off = connection("a.myshopify.com", "s1", false, &["A"]);
    assert!(!stops_runs(None, Some(&old)));
    assert!(!stops_runs(Some(&old), Some(&codes)));
    assert!(!stops_runs(Some(&off), Some(&old)));
    assert!(stops_runs(Some(&old), Some(&moved)));
    assert!(stops_runs(Some(&old), Some(&secret)));
    assert!(stops_runs(Some(&old), Some(&off)));
    assert!(stops_runs(Some(&old), None));
}

#[tokio::test]
async fn failed_order_look_ups_stop_per_person_per_address_and_per_agent_for_an_hour() {
    use webagent_shop::orders::{tries, AGENT_TRIES, EMAIL_TRIES, PERSON_TRIES, WINDOW};
    let fixture = Fixture::new().await;
    let store: &webagent_host_core::StoreCore = &fixture.store;
    let now = 1_000_000;
    let keys = |agent: &str, person: &str, email: Option<&str>| tries::keys(agent, person, email);
    // One person: stopped after their own limit, whatever address they try.
    for i in 0..PERSON_TRIES {
        assert!(tries::take(
            store,
            &keys(AGENT, "p1", Some(&format!("a{i}@example.com"))),
            now
        )
        .await
        .unwrap());
    }
    assert!(
        !tries::take(store, &keys(AGENT, "p1", Some("new@example.com")), now)
            .await
            .unwrap()
    );
    // A refusal takes nothing from the other records.
    assert!(
        tries::take(store, &keys(AGENT, "p2", Some("new@example.com")), now)
            .await
            .unwrap()
    );
    // One address at one agent: stopped for every person there, not at another agent.
    for i in 0..EMAIL_TRIES {
        tries::take(
            store,
            &keys(AGENT, &format!("q{i}"), Some("ann@example.com")),
            now,
        )
        .await
        .unwrap();
    }
    assert!(
        !tries::take(store, &keys(AGENT, "fresh", Some("ann@example.com")), now)
            .await
            .unwrap()
    );
    assert!(tries::take(
        store,
        &keys("other_agent", "fresh", Some("ann@example.com")),
        now
    )
    .await
    .unwrap());
    // A given-back try (the order matched, or the shop failed) is not counted.
    let ok = keys(AGENT, "p3", Some("cat@example.com"));
    for _ in 0..PERSON_TRIES + 2 {
        assert!(tries::take(store, &ok, now).await.unwrap());
        tries::give_back(store, &ok, now).await.unwrap();
    }
    // One agent: typed addresses stop for everyone once its limit is reached...
    for i in 0..AGENT_TRIES {
        tries::take(
            store,
            &keys(AGENT, &format!("r{i}"), Some(&format!("r{i}@example.com"))),
            now,
        )
        .await
        .unwrap();
    }
    assert!(
        !tries::take(store, &keys(AGENT, "fresh2", Some("bob@example.com")), now)
            .await
            .unwrap()
    );
    // ...but a person's own verified address counts only against that person.
    assert!(tries::take(store, &keys(AGENT, "fresh2", None), now)
        .await
        .unwrap());
    // An hour later every count starts again.
    assert!(tries::take(
        store,
        &keys(AGENT, "p1", Some("ann@example.com")),
        now + WINDOW
    )
    .await
    .unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn order_look_ups_made_together_cannot_pass_the_limit() {
    use webagent_shop::orders::{tries, PERSON_TRIES};
    let fixture = Fixture::new().await;
    let store: webagent_host_core::StoreCore = fixture.store.core.clone();
    let mut calls = tokio::task::JoinSet::new();
    for i in 0..20 {
        let store = store.clone();
        calls.spawn(async move {
            let keys = tries::keys(AGENT, "racer", Some(&format!("x{i}@example.com")));
            tries::take(&store, &keys, 1_000_000).await.unwrap()
        });
    }
    let mut passed = 0;
    while let Some(result) = calls.join_next().await {
        passed += u64::from(result.unwrap());
    }
    assert_eq!(passed, PERSON_TRIES);
}

#[tokio::test]
async fn try_records_older_than_the_window_are_removed_once_an_hour() {
    use webagent_shop::orders::{tries, WINDOW};
    let fixture = Fixture::new().await;
    let store: &webagent_host_core::StoreCore = &fixture.store;
    let now = 1_000_000;
    let old = tries::keys(AGENT, "old", Some("old@example.com"));
    assert!(tries::take(store, &old, now).await.unwrap());
    assert_eq!(store.count(tries::PREFIX).await.unwrap(), 3);
    // Inside the window nothing is removed, and the next sweep waits an hour.
    let fresh = tries::keys(AGENT, "fresh", None);
    assert!(tries::take(store, &fresh, now + WINDOW - 1).await.unwrap());
    assert_eq!(store.count(tries::PREFIX).await.unwrap(), 4);
    // An hour after the first sweep, the records whose hour ended are gone; the newer one stays.
    tries::sweep(store, now + WINDOW + 1).await.unwrap();
    assert_eq!(store.count(tries::PREFIX).await.unwrap(), 1);
    assert!(store
        .get("shop_order_tries:person:fresh")
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn a_change_to_woocommerce_without_a_key_drops_the_old_secret_but_shopify_needs_one() {
    use webagent_shop::connection::{credential_key, Secret};
    use webagent_shop::storage::{change, Change};
    let fixture = Fixture::new().await;
    let app_store: &webagent_host_core::StoreCore = &fixture.store;
    let agent_store = fixture.store.for_agent(AGENT).await.unwrap();
    let secret = Secret {
        agent_id: AGENT.into(),
        kind: Kind::Shopify,
        host: "a.myshopify.com".into(),
        client_id: "id".into(),
        client_secret: "made-up".into(),
    };
    let saved = |connection, new_secret, expected_revision| Change {
        actor: "u".into(),
        expected_revision,
        connection: Some(connection),
        new_secret,
        now: 2,
    };
    let shopify = connection("a.myshopify.com", "", true, &[]);
    change(
        &agent_store,
        app_store,
        AGENT,
        saved(shopify, Some(("k1".into(), secret)), 0),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(app_store
        .get(&credential_key("k1"))
        .await
        .unwrap()
        .is_some());
    // Another Shopify address without a new secret is refused.
    let moved = connection("b.myshopify.com", "", true, &[]);
    let refused = change(&agent_store, app_store, AGENT, saved(moved, None, 1))
        .await
        .unwrap();
    assert_eq!(
        refused.err(),
        Some("A new shop address needs the secret again.")
    );
    // WooCommerce without a key is saved; the Shopify secret is no longer used.
    let mut woo = connection("mugs.example.com", "", true, &[]);
    woo.kind = Kind::Woocommerce;
    let (catalog, unused) = change(&agent_store, app_store, AGENT, saved(woo, None, 1))
        .await
        .unwrap()
        .unwrap();
    let stored = catalog.connection.unwrap();
    assert_eq!(stored.kind, Kind::Woocommerce);
    assert!(stored.credential_ref.is_empty());
    assert_eq!(unused, Some(credential_key("k1")));
    assert!(app_store
        .get(&credential_key("k1"))
        .await
        .unwrap()
        .is_none());
}
