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
