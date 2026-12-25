//! Links and pages: used once, for one chat, and over with everything they rest on.
use crate::handover::inspect;
use crate::links::{live_page, look, open, page, visit, Page};
use crate::tests::{Fixture, AGENT, T0};
use crate::{end, link_for, Handed, Renew};
use serde_json::{json, Value};
use webagent_access::Relationship;
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore, CapabilityStore};
use webagent_accounts_host::AccountsStore;
use webagent_outside_agents::{EndReason, LinkRefusal, Who, LINKS_PER_REQUEST};
use webagent_person_requests::requests::{open_in, settle_in, NewRequest, State};

const NEED: &str = "Enter the credential KEY";

/// A person with one open connection, one chat and one request that waits in it.
struct Desk {
    fixture: Fixture,
    connection: String,
}

impl Desk {
    async fn member() -> Self {
        let fixture = Fixture::new().await;
        Self::with(fixture).await
    }

    async fn visitor() -> Self {
        let mut fixture = Fixture::new().await;
        let store = fixture.store.clone();
        // Guests are admitted only where the app takes them.
        let mut policy = store.read_access_policy().unwrap();
        policy["registration"] = json!("open");
        store.write_access_policy(&policy).unwrap();
        let guest = store.create_guest_account().await.unwrap()["user_id"]
            .as_str()
            .unwrap()
            .to_owned();
        store
            .set_agent_membership(&guest, AGENT, Relationship::Caller, 0)
            .await
            .unwrap();
        // The switch of whatever level a visitor stands on.
        let live = store.live_access(&guest, AGENT).await.unwrap();
        assert!(live.admitted());
        let levels = store.capability_levels(AGENT).await.unwrap();
        let mut level = levels.levels[&live.capability_level.id].clone();
        level.outside_access.mcp_agent = true;
        store
            .save_capability_level(AGENT, level, levels.revision)
            .await
            .unwrap();
        fixture.user = guest;
        Self::with(fixture).await
    }

    async fn with(fixture: Fixture) -> Self {
        let (_, connection) = fixture.connect(T0).await;
        let desk = Self {
            fixture,
            connection: connection.id,
        };
        desk.chat("chat", "active").await;
        desk.ask("request", "chat").await;
        desk
    }

    async fn chat(&self, id: &str, status: &str) {
        let owner = self.owner().await;
        let chat = json!({"session_id":id,"agent_id":AGENT,"status":status});
        owner.put(&format!("session:{id}"), &chat).await.unwrap();
    }

    async fn owner(&self) -> webagent_store_host::Store {
        self.fixture
            .store
            .for_user(&self.fixture.user)
            .await
            .unwrap()
    }

    async fn ask(&self, id: &str, chat: &str) {
        let owner = self.owner().await;
        let outside = json!({"connection_id":self.connection,"way":"mcp_agent"});
        let request = NewRequest {
            id,
            session_id: chat,
            run_id: "run",
            call_id: id,
            kind: "credential",
            outside: &outside,
            expires_at: None,
            tool: "request_credential",
            need: NEED,
        };
        let mut tx = owner.pool.begin().await.unwrap();
        assert!(open_in(&mut tx, &owner, &request).await.unwrap());
        tx.commit().await.unwrap();
    }

    async fn settle(&self, to: State) {
        let owner = self.owner().await;
        let mut tx = owner.pool.begin().await.unwrap();
        assert!(settle_in(&mut tx, &owner, "request", to, &json!({}))
            .await
            .unwrap());
        tx.commit().await.unwrap();
    }

    async fn hand(&self, renew: Renew, now: i64) -> Handed {
        let store = &self.fixture.store;
        link_for(store, &self.fixture.user, "request", renew, now)
            .await
            .unwrap()
    }

    async fn link(&self, renew: Renew, now: i64) -> String {
        match self.hand(renew, now).await {
            Handed::Link { token, .. } => token,
            other => panic!("no link: {other:?}"),
        }
    }

    async fn refusal(&self, token: &str, now: i64) -> LinkRefusal {
        let looked = look(&self.fixture.store, token, now).await.unwrap();
        looked.err().expect("the link opens")
    }

    /// The credential of the page this link opens.
    async fn visit(&self, token: &str, now: i64) -> Result<String, LinkRefusal> {
        let opened = visit(&self.fixture.store, token, now).await.unwrap();
        opened.map(|opened| opened.credential)
    }

    async fn page(&self, credential: &str, now: i64) -> Option<Page> {
        page(&self.fixture.store, credential, now).await.unwrap()
    }
}

#[tokio::test]
async fn a_link_stays_the_same_until_it_is_used_and_is_stored_only_as_a_digest() {
    let desk = Desk::visitor().await;
    let first = desk.link(Renew::Lost, T0).await;
    assert_eq!(desk.link(Renew::Expired, T0 + 60).await, first);
    // Its hour is over: another one.
    let second = desk.link(Renew::Expired, T0 + 3600).await;
    assert_ne!(second, first);
    assert_eq!(desk.refusal(&first, T0 + 3600).await, LinkRefusal::Expired);
    // The caller asks for a new one: the earlier one ends at once.
    let third = desk.link(Renew::Asked, T0 + 3601).await;
    assert_eq!(desk.refusal(&second, T0 + 3601).await, LinkRefusal::Expired);
    let raw: Vec<Vec<u8>> = sqlx::query_scalar("SELECT token_hash FROM handover_links")
        .fetch_all(&desk.fixture.store.app_pool)
        .await
        .unwrap();
    assert_eq!(raw.len(), 3);
    assert!(raw.iter().all(|hash| hash.len() == 32));
    assert!(raw
        .iter()
        .all(|hash| webagent_outside_agents::hex(hash) != third));
}

#[tokio::test]
async fn an_opened_link_is_replaced_only_when_its_page_may_be_lost() {
    let desk = Desk::visitor().await;
    let link = desk.link(Renew::Lost, T0).await;
    desk.visit(&link, T0 + 10).await.unwrap();
    let opened = Handed::Opened { at: T0 + 10 };
    assert_eq!(desk.hand(Renew::Lost, T0 + 309).await, opened);
    assert_eq!(desk.hand(Renew::Expired, T0 + 7200).await, opened);
    assert_ne!(desk.link(Renew::Lost, T0 + 310).await, link);
}

#[tokio::test]
async fn a_request_has_a_bounded_number_of_links_and_none_once_it_is_settled() {
    let desk = Desk::visitor().await;
    for _ in 0..LINKS_PER_REQUEST {
        desk.link(Renew::Asked, T0).await;
    }
    assert_eq!(desk.hand(Renew::Asked, T0).await, Handed::Full);
    let last = desk.link(Renew::Lost, T0).await;
    desk.settle(State::Completed).await;
    assert_eq!(desk.hand(Renew::Asked, T0).await, Handed::Settled);
    assert_eq!(
        desk.refusal(&last, T0).await,
        LinkRefusal::Settled { answered: true }
    );
}

#[tokio::test]
async fn twenty_tries_at_once_open_one_page() {
    let desk = Desk::visitor().await;
    let link = desk.link(Renew::Lost, T0).await;
    let mut tries = tokio::task::JoinSet::new();
    for _ in 0..20 {
        let (store, link) = (desk.fixture.store.clone(), link.clone());
        tries.spawn(async move { visit(&store, &link, T0).await.unwrap().map(|_| ()) });
    }
    let results = tries.join_all().await;
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    let used = LinkRefusal::Used(Who::Visitor);
    assert!(results
        .iter()
        .filter_map(|result| result.err())
        .all(|refusal| refusal == used));
}

#[tokio::test]
async fn looking_says_what_a_visitor_needs_and_nothing_about_an_account() {
    let desk = Desk::visitor().await;
    let link = desk.link(Renew::Lost, T0).await;
    let store = &desk.fixture.store;
    let said = inspect(store, &link, T0).await.unwrap().unwrap();
    assert_eq!(
        (&said["who"], &said["need"]),
        (&json!("visitor"), &json!(NEED))
    );
    assert_eq!(said["outside_name"], "Client");
    assert_eq!(said["outside_checked"], true);
    // Looking twice, as a link preview does, leaves the link usable.
    assert!(inspect(store, &link, T0).await.unwrap().is_ok());
    // The visitor's link opens nothing on the address for accounts.
    assert_eq!(
        open(store, &link, T0).await.unwrap().err(),
        Some(LinkRefusal::Unknown)
    );
    desk.visit(&link, T0).await.unwrap();

    let desk = Desk::member().await;
    let link = desk.link(Renew::Lost, T0).await;
    let store = &desk.fixture.store;
    let said: Value = inspect(store, &link, T0).await.unwrap().unwrap();
    assert_eq!(said, json!({"who":"account","state":"waiting"}));
    // An account's link never gives access, only the chat's name.
    assert_eq!(desk.visit(&link, T0).await, Err(LinkRefusal::Unknown));
    let opened = open(store, &link, T0).await.unwrap().unwrap();
    assert_eq!(opened.session_id, "chat");
    let again = open(store, &link, T0).await.unwrap();
    assert_eq!(again.err(), Some(LinkRefusal::Used(Who::Account)));
}

#[tokio::test]
async fn a_changed_or_unknown_token_is_not_told_apart() {
    let desk = Desk::visitor().await;
    let link = desk.link(Renew::Lost, T0).await;
    let mut changed = link.clone().into_bytes();
    changed[0] = if changed[0] == b'0' { b'1' } else { b'0' };
    let changed = String::from_utf8(changed).unwrap();
    for token in [changed.as_str(), "", "x", &link.to_uppercase(), &link[1..]] {
        assert_eq!(desk.refusal(token, T0).await, LinkRefusal::Unknown);
    }
    assert!(look(&desk.fixture.store, &link, T0).await.unwrap().is_ok());
}

#[tokio::test]
async fn a_page_is_for_one_chat_and_ends_with_its_hour_or_a_newer_page() {
    let desk = Desk::visitor().await;
    let link = desk.link(Renew::Lost, T0).await;
    let first = desk.visit(&link, T0).await.unwrap();
    let page = desk.page(&first, T0).await.unwrap();
    assert_eq!(page.session_id, "chat");
    assert_eq!(page.agent_id, AGENT);
    assert_eq!(page.user_id, desk.fixture.user);
    assert!(desk.page(&first, T0 + 3599).await.is_some());
    assert!(desk.page(&first, T0 + 3600).await.is_none());
    // The link itself and a made-up credential are no credential.
    assert!(desk.page(&link, T0).await.is_none());
    let made_up = format!("wahp_{}", "0".repeat(64));
    assert!(desk.page(&made_up, T0).await.is_none());
    let store = &desk.fixture.store;
    for key in ["", "handover_page:", "handover_page:zz", "auth:x"] {
        assert!(live_page(store, key, T0).await.unwrap().is_none(), "{key}");
    }
    // A newer page of the chat ends the earlier one.
    let link = desk.link(Renew::Asked, T0 + 1).await;
    assert!(desk.page(&first, T0 + 1).await.is_some());
    let second = desk.visit(&link, T0 + 1).await.unwrap();
    assert!(desk.page(&first, T0 + 1).await.is_none());
    assert!(desk.page(&second, T0 + 1).await.is_some());
}

#[tokio::test]
async fn a_page_and_its_links_end_with_what_they_rest_on() {
    // The connection.
    let desk = Desk::visitor().await;
    let link = desk.link(Renew::Lost, T0).await;
    let credential = desk.visit(&link, T0).await.unwrap();
    let unused = desk.link(Renew::Asked, T0).await;
    let store = &desk.fixture.store;
    assert!(end(store, &desk.connection, EndReason::Person, T0)
        .await
        .unwrap());
    assert!(desk.page(&credential, T0).await.is_none());
    assert_eq!(
        desk.refusal(&unused, T0).await,
        LinkRefusal::ConnectionEnded
    );
    assert_eq!(desk.hand(Renew::Asked, T0).await, Handed::Settled);

    // The app-wide switch, which gives them back; then the chat; then the account.
    let desk = Desk::visitor().await;
    let link = desk.link(Renew::Lost, T0).await;
    let credential = desk.visit(&link, T0).await.unwrap();
    desk.fixture.app_switch(false, 20);
    assert!(desk.page(&credential, T0).await.is_none());
    desk.fixture.app_switch(true, 20);
    assert!(desk.page(&credential, T0).await.is_some());
    desk.chat("chat", "archived").await;
    assert!(desk.page(&credential, T0).await.is_none());
    desk.chat("chat", "active").await;
    assert!(desk.page(&credential, T0).await.is_some());
    desk.fixture
        .change_account(|account| account["generation"] = json!("another"))
        .await;
    assert!(desk.page(&credential, T0).await.is_none());
}

#[tokio::test]
async fn old_links_and_pages_are_deleted_a_week_after_their_time() {
    let desk = Desk::visitor().await;
    let link = desk.link(Renew::Lost, T0).await;
    desk.visit(&link, T0).await.unwrap();
    let store = &desk.fixture.store;
    let left = || async {
        let count: i64 = sqlx::query_scalar(
            "SELECT (SELECT COUNT(*) FROM handover_links)+(SELECT COUNT(*) FROM handover_pages)",
        )
        .fetch_one(&store.app_pool)
        .await
        .unwrap();
        count
    };
    let end_of_week = T0 + 3600 + 7 * 24 * 3600;
    crate::pass(store, end_of_week - 1).await.unwrap();
    assert_eq!(left().await, 2);
    crate::pass(store, end_of_week).await.unwrap();
    assert_eq!(left().await, 0);
}
