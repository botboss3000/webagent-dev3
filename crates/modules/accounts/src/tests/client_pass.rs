//! The website pass's records: one client group beside the app's own accounts, made-up people.
use super::{Codec, Fixture};
use crate::client_connections::{NotChanged, CLIENT_TABLES};
use crate::client_people::{Newcomer, Recognized, Vouched};
use crate::groups::AccountsId;
use crate::{InitialAccess, Repository};
use aes_gcm::{Aes256Gcm, KeyInit};
use appcore_client_pass::{check, Key, Limits, Person};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ring::hmac;
use serde_json::{json, Value};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::sync::atomic::AtomicU64;

const NOW: i64 = 1_800_000_000;
const DAY: i64 = 86_400;
const MEMBER: InitialAccess<'static> = InitialAccess {
    role: "user",
    tier_id: "free",
    profile_is_admin: false,
};
const GUEST: InitialAccess<'static> = InitialAccess {
    role: "guest",
    tier_id: "anonymous",
    profile_is_admin: false,
};

struct Group {
    f: Fixture,
    pool: SqlitePool,
    codec: Codec,
    id: AccountsId,
}
impl Group {
    async fn new() -> Self {
        let f = Fixture::new().await;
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
        let group = Self {
            f,
            pool,
            codec: Codec {
                cipher: Aes256Gcm::new_from_slice(&[21; 32]).unwrap(),
                app: Aes256Gcm::new_from_slice(&[20; 32]).unwrap(),
                nonce: AtomicU64::new(1),
            },
            id: AccountsId::parse(&format!("acc_{}", "0b".repeat(16))).unwrap(),
        };
        group.repo().initialize_file().await.unwrap();
        group
    }
    fn repo(&self) -> Repository<'_, &Codec> {
        Repository::new(&self.pool, &self.f.app, &self.codec).in_group(self.id.clone())
    }
    async fn key(&self) -> Key {
        self.repo().add_connection_key(NOW).await.unwrap().unwrap()
    }
    async fn switch(&self, on: bool) -> Result<(), NotChanged> {
        let now = self.repo().client_connection().await.unwrap().unwrap();
        self.repo()
            .switch_connection(on, now.revision, NOW)
            .await
            .unwrap()
    }
    /// What the routes do with a pass that `key` signed.
    async fn enter(&self, key: &Key, person: &Person, newcomer: Newcomer<'_>) -> Recognized {
        let connection = self.repo().client_connection().await.unwrap().unwrap();
        let vouched = Vouched {
            connection: &connection,
            kid: key.id(),
            person,
        };
        self.repo()
            .recognize(vouched, newcomer, MEMBER, NOW)
            .await
            .unwrap()
    }
    async fn count(&self, what: &str) -> i64 {
        sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {what}"))
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

/// The person of a pass signed as a client's server signs it.
fn person(key: &Key, claims: Value) -> Person {
    let mut claims = claims;
    claims["aud"] = json!(key.connection_id());
    claims["iat"] = json!(NOW);
    claims["exp"] = json!(NOW + 300);
    let part = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let signed = format!(
        "{}.{}",
        part(json!({"alg": "HS256", "kid": key.id()})),
        part(claims)
    );
    let secret = hmac::Key::new(hmac::HMAC_SHA256, key.secret().expose());
    let signature = URL_SAFE_NO_PAD.encode(hmac::sign(&secret, signed.as_bytes()));
    let limits = Limits::default().validate().unwrap();
    check(&format!("{signed}.{signature}"), key, &limits, NOW as u64).unwrap()
}
fn account(recognized: Recognized) -> Value {
    match recognized {
        Recognized::Person(account) => account,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn only_a_client_group_has_the_tables_and_the_functions() {
    let group = Group::new().await;
    for table in CLIENT_TABLES {
        assert_eq!(group.count(table).await, 0, "{table}");
        let in_app: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE name=?")
            .bind(table)
            .fetch_one(&group.f.pool)
            .await
            .unwrap();
        assert_eq!(in_app, 0, "{table}");
    }
    let app = group.f.repo();
    assert!(app.client_connection().await.is_err());
    assert!(app.add_connection_key(NOW).await.is_err());
    assert!(app.signing_key("site", "key").await.is_err());
    assert!(app.connection_holds("site", 0, "key").await.is_err());
}

#[tokio::test]
async fn a_connection_needs_a_key_and_has_two_at_most() {
    let group = Group::new().await;
    let repo = group.repo();
    assert_eq!(repo.client_connection().await.unwrap(), None);
    assert_eq!(
        repo.switch_connection(true, 0, NOW).await.unwrap(),
        Err(NotChanged::NoKey)
    );
    let first = group.key().await;
    let made = repo.client_connection().await.unwrap().unwrap();
    assert!(!made.enabled);
    assert_eq!(made.id, first.connection_id());
    let second = group.key().await;
    assert_eq!(second.connection_id(), made.id);
    assert_eq!(
        repo.add_connection_key(NOW).await.unwrap().err(),
        Some(NotChanged::TooManyKeys)
    );
    // An older page does not overwrite a newer state.
    assert_eq!(
        repo.switch_connection(true, made.revision, NOW)
            .await
            .unwrap(),
        Err(NotChanged::Revision)
    );
    assert_eq!(group.switch(true).await, Ok(()));
    let of = &group;
    let holds = |epoch, key: &Key| {
        let (connection, kid) = (made.id.clone(), key.id().to_owned());
        async move { group_holds(&of.repo(), &connection, epoch, &kid).await }
    };
    assert!(holds(0, &first).await && holds(0, &second).await);

    // Without its key somebody is out; with the last key the connection goes off.
    repo.remove_connection_key(first.id(), NOW)
        .await
        .unwrap()
        .unwrap();
    assert!(!holds(0, &first).await && holds(0, &second).await);
    assert_eq!(
        repo.remove_connection_key(first.id(), NOW).await.unwrap(),
        Err(NotChanged::UnknownKey)
    );
    repo.remove_connection_key(second.id(), NOW)
        .await
        .unwrap()
        .unwrap();
    let off = repo.client_connection().await.unwrap().unwrap();
    assert_eq!((off.enabled, off.epoch), (false, 1));

    // Off and on again: what was let in before stays out.
    let third = group.key().await;
    assert_eq!(group.switch(true).await, Ok(()));
    assert!(!holds(0, &third).await && holds(1, &third).await);
    assert_eq!(group.switch(false).await, Ok(()));
    assert!(!holds(1, &third).await && !holds(2, &third).await);
    let kinds = "events WHERE kind='client_pass_changed'";
    assert_eq!(group.count(kinds).await, 8);
}
async fn group_holds(
    repo: &Repository<'_, &Codec>,
    connection: &str,
    epoch: i64,
    kid: &str,
) -> bool {
    repo.connection_holds(connection, epoch, kid).await.unwrap()
}

#[tokio::test]
async fn a_stored_key_opens_only_in_its_own_place() {
    let group = Group::new().await;
    let key = group.key().await;
    let (site, kid) = (key.connection_id(), key.id());
    let repo = group.repo();
    let stored = repo.signing_key(site, kid).await.unwrap().unwrap();
    assert_eq!(stored.secret().expose(), key.secret().expose());
    assert!(repo.signing_key("site_other", kid).await.unwrap().is_none());
    assert!(repo.signing_key(site, "other").await.unwrap().is_none());
    // The secret is nowhere in the clear.
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT value FROM client_connection_keys")
        .fetch_one(&group.pool)
        .await
        .unwrap();
    let secret = key.secret().expose();
    assert!(!sealed.windows(secret.len()).any(|part| part == secret));
    // The sealed value of one key under the ID of another.
    let other = group.key().await;
    sqlx::query("UPDATE client_connection_keys SET value=? WHERE kid=?")
        .bind(&sealed)
        .bind(other.id())
        .execute(&group.pool)
        .await
        .unwrap();
    assert!(repo.signing_key(site, other.id()).await.is_err());
}

#[tokio::test]
async fn a_person_is_found_by_the_clients_id_and_by_nothing_else() {
    let group = Group::new().await;
    let key = group.key().await;
    let ann = person(
        &key,
        json!({"sub": "a", "name": "Ann", "email": "ann@example.test", "role": "admin"}),
    );
    assert_eq!(
        group.enter(&key, &ann, Newcomer::Account).await,
        Recognized::Ended,
        "the connection is off"
    );
    group.switch(true).await.unwrap();
    assert_eq!(
        group.enter(&key, &ann, Newcomer::Nobody).await,
        Recognized::Unknown
    );
    assert_eq!(group.count("user_accounts").await, 0);

    let first = account(group.enter(&key, &ann, Newcomer::Account).await);
    assert_eq!(
        (&first["role"], &first["tier_id"], &first["status"]),
        (&json!("user"), &json!("free"), &json!("active"))
    );
    assert_ne!(first["username"], first["user_id"]);
    assert_eq!(
        account(group.enter(&key, &ann, Newcomer::Account).await),
        first
    );
    // Same name and address, other ID, and the same letter in the other case: other people.
    for subject in ["A", "b"] {
        let other = person(
            &key,
            json!({"sub": subject, "name": "Ann", "email": "ann@example.test"}),
        );
        let other = account(group.enter(&key, &other, Newcomer::Account).await);
        assert_ne!(other["user_id"], first["user_id"]);
    }
    assert_eq!(group.count("user_accounts").await, 3);
    let id = first["user_id"].as_str().unwrap();
    let stored = group.repo().account_by_id(id).await.unwrap().unwrap();
    assert!(stored["password_hash"].is_null());
    assert!(!stored.to_string().contains("example.test"));
    let indexed: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM account_index WHERE accounts_id=? AND pending=0")
            .bind(group.id.as_str())
            .fetch_one(&group.f.app)
            .await
            .unwrap();
    assert_eq!(indexed, 3);

    // A new name is shown from then on.
    let renamed = person(&key, json!({"sub": "a", "name": "Anna"}));
    group.enter(&key, &renamed, Newcomer::Nobody).await;
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT value FROM user_profiles WHERE user_id=?")
        .bind(id)
        .fetch_one(&group.pool)
        .await
        .unwrap();
    let profile = crate::RecordCodec::unseal(&group.codec, &sealed).unwrap();
    assert_eq!(profile["display_name"], "Anna");
    assert_eq!(profile["is_admin"], false);

    // The key went after the pass was checked.
    group.key().await;
    group
        .repo()
        .remove_connection_key(key.id(), NOW)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        group.enter(&key, &ann, Newcomer::Account).await,
        Recognized::Ended
    );
}

#[tokio::test]
async fn somebody_suspended_stays_suspended() {
    let group = Group::new().await;
    let key = group.key().await;
    group.switch(true).await.unwrap();
    let ann = person(&key, json!({"sub": "a"}));
    let id = account(group.enter(&key, &ann, Newcomer::Account).await)["user_id"].clone();
    let id = id.as_str().unwrap();
    let mut record = group.repo().account_by_id(id).await.unwrap().unwrap();
    record["status"] = json!("suspended");
    sqlx::query("UPDATE user_accounts SET value=? WHERE user_id=?")
        .bind(crate::RecordCodec::seal(&group.codec, &record).unwrap())
        .bind(id)
        .execute(&group.pool)
        .await
        .unwrap();
    let again = account(group.enter(&key, &ann, Newcomer::Account).await);
    assert_eq!(
        (&again["user_id"], &again["status"]),
        (&json!(id), &json!("suspended"))
    );
    assert_eq!(group.count("user_accounts").await, 1);
}

#[tokio::test]
async fn a_guest_becomes_the_person_once_and_keeps_the_id() {
    let group = Group::new().await;
    let key = group.key().await;
    group.switch(true).await.unwrap();
    let guest = group.repo().create_guest_account(GUEST).await.unwrap();
    let (id, generation) = (
        guest["user_id"].as_str().unwrap(),
        guest["generation"].as_str().unwrap(),
    );
    let ann = person(&key, json!({"sub": "a", "name": "Ann"}));
    let old = Newcomer::Guest {
        id,
        generation: "another",
    };
    assert_eq!(group.enter(&key, &ann, old).await, Recognized::OtherGuest);
    let as_guest = Newcomer::Guest { id, generation };
    let member = account(group.enter(&key, &ann, as_guest).await);
    assert_eq!(
        (&member["user_id"], &member["role"]),
        (&json!(id), &json!("user"))
    );
    assert_ne!(member["generation"], guest["generation"]);
    assert_ne!(member["username"], member["user_id"]);

    // Somebody else cannot take over what is a person now, nor an account that never was a guest.
    let bob = person(&key, json!({"sub": "b"}));
    let generation = member["generation"].as_str().unwrap();
    let taken = Newcomer::Guest { id, generation };
    assert_eq!(group.enter(&key, &bob, taken).await, Recognized::OtherGuest);
    assert_eq!(group.count("client_identities").await, 1);

    // Ann on another device, where she was a guest so far: her account, and that guest stays.
    let second = group.repo().create_guest_account(GUEST).await.unwrap();
    let as_second = Newcomer::Guest {
        id: second["user_id"].as_str().unwrap(),
        generation: second["generation"].as_str().unwrap(),
    };
    let ann_again = account(group.enter(&key, &ann, as_second).await);
    assert_eq!(ann_again["user_id"], member["user_id"]);
    let left = group
        .repo()
        .account_by_id(second["user_id"].as_str().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(left["role"], "guest");
}

#[tokio::test]
async fn made_up_keys_do_not_push_real_refusals_out_of_the_list() {
    let group = Group::new().await;
    let key = group.key().await;
    let (site, origin) = (key.connection_id(), "https://shop.example.test");
    let repo = group.repo();
    let note = |reason: &'static str, kid: String, at: i64| {
        let repo = group.repo();
        async move {
            repo.note_refused_sign_in(site, reason, origin, Some(&kid), at)
                .await
                .unwrap();
        }
    };
    note("signature", key.id().to_owned(), NOW).await;
    for at in 0..300 {
        note("key_unknown", format!("made-up-{at}"), NOW).await;
    }
    let list = repo.refused_sign_ins(site, NOW).await.unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!((list[0].kid.as_deref(), list[0].repeats), (None, 300));
    assert_eq!(list[1].kid.as_deref(), Some(key.id()));

    // A new entry each hour; never more than 200, none older than 30 days.
    for hour in 1..=210 {
        note("expired", String::new(), NOW + hour * 3600).await;
    }
    assert_eq!(group.count("client_sign_in_refusals").await, 200);
    let later = NOW + 60 * DAY;
    assert!(repo.refused_sign_ins(site, later).await.unwrap().is_empty());
    note("expired", String::new(), later).await;
    assert_eq!(group.count("client_sign_in_refusals").await, 1);
}
