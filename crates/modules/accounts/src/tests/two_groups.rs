//! Two groups of accounts at once: the app's own and one client's. Nothing makes a second group
//! outside tests, so this is where the separation is shown.
use super::{Codec, Fixture};
use crate::groups::{take_due, AccountsId, Due};
use crate::Repository;
use aes_gcm::{Aes256Gcm, KeyInit};
use serde_json::json;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::sync::atomic::AtomicU64;

/// A client's group beside the app's own in `f`: a file and a key of its own.
struct Client {
    pool: SqlitePool,
    codec: Codec,
    id: AccountsId,
}
impl Client {
    async fn new(f: &Fixture) -> Self {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(f._root.path().join("client.db"))
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB);CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT,kind TEXT,payload BLOB);")
            .execute(&pool)
            .await
            .unwrap();
        // Its tables, as any file of accounts has them.
        let codec = |key| Codec {
            cipher: Aes256Gcm::new_from_slice(&[key; 32]).unwrap(),
            app: Aes256Gcm::new_from_slice(&[20; 32]).unwrap(),
            nonce: AtomicU64::new(1),
        };
        let client = Self {
            pool,
            codec: codec(21),
            id: AccountsId::parse(&format!("acc_{}", "0a".repeat(16))).unwrap(),
        };
        Repository::new(&client.pool, &f.app, &client.codec)
            .initialize_file()
            .await
            .unwrap();
        client
    }
    fn repo<'a>(&'a self, f: &'a Fixture) -> Repository<'a, &'a Codec> {
        Repository::new(&self.pool, &f.app, &self.codec).in_group(self.id.clone())
    }
    async fn due(&self, f: &Fixture, kind: Due, now: i64) -> usize {
        take_due(&f.app, kind, now).await.unwrap().len()
    }
}

#[tokio::test]
async fn a_cookie_opens_only_in_the_group_it_names() {
    let f = Fixture::new().await;
    let client = Client::new(&f).await;
    let user = f.active("member").await;
    let account = f.repo().account_by_id(&user).await.unwrap().unwrap();
    let generation = account["generation"].as_str().unwrap();
    let binding = || crate::AgentBrowserBinding {
        agent_id: "shared_default",
        allowed_session_ids: &[],
    };
    let own = f
        .repo()
        .issue_trusted_browser_session(&user, generation, 100, "test", 600, binding())
        .await
        .unwrap()
        .token;
    let secret = own.strip_prefix("app_accounts.").unwrap();
    let as_client = format!("{}.{secret}", client.id.as_str());
    let (app, other) = (f.repo(), client.repo(&f));
    assert!(app.inspect_session(&own, 101).await.unwrap().is_some());
    // The same secret under another name, or without one, is no sign-in anywhere.
    for token in [as_client.as_str(), secret] {
        assert!(app.inspect_session(token, 101).await.unwrap().is_none());
        assert!(other.inspect_session(token, 101).await.unwrap().is_none());
    }
    assert!(other.inspect_session(&own, 101).await.unwrap().is_none());
    // Signing out with it there ends nothing here.
    other.logout(&own).await.unwrap();
    assert!(app.inspect_session(&own, 101).await.unwrap().is_some());
}

#[tokio::test]
async fn a_reset_request_puts_only_its_own_group_down_for_the_sender() {
    let f = Fixture::new().await;
    let client = Client::new(&f).await;
    f.repo()
        .request_password_reset("a@example.test", None, 100)
        .await
        .unwrap();
    assert_eq!(client.due(&f, Due::Mail, 100).await, 0);
    let repo = client.repo(&f);
    repo.request_password_reset("a@example.test", Some("shop"), 100)
        .await
        .unwrap();
    assert_eq!(repo.reset_agents().await.unwrap(), ["shop"]);
    let taken = take_due(&f.app, Due::Mail, 100).await.unwrap();
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].group, client.id);
    // Taken: nobody else gets it, and a sender that stops loses nothing.
    assert_eq!(client.due(&f, Due::Mail, 101).await, 0);
    // While the request waits for mail to be set up the group is visited again soon.
    let next = repo.next_mail_visit(100).await.unwrap().unwrap();
    assert!((101..=400).contains(&next), "{next}");
    // New work during the visit is not lost when the visit ends.
    repo.request_password_reset("b@example.test", Some("shop"), 102)
        .await
        .unwrap();
    taken[0].done(&f.app).await.unwrap();
    let again = take_due(&f.app, Due::Mail, 102).await.unwrap();
    assert_eq!(again.len(), 1);
    again[0].done(&f.app).await.unwrap();
    assert_eq!(client.due(&f, Due::Mail, 10_000).await, 0);
}

#[tokio::test]
async fn wrong_passwords_and_website_guests_are_told_apart_by_group() {
    let f = Fixture::new().await;
    let client = Client::new(&f).await;
    let (app, other) = (f.repo(), client.repo(&f));
    assert_ne!(app.attempt_name("owner"), other.attempt_name("owner"));
    let (site, own) = ("https://shop.example.test", AccountsId::app());
    let guests = app.website_guests(&own, site).await.unwrap();
    assert_eq!(guests.len(), 32);
    assert_eq!(guests, app.website_guests(&own, site).await.unwrap());
    for (group, origin) in [(&client.id, site), (&own, "https://other.example.test")] {
        assert_ne!(guests, app.website_guests(group, origin).await.unwrap());
    }
    assert_eq!(app.home(Some("shop")), json!({}));
    assert_eq!(other.home(Some("shop")), json!({"home_agent": "shop"}));
}
