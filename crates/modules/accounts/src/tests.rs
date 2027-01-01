use super::*;
use crate::api::Host;
use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit, Nonce};
use serde_json::json;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::sync::atomic::{AtomicU64, Ordering};
/// Two keys, as with the accounts in a file of their own: a value sealed for the wrong side does
/// not open.
struct Codec {
    cipher: Aes256Gcm,
    app: Aes256Gcm,
    nonce: AtomicU64,
}
impl Codec {
    fn seal_with(&self, cipher: &Aes256Gcm, v: &Value) -> Result<Vec<u8>> {
        let mut nonce = [0; 12];
        nonce[4..].copy_from_slice(&self.nonce.fetch_add(1, Ordering::Relaxed).to_be_bytes());
        let mut out = nonce.to_vec();
        out.extend(
            cipher
                .encrypt(Nonce::from_slice(&nonce), serde_json::to_vec(v)?.as_ref())
                .map_err(|_| anyhow::anyhow!("Encryption failed"))?,
        );
        Ok(out)
    }
}
fn unseal_with(cipher: &Aes256Gcm, v: &[u8]) -> Result<Value> {
    anyhow::ensure!(v.len() >= 28, "Invalid encrypted record");
    let bytes = cipher
        .decrypt(Nonce::from_slice(&v[..12]), &v[12..])
        .map_err(|_| anyhow::anyhow!("Authentication failed"))?;
    Ok(serde_json::from_slice(&bytes)?)
}
impl RecordCodec for Codec {
    fn seal(&self, v: &Value) -> Result<Vec<u8>> {
        self.seal_with(&self.cipher, v)
    }
    fn unseal(&self, v: &[u8]) -> Result<Value> {
        unseal_with(&self.cipher, v)
    }
    fn seal_app(&self, v: &Value) -> Result<Vec<u8>> {
        self.seal_with(&self.app, v)
    }
    fn unseal_app(&self, v: &[u8]) -> Result<Value> {
        unseal_with(&self.app, v)
    }
}
struct Fixture {
    _root: tempfile::TempDir,
    /// The accounts' file.
    pool: SqlitePool,
    app: SqlitePool,
    codec: Codec,
}
impl Fixture {
    /// The accounts in a file of their own, as they will be.
    async fn new() -> Self {
        Self::in_files("accounts.db").await
    }
    /// The accounts beside everything else in the application database.
    async fn in_one_file() -> Self {
        Self::in_files("app.db").await
    }
    async fn in_files(accounts: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let open = |name: &str| {
            SqlitePoolOptions::new().max_connections(1).connect_with(
                SqliteConnectOptions::new()
                    .filename(root.path().join(name))
                    .create_if_missing(true),
            )
        };
        let app = open("app.db").await.unwrap();
        let pool = if accounts == "app.db" {
            app.clone()
        } else {
            open(accounts).await.unwrap()
        };
        let f = Self {
            _root: root,
            pool,
            app,
            codec: Codec {
                cipher: Aes256Gcm::new_from_slice(&[19; 32]).unwrap(),
                app: Aes256Gcm::new_from_slice(&[20; 32]).unwrap(),
                nonce: AtomicU64::new(1),
            },
        };
        for file in [&f.pool, &f.app] {
            sqlx::raw_sql("CREATE TABLE IF NOT EXISTS docs(key TEXT PRIMARY KEY,value BLOB);CREATE TABLE IF NOT EXISTS events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT,kind TEXT,payload BLOB);").execute(file).await.unwrap();
        }
        f.repo().initialize().await.unwrap();
        f
    }
    fn repo(&self) -> Repository<'_, &Codec> {
        Repository::new(&self.pool, &self.app, &self.codec)
    }
    async fn active(&self, name: &str) -> String {
        let account = self
            .repo()
            .fixture_user(name, "fixture-password-hash-placeholder")
            .await
            .unwrap();
        let id = account["user_id"].as_str().unwrap().to_owned();
        let mut record = self.repo().account_by_id(&id).await.unwrap().unwrap();
        record["status"] = json!("active");
        record["is_approved"] = json!(true);
        self.save(&id, &record).await;
        id
    }
    async fn save(&self, id: &str, v: &Value) {
        sqlx::query("UPDATE user_accounts SET value=? WHERE user_id=?")
            .bind(self.codec.seal(v).unwrap())
            .bind(id)
            .execute(&self.pool)
            .await
            .unwrap();
    }
}
#[tokio::test]
async fn encrypted_creation_defaults_and_duplicate_rollback() {
    let f = Fixture::new().await;
    let r = f.repo();
    let v = r
        .fixture_user("member", "fixture-password-hash-placeholder")
        .await
        .unwrap();
    assert_eq!(v["status"], "pending");
    assert!(v.get("password_hash").is_none());
    assert!(r
        .fixture_user("member", "fixture-password-hash-placeholder")
        .await
        .is_err());
    let blob: Vec<u8> = sqlx::query_scalar("SELECT value FROM user_accounts")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert!(!blob.windows(6).any(|w| w == b"member"));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM user_profiles")
            .fetch_one(&f.pool)
            .await
            .unwrap(),
        1
    );
}
#[tokio::test]
async fn time_zone_set_and_browser_does_not_override_manual() {
    let f = Fixture::new().await;
    let a = f.active("member").await;
    let r = f.repo();
    let set = r.set_time_zone(&a, "Europe/Berlin", false).await.unwrap();
    assert_eq!(set["time_zone_source"], "browser");
    r.set_time_zone(&a, "Asia/Tokyo", true).await.unwrap();
    let kept = r.set_time_zone(&a, "Europe/Paris", false).await.unwrap();
    assert_eq!(kept["time_zone"], "Asia/Tokyo");
    assert_eq!(kept["time_zone_source"], "manual");
    let profile = r.user_profile(&a).await.unwrap().unwrap();
    assert_eq!(profile["time_zone"], "Asia/Tokyo");
}
#[tokio::test]
async fn time_zone_rejects_unknown_and_long_names_and_guests() {
    let f = Fixture::new().await;
    let a = f.active("member").await;
    let r = f.repo();
    let long = "A".repeat(65);
    for zone in ["", "Mars/Base", long.as_str()] {
        assert!(!crate::valid_time_zone(zone));
        assert!(r.set_time_zone(&a, zone, true).await.is_err());
    }
    assert!(crate::valid_time_zone("America/New_York"));
    let guest = serde_json::json!({"_role":"guest","_user_id":a});
    let body = serde_json::json!({"time_zone":"Europe/Berlin","source":"browser"});
    assert!(crate::self_service::update_time_zone(&r, &guest, &body)
        .await
        .is_err());
    assert!(r.user_profile(&a).await.unwrap().unwrap()["time_zone"].is_null());
}
#[tokio::test]
async fn profile_and_password_are_scoped_and_cas_guarded() {
    let f = Fixture::new().await;
    let a = f.active("member").await;
    let b = f.active("other").await;
    let r = f.repo();
    let original = r.account_by_id(&a).await.unwrap().unwrap();
    r.update_user_profile(&a, "renamed", "Member")
        .await
        .unwrap();
    assert!(r
        .replace_user_password(&a, "wrong", "replacement-hash-placeholder", "next")
        .await
        .is_err());
    r.replace_user_password(
        &a,
        original["generation"].as_str().unwrap(),
        "replacement-hash-placeholder",
        "next",
    )
    .await
    .unwrap();
    assert_eq!(
        r.account_by_id(&a).await.unwrap().unwrap()["generation"],
        "next"
    );
    assert_ne!(
        r.account_by_id(&b).await.unwrap().unwrap()["generation"],
        "next"
    );
}
#[tokio::test]
async fn expiry_logout_and_explicit_revoke() {
    let f = Fixture::new().await;
    let id = f.active("member").await;
    let r = f.repo();
    let s = r.fixture_session(&id, 100, "browser").await.unwrap();
    assert!(r
        .authenticate_session(&s.token, 100, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_some());
    assert!(r
        .authenticate_session(&s.token, s.expires, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_none());
    assert!(!r.revoke_session("other", &s.id).await.unwrap());
    assert!(r.revoke_session(&id, &s.id).await.unwrap());
    assert!(r
        .authenticate_session(&s.token, 100, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_none());
    // A record that names no owner is nobody's: revoking it as the administrator fails closed.
    sqlx::query("INSERT INTO docs(key,value) VALUES('auth:ownerless',?)")
        .bind(
            f.codec
                .seal(&json!({"id":"ownerless-id","expires":1000,"generation":"g"}))
                .unwrap(),
        )
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(!r.revoke_session("admin", "ownerless-id").await.unwrap());
    let s = r.fixture_session(&id, 100, "browser").await.unwrap();
    r.logout(&s.token).await.unwrap();
    assert!(r
        .authenticate_session(&s.token, 100, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_none());
}
/// Sign Out and both Revoke paths end the notification devices of that one sign-in (docs/push-notifications-implementation.md, "When a device stops").
#[tokio::test]
async fn ending_a_sign_in_ends_its_notification_devices() {
    use webagent_notifications::push::store::{self, Address, SignIn, TurnOn};
    let f = Fixture::new().await;
    let id = f.active("member").await;
    let r = f.repo();
    let turn_on = |device: &'static str, key: String| {
        let (pool, user) = (f.app.clone(), id.clone());
        async move {
            let mut tx = pool.begin().await.unwrap();
            let address = Address {
                digest: device,
                sealed: b"sealed",
                service: "google",
                key_id: "k1",
            };
            let sign_in = SignIn {
                key: &key,
                exists: true,
                generation: "g",
                epoch: None,
                expires: 1000,
            };
            let answer = store::turn_on(&mut tx, &user, device, address, "proof", sign_in, 100)
                .await
                .unwrap();
            tx.commit().await.unwrap();
            assert!(matches!(answer, TurnOn::On { .. }), "{device}");
        }
    };
    let state = |device: &'static str| {
        let pool = f.app.clone();
        async move {
            sqlx::query_as::<_, (String, Option<String>)>(
                "SELECT status,end_reason FROM push_device WHERE id=?",
            )
            .bind(device)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    let ended = |reason: &str| ("ended".to_owned(), Some(reason.to_owned()));
    let kept = r.fixture_session(&id, 100, "browser").await.unwrap();
    turn_on("kept", crate::session_key(&kept.token).unwrap()).await;
    let out = r.fixture_session(&id, 100, "browser").await.unwrap();
    turn_on("signed-out", crate::session_key(&out.token).unwrap()).await;
    r.logout(&out.token).await.unwrap();
    assert_eq!(state("signed-out").await, ended("signed_out"));
    let listed = r.fixture_session(&id, 100, "browser").await.unwrap();
    turn_on("revoked", crate::session_key(&listed.token).unwrap()).await;
    assert!(r.revoke_session(&id, &listed.id).await.unwrap());
    assert_eq!(state("revoked").await, ended("revoked"));
    let button = r.fixture_session(&id, 100, "browser").await.unwrap();
    let key = crate::session_key(&button.token).unwrap();
    turn_on("by-key", key.clone()).await;
    r.delete_auth_key(&key).await.unwrap();
    assert_eq!(state("by-key").await, ended("revoked"));
    // Another sign-in's device stays on, and a device is never written for a deleted sign-in.
    assert_eq!(state("kept").await, ("on".to_owned(), None));
    let exists = r.sign_in_exists(&key).await.unwrap();
    let mut tx = f.app.begin().await.unwrap();
    let late = store::turn_on(
        &mut tx,
        &id,
        "late",
        Address {
            digest: "late",
            sealed: b"sealed",
            service: "google",
            key_id: "k1",
        },
        "proof",
        SignIn {
            key: &key,
            exists,
            generation: "g",
            epoch: None,
            expires: 1000,
        },
        100,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(late, TurnOn::SignedOut);
}
/// The devices are written apart from the sign-in. A stop right after the deletion leaves none on
/// (here every write to a device whose sign-in is gone fails), and a device that cannot be ended
/// never keeps the sign-in.
#[tokio::test]
async fn sign_out_and_revoke_hold_when_a_device_write_fails() {
    for (fails, left) in [
        (
            "NOT EXISTS(SELECT 1 FROM docs WHERE key=OLD.auth_key)",
            "ended",
        ),
        ("1", "on"),
    ] {
        let f = Fixture::in_one_file().await; // the trigger reads both
        let id = f.active("member").await;
        let r = f.repo();
        sqlx::raw_sql(&format!(
            "CREATE TRIGGER device_write_fails BEFORE UPDATE ON push_device WHEN {fails} \
             BEGIN SELECT RAISE(ABORT,'test device write'); END"
        ))
        .execute(&f.app)
        .await
        .unwrap();
        for path in ["sign out", "revoke", "by key"] {
            let session = r.fixture_session(&id, 100, "browser").await.unwrap();
            let key = crate::session_key(&session.token).unwrap();
            sqlx::query(
                "INSERT INTO push_device(id,user_id,service,address_digest,sealed,key_id,proof,\
                 status,generation,auth_key,auth_expires,created_at,opened_at) \
                 VALUES(?,?,'google',?,x'00','k','p','on','g',?,5000,100,100)",
            )
            .bind(path)
            .bind(&id)
            .bind(path)
            .bind(&key)
            .execute(&f.app)
            .await
            .unwrap();
            match path {
                "sign out" => r.logout(&session.token).await.unwrap(),
                "revoke" => assert!(r.revoke_session(&id, &session.id).await.unwrap()),
                _ => r.delete_auth_key(&key).await.unwrap(),
            }
            assert!(!r.sign_in_exists(&key).await.unwrap(), "{path}");
            let status: String = sqlx::query_scalar("SELECT status FROM push_device WHERE id=?")
                .bind(path)
                .fetch_one(&f.app)
                .await
                .unwrap();
            assert_eq!(status, left, "{path}, failing when {fails}");
        }
    }
}
#[tokio::test]
async fn disabling_and_generation_rotation_withdraw_sessions() {
    let f = Fixture::new().await;
    let id = f.active("member").await;
    let r = f.repo();
    let s = r.fixture_session(&id, 100, "browser").await.unwrap();
    let mut record = r.account_by_id(&id).await.unwrap().unwrap();
    record["status"] = json!("disabled");
    f.save(&id, &record).await;
    assert!(r
        .authenticate_session(&s.token, 100, RegistrationMode::Open)
        .await
        .unwrap()
        .is_none());
    assert!(r.fixture_session(&id, 100, "browser").await.is_err());
    record["status"] = json!("active");
    record["generation"] = json!("changed");
    f.save(&id, &record).await;
    assert!(r
        .authenticate_session(&s.token, 100, RegistrationMode::Open)
        .await
        .unwrap()
        .is_none());
}
#[tokio::test]
async fn guest_policy_and_no_password_identity() {
    let f = Fixture::new().await;
    let r = f.repo();
    let guest = r.fixture_guest().await.unwrap();
    let id = guest["user_id"].as_str().unwrap();
    assert!(r
        .verify_credentials(id, "anything".into())
        .await
        .unwrap()
        .is_none());
    let s = r.fixture_session(id, 100, "guest").await.unwrap();
    assert!(r
        .authenticate_session(&s.token, 100, RegistrationMode::Open)
        .await
        .unwrap()
        .is_some());
    assert!(r
        .authenticate_session(&s.token, 100, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_none());
}
fn guest_cookie_headers(token: &str) -> axum::http::HeaderMap {
    let mut headers = axum::http::HeaderMap::new();
    headers.insert("cookie", format!("v3_session={token}").parse().unwrap());
    headers
}
fn guest_sign_up_body(username: &str) -> Value {
    json!({"username":username,"password":concat!("fixture-mem", "ber-password"),"display_name":"Visitor"})
}
fn guest_sign_up_admission() -> crate::AdmissionContext {
    crate::AdmissionContext {
        now: 100,
        client: std::net::IpAddr::from([127, 0, 0, 1]),
    }
}
#[tokio::test]
async fn an_upgrade_refuses_a_guest_whose_generation_moved() {
    let f = Fixture::new().await;
    let r = f.repo();
    let guest = r.fixture_guest().await.unwrap();
    let guest_id = guest["user_id"].as_str().unwrap().to_owned();
    let refused = r
        .upgrade_guest(
            &guest_id,
            "moved-generation",
            "moved-member",
            &"x".repeat(40),
            "Visitor",
            fixture_user_access(),
        )
        .await;
    assert_eq!(
        refused.unwrap_err().to_string(),
        crate::repository::GUEST_CHANGED
    );
}
#[tokio::test]
async fn new_guest_ids_are_plain_and_the_anonymous_tier_marks_a_guest() {
    let f = Fixture::new().await;
    let r = f.repo();
    let guest = r.fixture_guest().await.unwrap();
    let id = guest["user_id"].as_str().unwrap();
    assert!(!id.starts_with("guest_"));
    assert_eq!(guest["role"], "guest");
    assert_eq!(guest["tier_id"], "anonymous");
    let test_guest = r
        .create_test_guest_account(InitialAccess {
            role: "guest",
            tier_id: "anonymous",
            profile_is_admin: false,
        })
        .await
        .unwrap();
    assert!(test_guest["user_id"]
        .as_str()
        .unwrap()
        .starts_with("guest_"));
    assert!(crate::is_test_account(&test_guest));
}
#[tokio::test]
async fn open_sign_up_upgrades_the_guest_in_place() {
    let f = Fixture::new().await;
    let r = f.repo();
    let host = AuthHost::new(&f);
    let attempts = LoginAttempts::default();
    let hash = hash_password("fixture-admin-password".into())
        .await
        .unwrap();
    host.create_administrator("root", &hash, "initial")
        .await
        .unwrap();
    assert_eq!(
        crate::registration_api::set_mode(
            &host,
            &json!({"_user_id":"admin"}),
            &json!({"access_mode":"public_registered","expected_revision":1}),
        )
        .await
        .unwrap()
        .0["guest_access"],
        true
    );
    let guest = r.fixture_guest().await.unwrap();
    let guest_id = guest["user_id"].as_str().unwrap().to_owned();
    let guest_generation = guest["generation"].as_str().unwrap().to_owned();
    let session = r.fixture_session(&guest_id, 100, "guest").await.unwrap();
    let response = crate::registration_api::register(
        &r,
        &host,
        &attempts,
        &guest_cookie_headers(&session.token),
        &guest_sign_up_body("upgraded-member"),
        true,
        guest_sign_up_admission(),
    )
    .await
    .unwrap();
    let (headers, _) = controller_response(response).await;
    let token = controller_token(&headers);
    let signed_in = r
        .authenticate_session(&token, 100, RegistrationMode::Open)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(signed_in.identity.user_id, guest_id);
    let account = r.account_state(&guest_id).await.unwrap().unwrap();
    assert_eq!(account["username"], "upgraded-member");
    assert_eq!(account["role"], "user");
    assert_eq!(account["tier_id"], "free");
    assert_eq!(account["access_revision"], 2);
    assert_ne!(
        account["generation"].as_str(),
        Some(guest_generation.as_str())
    );
    assert!(r
        .authenticate_session(&session.token, 100, RegistrationMode::Open)
        .await
        .unwrap()
        .is_none());
}
#[tokio::test]
async fn an_upgrade_does_not_spend_a_new_account_charge() {
    let f = Fixture::new().await;
    let r = f.repo();
    let host = AuthHost::new(&f);
    let attempts = LoginAttempts::default();
    let hash = hash_password("fixture-admin-password".into())
        .await
        .unwrap();
    host.create_administrator("root", &hash, "initial")
        .await
        .unwrap();
    assert_eq!(
        crate::registration_api::set_mode(
            &host,
            &json!({"_user_id":"admin"}),
            &json!({"access_mode":"public_registered","expected_revision":1}),
        )
        .await
        .unwrap()
        .0["guest_access"],
        true
    );
    let guest = r.fixture_guest().await.unwrap();
    let guest_id = guest["user_id"].as_str().unwrap().to_owned();
    let session = r.fixture_session(&guest_id, 100, "guest").await.unwrap();
    crate::registration_api::register(
        &r,
        &host,
        &attempts,
        &guest_cookie_headers(&session.token),
        &guest_sign_up_body("charged-later"),
        true,
        guest_sign_up_admission(),
    )
    .await
    .unwrap();
    // The one daily new-account slot is still free: the upgrade did not use it.
    assert!(
        attempts
            .hit_shared("new_accounts".into(), 1, 86_400, 100)
            .await
    );
}
#[tokio::test]
async fn a_taken_username_is_refused_with_conflict_and_the_guest_stays() {
    use crate::api::Error;
    use axum::http::StatusCode;
    let f = Fixture::new().await;
    let r = f.repo();
    let host = AuthHost::new(&f);
    let attempts = LoginAttempts::default();
    let hash = hash_password("fixture-admin-password".into())
        .await
        .unwrap();
    host.create_administrator("root", &hash, "initial")
        .await
        .unwrap();
    assert_eq!(
        crate::registration_api::set_mode(
            &host,
            &json!({"_user_id":"admin"}),
            &json!({"access_mode":"public_registered","expected_revision":1}),
        )
        .await
        .unwrap()
        .0["guest_access"],
        true
    );
    r.fixture_user("taken-name", &hash).await.unwrap();
    let guest = r.fixture_guest().await.unwrap();
    let guest_id = guest["user_id"].as_str().unwrap().to_owned();
    let session = r.fixture_session(&guest_id, 100, "guest").await.unwrap();
    let result = crate::registration_api::register(
        &r,
        &host,
        &attempts,
        &guest_cookie_headers(&session.token),
        &guest_sign_up_body("taken-name"),
        true,
        guest_sign_up_admission(),
    )
    .await;
    assert!(matches!(
        result,
        Err(Error::Public(StatusCode::CONFLICT, _))
    ));
    let still = r.account_state(&guest_id).await.unwrap().unwrap();
    assert_eq!(still["role"], "guest");
}
#[tokio::test]
async fn a_stale_guest_session_is_not_upgraded() {
    let f = Fixture::new().await;
    let r = f.repo();
    let host = AuthHost::new(&f);
    let attempts = LoginAttempts::default();
    let hash = hash_password("fixture-admin-password".into())
        .await
        .unwrap();
    host.create_administrator("root", &hash, "initial")
        .await
        .unwrap();
    assert_eq!(
        crate::registration_api::set_mode(
            &host,
            &json!({"_user_id":"admin"}),
            &json!({"access_mode":"public_registered","expected_revision":1}),
        )
        .await
        .unwrap()
        .0["guest_access"],
        true
    );
    let guest = r.fixture_guest().await.unwrap();
    let guest_id = guest["user_id"].as_str().unwrap().to_owned();
    let identity = crate::identity(&guest).unwrap();
    let stale = r
        .issue_versioned_session(
            &identity,
            "stale-generation",
            100,
            "Test browser",
            86_400,
            None,
        )
        .await
        .unwrap();
    crate::registration_api::register(
        &r,
        &host,
        &attempts,
        &guest_cookie_headers(&stale.token),
        &guest_sign_up_body("stale-member"),
        true,
        guest_sign_up_admission(),
    )
    .await
    .unwrap();
    let created = r
        .account_by_username("stale-member")
        .await
        .unwrap()
        .unwrap();
    assert_ne!(created["user_id"].as_str(), Some(guest_id.as_str()));
    let still = r.account_state(&guest_id).await.unwrap().unwrap();
    assert_eq!(still["role"], "guest");
}
#[tokio::test]
async fn a_test_guest_is_never_upgraded() {
    let f = Fixture::new().await;
    let r = f.repo();
    let host = AuthHost::new(&f);
    let attempts = LoginAttempts::default();
    let hash = hash_password("fixture-admin-password".into())
        .await
        .unwrap();
    host.create_administrator("root", &hash, "initial")
        .await
        .unwrap();
    assert_eq!(
        crate::registration_api::set_mode(
            &host,
            &json!({"_user_id":"admin"}),
            &json!({"access_mode":"public_registered","expected_revision":1}),
        )
        .await
        .unwrap()
        .0["guest_access"],
        true
    );
    let test_guest = r
        .create_test_guest_account(InitialAccess {
            role: "guest",
            tier_id: "anonymous",
            profile_is_admin: false,
        })
        .await
        .unwrap();
    let guest_id = test_guest["user_id"].as_str().unwrap().to_owned();
    let session = r.fixture_session(&guest_id, 100, "guest").await.unwrap();
    crate::registration_api::register(
        &r,
        &host,
        &attempts,
        &guest_cookie_headers(&session.token),
        &guest_sign_up_body("visitor-member"),
        true,
        guest_sign_up_admission(),
    )
    .await
    .unwrap();
    let created = r
        .account_by_username("visitor-member")
        .await
        .unwrap()
        .unwrap();
    assert_ne!(created["user_id"].as_str(), Some(guest_id.as_str()));
    let still = r.account_state(&guest_id).await.unwrap().unwrap();
    assert_eq!(still["role"], "guest");
    assert!(crate::is_test_account(&still));
}
#[tokio::test]
async fn restricted_sign_up_still_creates_a_pending_account() {
    let f = Fixture::new().await;
    let r = f.repo();
    let host = AuthHost::new(&f);
    let attempts = LoginAttempts::default();
    let hash = hash_password("fixture-admin-password".into())
        .await
        .unwrap();
    host.create_administrator("root", &hash, "initial")
        .await
        .unwrap();
    let guest = r.fixture_guest().await.unwrap();
    let guest_id = guest["user_id"].as_str().unwrap().to_owned();
    let session = r.fixture_session(&guest_id, 100, "guest").await.unwrap();
    let response = crate::registration_api::register(
        &r,
        &host,
        &attempts,
        &guest_cookie_headers(&session.token),
        &guest_sign_up_body("pending-visitor"),
        true,
        guest_sign_up_admission(),
    )
    .await
    .unwrap();
    let (headers, body) = controller_response(response).await;
    assert!(!headers.contains_key("set-cookie"));
    assert_eq!(body["pending_approval"], true);
    let created = r
        .account_by_username("pending-visitor")
        .await
        .unwrap()
        .unwrap();
    assert_ne!(created["user_id"].as_str(), Some(guest_id.as_str()));
    assert_eq!(created["status"], "pending");
    let still = r.account_state(&guest_id).await.unwrap().unwrap();
    assert_eq!(still["role"], "guest");
}
#[tokio::test]
async fn credential_verification_rejects_pending_and_wrong_password() {
    let f = Fixture::new().await;
    let r = f.repo();
    let hash = hash_password("fixture-password".into()).await.unwrap();
    let v = r.fixture_user("member", &hash).await.unwrap();
    assert!(r
        .verify_credentials("member", "fixture-password".into())
        .await
        .unwrap()
        .is_none());
    let id = v["user_id"].as_str().unwrap();
    let mut record = r.account_by_id(id).await.unwrap().unwrap();
    record["status"] = json!("active");
    record["is_approved"] = json!(true);
    f.save(id, &record).await;
    assert!(r
        .verify_credentials("member", "wrong".into())
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        r.verify_credentials("member", "fixture-password".into())
            .await
            .unwrap()
            .unwrap()
            .identity()
            .user_id,
        id
    );
}
#[tokio::test]
async fn shared_throttle_window() {
    let budget = LoginAttempts::default();
    let other = budget.clone();
    for _ in 0..5 {
        assert!(
            budget
                .admit(
                    crate::Admission::Login,
                    std::net::IpAddr::from([127, 0, 0, 1]),
                    "member",
                    100
                )
                .await
        );
    }
    assert!(
        !other
            .admit(
                crate::Admission::Login,
                std::net::IpAddr::from([127, 0, 0, 1]),
                "member",
                159
            )
            .await
    );
    assert!(
        other
            .admit(
                crate::Admission::Login,
                std::net::IpAddr::from([127, 0, 0, 1]),
                "member",
                160
            )
            .await
    );
}
#[test]
fn registration_and_message_credentials_fail_closed() {
    assert_eq!(
        RegistrationMode::from_policy(&json!({"registration":"open","extension":1})).unwrap(),
        RegistrationMode::Open
    );
    assert!(RegistrationMode::from_policy(&json!({"registration":"invalid"})).is_err());
    assert!(message_api_token_hash("short").is_err());
    let token = "x".repeat(32);
    let hash = message_api_token_hash(&token).unwrap();
    assert!(message_api_authorized(
        hash.as_ref(),
        Some(&format!("Bearer {token}"))
    ));
    assert!(!message_api_authorized(hash.as_ref(), Some("Bearer wrong")));
    assert!(!message_api_authorized(None, None));
}
#[tokio::test]
async fn bootstrap_is_one_account_transaction_and_rolls_back() {
    let f = Fixture::new().await;
    let r = f.repo();
    let mut tx = r.begin().await.unwrap();
    r.fixture_admin_in(&mut tx, "operator", "fixture-hash", "generation")
        .await
        .unwrap();
    drop(tx);
    assert!(!r.has_admin_account().await.unwrap());
    let mut tx = r.begin().await.unwrap();
    r.fixture_admin_in(&mut tx, "operator", "fixture-hash", "generation")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(r.has_admin_account().await.unwrap());
    let mut tx = r.begin().await.unwrap();
    assert!(r
        .fixture_admin_in(&mut tx, "second", "fixture-hash", "generation")
        .await
        .is_err());
    drop(tx);
    assert!(r.account_by_username("second").await.unwrap().is_none());
}
#[tokio::test]
async fn status_handoff_is_transactional_and_revision_guarded() {
    let f = Fixture::new().await;
    let id = f.active("member").await;
    let r = f.repo();
    let session = r.fixture_session(&id, 100, "browser").await.unwrap();
    let old = r.account_by_id(&id).await.unwrap().unwrap()["generation"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut tx = r.begin().await.unwrap();
    r.apply_access_in(
        &mut tx,
        &id,
        AccessMutation {
            expected_revision: 1,
            status: AccountStatus::Disabled,
            role: "user",
            tier_id: "free",
            tier_until: None,
            sources: None,
            profile_is_admin: false,
        },
    )
    .await
    .unwrap();
    tx.0.rollback().await.unwrap();
    assert!(r
        .authenticate_session(&session.token, 100, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_some());
    let mut tx = r.begin().await.unwrap();
    assert!(r
        .apply_access_in(
            &mut tx,
            &id,
            AccessMutation {
                expected_revision: 999,
                status: AccountStatus::Disabled,
                role: "user",
                tier_id: "free",
                tier_until: None,
                sources: None,
                profile_is_admin: false
            }
        )
        .await
        .is_err());
    tx.0.rollback().await.unwrap();
    let mut tx = r.begin().await.unwrap();
    r.apply_access_in(
        &mut tx,
        &id,
        AccessMutation {
            expected_revision: 1,
            status: AccountStatus::Disabled,
            role: "user",
            tier_id: "free",
            tier_until: None,
            sources: None,
            profile_is_admin: false,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_ne!(
        r.account_state(&id).await.unwrap().unwrap()["generation"],
        old
    );
    assert_eq!(
        r.identity(&id).await.unwrap().unwrap().status,
        AccountStatus::Disabled
    );
    assert!(r
        .authenticate_session(&session.token, 100, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_none());
}
#[tokio::test]
async fn duration_policy_rejects_guest_and_invalid_values() {
    let f = Fixture::new().await;
    let id = f.active("member").await;
    let r = f.repo();
    assert!(r.set_session_days(&id, 2).await.is_err());
    r.set_session_days(&id, 7).await.unwrap();
    assert_eq!(r.session_days(&id).await.unwrap(), 7);
    let guest = r.fixture_guest().await.unwrap();
    assert!(r
        .set_session_days(guest["user_id"].as_str().unwrap(), 7)
        .await
        .is_err());
}

#[tokio::test]
async fn access_handoff_preserves_credentials_and_rolls_back_with_caller() {
    let f = Fixture::new().await;
    let id = f.active("handoff").await;
    let r = f.repo();
    let before = r.account_by_id(&id).await.unwrap().unwrap();
    let mut tx = r.begin().await.unwrap();
    let result = r
        .apply_access_in(
            &mut tx,
            &id,
            AccessMutation {
                expected_revision: 1,
                status: AccountStatus::Disabled,
                role: "user",
                tier_id: "free",
                tier_until: None,
                sources: None,
                profile_is_admin: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(result["status"], "disabled");
    assert!(result.get("password_hash").is_none());
    assert_ne!(result["generation"], before["generation"]);
    tx.0.rollback().await.unwrap();
    assert_eq!(r.account_by_id(&id).await.unwrap().unwrap(), before);
    let mut tx = r.begin().await.unwrap();
    assert!(r
        .apply_access_in(
            &mut tx,
            &id,
            AccessMutation {
                expected_revision: 99,
                status: AccountStatus::Disabled,
                role: "user",
                tier_id: "free",
                tier_until: None,
                sources: None,
                profile_is_admin: false,
            }
        )
        .await
        .is_err());
    tx.0.rollback().await.unwrap();
    let mut tx = r.begin().await.unwrap();
    r.apply_access_in(
        &mut tx,
        &id,
        AccessMutation {
            expected_revision: 1,
            status: AccountStatus::Disabled,
            role: "user",
            tier_id: "free",
            tier_until: None,
            sources: None,
            profile_is_admin: false,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let after = r.account_by_id(&id).await.unwrap().unwrap();
    assert_eq!(after["password_hash"], before["password_hash"]);
    assert_eq!(after["access_revision"], 2);
}
#[tokio::test]
async fn principal_projection_never_exposes_passwords_and_keeps_version() {
    let f = Fixture::new().await;
    let id = f.active("projection").await;
    let r = f.repo();
    let raw = r.account_by_id(&id).await.unwrap().unwrap();
    let state = r.account_state(&id).await.unwrap().unwrap();
    assert!(state.get("password_hash").is_none());
    assert_eq!(state["generation"], raw["generation"]);
    assert_eq!(state["status"], "active");
    assert_eq!(state["role"], "user");
    let guest = r.fixture_guest().await.unwrap();
    assert!(guest["generation"].is_string());
    assert!(guest.get("password_hash").is_none());
}

struct ApiHost {
    admin: std::sync::atomic::AtomicBool,
    gate: webagent_gate::Gate,
    /// Notifications page entries written, as (user, message).
    notices: std::sync::Mutex<Vec<(String, String)>>,
}
impl crate::api::Host for ApiHost {
    fn initial_guest_access(&self) -> InitialAccess<'_> {
        InitialAccess {
            role: "guest",
            tier_id: "anonymous",
            profile_is_admin: false,
        }
    }
    fn administrator_account(&self, _record: &Value) -> crate::api::Result<bool> {
        Ok(self.admin.load(Ordering::SeqCst))
    }
    fn registration_policy(&self) -> crate::api::Result<Value> {
        Ok(json!({"registration":"restricted","revision":1}))
    }
    fn set_registration_policy(
        &self,
        _registration: &str,
        _expected: Option<u64>,
    ) -> crate::api::Result<()> {
        Err(anyhow::anyhow!("Not used by this management fixture").into())
    }
    async fn create_administrator<'a>(
        &'a self,
        _username: &'a str,
        _hash: &'a str,
        _generation: &'a str,
    ) -> crate::api::Result<()> {
        Err(anyhow::anyhow!("Not used by this management fixture").into())
    }
    async fn activate_registered_user<'a>(&'a self, _id: &'a str) -> crate::api::Result<()> {
        Err(anyhow::anyhow!("Not used by this management fixture").into())
    }

    fn initial_user_access(&self) -> crate::InitialAccess<'_> {
        fixture_user_access()
    }
    async fn administrator<'a>(&'a self, _identity: &'a Value) -> crate::api::Result<()> {
        if self.admin.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(crate::api::Error::Public(
                axum::http::StatusCode::FORBIDDEN,
                "Administrator required".into(),
            ))
        }
    }
    fn account_view(&self, record: &Value) -> crate::api::Result<Value> {
        Ok(
            json!({"user_id":record["user_id"],"username":record["username"],"status":record["status"],"role":record["role"],"tier_id":record["tier_id"],"access_revision":record["access_revision"]}),
        )
    }
    async fn user_counts<'a>(&'a self, _user: &'a str) -> crate::api::Result<(i64, i64)> {
        Ok((0, 0))
    }
    async fn account_notice<'a>(
        &'a self,
        user: &'a str,
        message: &'a str,
    ) -> crate::api::Result<()> {
        self.notices
            .lock()
            .unwrap()
            .push((user.to_owned(), message.to_owned()));
        Ok(())
    }
    fn gate(&self) -> &webagent_gate::Gate {
        &self.gate
    }
}
#[tokio::test]
async fn native_account_controller_rechecks_host_authority_and_redacts_credentials() {
    let f = Fixture::new().await;
    let r = f.repo();
    let host = ApiHost {
        admin: std::sync::atomic::AtomicBool::new(false),
        gate: webagent_gate::Gate::new(),
        notices: std::sync::Mutex::default(),
    };
    let identity = json!({"_user_id":"admin"});
    let result = crate::api::create_account(
        &r,
        &host,
        &identity,
        crate::api::NewAccount {
            username: "controller".into(),
            password: "fixture-password".into(),
        },
    )
    .await;
    assert!(matches!(
        result,
        Err(crate::api::Error::Public(
            axum::http::StatusCode::FORBIDDEN,
            _
        ))
    ));
    assert!(r.all_user_ids().await.unwrap().is_empty());
    host.admin.store(true, Ordering::SeqCst);
    let result = crate::api::create_account(
        &r,
        &host,
        &identity,
        crate::api::NewAccount {
            username: "controller".into(),
            password: "fixture-password".into(),
        },
    )
    .await
    .unwrap()
    .0;
    assert!(result["account"].get("password_hash").is_none());
    assert!(crate::api::accounts(&r, &host, &identity).await.unwrap().0["accounts"].is_array());
    host.admin.store(false, Ordering::SeqCst);
    assert!(crate::api::accounts(&r, &host, &identity).await.is_err());
    assert!(serde_json::from_value::<crate::api::NewAccount>(
        json!({"username":"other","password":"fixture-password","role":"administrator"})
    )
    .is_err());
}

#[tokio::test]
async fn credentials_and_sessions_cannot_cross_persisted_identity_bindings() {
    let f = Fixture::new().await;
    let r = f.repo();
    let hash = hash_password("fixture-password".into()).await.unwrap();
    let created = r.fixture_user("bound-user", &hash).await.unwrap();
    let id = created["user_id"].as_str().unwrap();
    let mut account = r.account_by_id(id).await.unwrap().unwrap();
    account["status"] = json!("active");
    account["is_approved"] = json!(true);
    f.save(id, &account).await;
    let session = r.fixture_session(id, 100, "browser").await.unwrap();
    account["username"] = json!("different-user");
    f.save(id, &account).await;
    assert!(r
        .verify_credentials("bound-user", "fixture-password".into())
        .await
        .unwrap()
        .is_none());
    account["user_id"] = json!("foreign_identity");
    f.save(id, &account).await;
    assert!(r
        .authenticate_session(&session.token, 100, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_none());
    assert!(r.fixture_session(id, 100, "browser").await.is_err());
}
#[tokio::test]
async fn invalid_duration_cannot_overflow_or_issue_a_session() {
    let f = Fixture::new().await;
    let id = f.active("duration-overflow").await;
    let r = f.repo();
    let mut profile = r.user_profile(&id).await.unwrap().unwrap();
    profile["session_days"] = json!(u64::MAX);
    sqlx::query("UPDATE user_profiles SET value=? WHERE user_id=?")
        .bind(f.codec.seal(&profile).unwrap())
        .bind(&id)
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(r.fixture_session(&id, 100, "browser").await.is_err());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM docs WHERE key LIKE 'auth:%'")
            .fetch_one(&f.pool)
            .await
            .unwrap(),
        0
    );
}

/// The onboarding agent's guest rules, as the app resolves them for a new guest.
fn onboarding_target() -> crate::GuestTarget {
    crate::GuestTarget {
        agent: "shared_default".into(),
        tier_ceiling: None,
        own_cap: None,
        app_wide: true,
        retention_days: 30,
    }
}
fn fixture_user_access() -> InitialAccess<'static> {
    InitialAccess {
        role: "user",
        tier_id: "free",
        profile_is_admin: false,
    }
}
impl Repository<'_, &Codec> {
    async fn fixture_user(&self, username: &str, hash: &str) -> Result<Value> {
        self.create_user_account(username, hash, fixture_user_access())
            .await
    }
    async fn fixture_guest(&self) -> Result<Value> {
        self.create_guest_account(InitialAccess {
            role: "guest",
            tier_id: "anonymous",
            profile_is_admin: false,
        })
        .await
    }
    async fn fixture_admin_in(
        &self,
        tx: &mut crate::AccountTransaction,
        username: &str,
        hash: &str,
        generation: &str,
    ) -> Result<()> {
        self.create_admin_in(
            tx,
            username,
            hash,
            generation,
            InitialAccess {
                role: "administrator",
                tier_id: "administrator",
                profile_is_admin: true,
            },
        )
        .await
    }
}

impl Repository<'_, &Codec> {
    async fn fixture_session(
        &self,
        user: &str,
        now: u64,
        user_agent: &str,
    ) -> Result<IssuedSession> {
        let account = self
            .account_by_id(user)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Account not found"))?;
        let identity = crate::identity(&account)?;
        anyhow::ensure!(
            identity.user_id == user && account["is_approved"] == true,
            "Account identity mismatch"
        );
        let generation = account["generation"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Account has no version"))?;
        let duration = if account["role"] == "guest" {
            30 * 86400
        } else {
            self.session_days(user)
                .await?
                .checked_mul(86400)
                .ok_or_else(|| anyhow::anyhow!("Session duration overflow"))?
        };
        self.issue_versioned_session(&identity, generation, now, user_agent, duration, None)
            .await
    }
}
#[tokio::test]
async fn password_rotation_cannot_refresh_an_old_credential_proof() {
    let f = Fixture::new().await;
    let r = f.repo();
    let hash = hash_password("fixture-password".into()).await.unwrap();
    let created = r.fixture_user("proof-owner", &hash).await.unwrap();
    let id = created["user_id"].as_str().unwrap();
    let mut account = r.account_by_id(id).await.unwrap().unwrap();
    account["status"] = json!("active");
    account["is_approved"] = json!(true);
    f.save(id, &account).await;
    let proof = r
        .verify_credentials("proof-owner", "fixture-password".into())
        .await
        .unwrap()
        .unwrap();
    let next_hash = hash_password("next-fixture-password".into()).await.unwrap();
    r.replace_user_password(
        id,
        account["generation"].as_str().unwrap(),
        &next_hash,
        "next-generation",
    )
    .await
    .unwrap();
    let stale_session = r
        .issue_verified_session(proof, 100, "browser")
        .await
        .unwrap();
    assert!(r
        .authenticate_session(&stale_session.token, 100, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_none());
    assert!(r
        .verify_credentials("proof-owner", "fixture-password".into())
        .await
        .unwrap()
        .is_none());
    let proof = r
        .verify_credentials("proof-owner", "next-fixture-password".into())
        .await
        .unwrap()
        .unwrap();
    let session = r
        .issue_verified_session(proof, 100, "browser")
        .await
        .unwrap();
    assert!(r
        .authenticate_session(&session.token, 100, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_some());
}

#[test]
fn registration_field_defaults_and_updates_preserve_shared_policy() {
    assert_eq!(
        RegistrationMode::from_legacy(None),
        RegistrationMode::Restricted
    );
    assert_eq!(
        RegistrationMode::from_legacy(Some(&json!({"access_mode":"public_registered"}))),
        RegistrationMode::Open
    );
    let mut policy = json!({"registration":"restricted","revision":42,"pages":{"main":{"chat":"registered"}},"extension":{"future":true}});
    let before = policy.clone();
    RegistrationMode::Open.write_policy(&mut policy).unwrap();
    assert_eq!(policy["registration"], "open");
    for field in ["revision", "pages", "extension"] {
        assert_eq!(policy[field], before[field]);
    }
    assert!(RegistrationMode::from_policy(&json!({"registration":"invalid"})).is_err());
}

#[tokio::test]
async fn administrative_session_controller_redacts_and_revokes_only_the_target_account() {
    let f = Fixture::new().await;
    let first = f.active("session-owner").await;
    let second = f.active("other-session-owner").await;
    let repo = f.repo();
    let first_session = repo
        .fixture_session(&first, 100, "first browser")
        .await
        .unwrap();
    let second_session = repo
        .fixture_session(&second, 100, "second browser")
        .await
        .unwrap();
    let host = ApiHost {
        admin: std::sync::atomic::AtomicBool::new(true),
        gate: webagent_gate::Gate::new(),
        notices: std::sync::Mutex::default(),
    };
    let identity = json!({"_user_id":"admin"});
    let listing = crate::api::account_sessions(&repo, &host, &identity, &first, 100)
        .await
        .unwrap()
        .0;
    let sessions = listing["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["id"], first_session.id);
    for private in ["key", "generation", "csrf", "token", "user_id"] {
        assert!(sessions[0].get(private).is_none());
    }
    let wrong = crate::api::revoke_account_session(
        &repo,
        &host,
        &identity,
        &first,
        &second_session.id,
        100,
    )
    .await;
    assert!(matches!(
        wrong,
        Err(crate::api::Error::Public(
            axum::http::StatusCode::BAD_REQUEST,
            _
        ))
    ));
    assert!(repo
        .authenticate_session(&first_session.token, 100, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_some());
    assert!(repo
        .authenticate_session(&second_session.token, 100, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        crate::api::revoke_account_session(&repo, &host, &identity, &first, &first_session.id, 100)
            .await
            .unwrap()
            .0,
        json!({"revoked":true})
    );
    assert!(repo
        .authenticate_session(&first_session.token, 100, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_none());
    assert!(repo
        .authenticate_session(&second_session.token, 100, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_some());
}

struct AuthHost<'a> {
    fixture: &'a Fixture,
    policy: std::sync::Mutex<Value>,
    gate: webagent_gate::Gate,
    administrator_allowed: std::sync::atomic::AtomicBool,
}
impl<'a> AuthHost<'a> {
    fn new(fixture: &'a Fixture) -> Self {
        Self {
            fixture,
            policy: std::sync::Mutex::new(
                json!({"registration":"restricted","revision":1,"extension":{"preserve":true}}),
            ),
            gate: webagent_gate::Gate::new(),
            administrator_allowed: std::sync::atomic::AtomicBool::new(true),
        }
    }
}
impl crate::api::Host for AuthHost<'_> {
    fn initial_user_access(&self) -> InitialAccess<'_> {
        fixture_user_access()
    }
    fn initial_guest_access(&self) -> InitialAccess<'_> {
        InitialAccess {
            role: "guest",
            tier_id: "anonymous",
            profile_is_admin: false,
        }
    }
    async fn administrator<'a>(&'a self, _identity: &'a Value) -> crate::api::Result<()> {
        Ok(())
    }
    fn administrator_account(&self, record: &Value) -> crate::api::Result<bool> {
        Ok(record["user_id"] == "admin" && self.administrator_allowed.load(Ordering::SeqCst))
    }
    fn account_view(&self, record: &Value) -> crate::api::Result<Value> {
        Ok(
            json!({"user_id":record["user_id"],"username":record["username"],"status":record["status"],"role":record["role"],"tier_id":record["tier_id"],"access_revision":record["access_revision"]}),
        )
    }
    async fn user_counts<'a>(&'a self, _user: &'a str) -> crate::api::Result<(i64, i64)> {
        Ok((0, 0))
    }
    fn gate(&self) -> &webagent_gate::Gate {
        &self.gate
    }
    fn registration_policy(&self) -> crate::api::Result<Value> {
        Ok(self.policy.lock().unwrap().clone())
    }
    fn set_registration_policy(
        &self,
        registration: &str,
        expected: Option<u64>,
    ) -> crate::api::Result<()> {
        let mut policy = self.policy.lock().unwrap();
        let revision = policy["revision"].as_u64().unwrap();
        if expected.is_some_and(|value| value != revision) {
            return Err(anyhow::anyhow!("Policy revision changed").into());
        }
        RegistrationMode::from_policy(&json!({"registration":registration}))?
            .write_policy(&mut policy)?;
        policy["revision"] = json!(revision + 1);
        Ok(())
    }
    async fn create_administrator<'a>(
        &'a self,
        username: &'a str,
        hash: &'a str,
        generation: &'a str,
    ) -> crate::api::Result<()> {
        let repo = self.fixture.repo();
        let mut tx = repo.begin().await?;
        repo.create_admin_in(
            &mut tx,
            username,
            hash,
            generation,
            InitialAccess {
                role: "administrator",
                tier_id: "administrator",
                profile_is_admin: true,
            },
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
    async fn activate_registered_user<'a>(&'a self, id: &'a str) -> crate::api::Result<()> {
        let repo = self.fixture.repo();
        let mut tx = repo.begin().await?;
        repo.apply_access_in(
            &mut tx,
            id,
            AccessMutation {
                expected_revision: 1,
                status: AccountStatus::Active,
                role: "user",
                tier_id: "free",
                tier_until: None,
                sources: None,
                profile_is_admin: false,
            },
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
async fn controller_response(response: axum::response::Response) -> (axum::http::HeaderMap, Value) {
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), 16384)
        .await
        .unwrap();
    (headers, serde_json::from_slice(&bytes).unwrap())
}
fn controller_token(headers: &axum::http::HeaderMap) -> String {
    headers["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .strip_prefix("v3_session=")
        .unwrap()
        .into()
}
async fn controller_identity(
    repo: &Repository<'_, &Codec>,
    token: &str,
    now: u64,
    mode: RegistrationMode,
) -> Value {
    let session = repo
        .authenticate_session(token, now, mode)
        .await
        .unwrap()
        .unwrap();
    let mut doc = session.document;
    doc["_user_id"] = json!(session.identity.user_id);
    doc["_auth_key"] = json!(session.key);
    doc["_role"] = repo
        .account_state(doc["_user_id"].as_str().unwrap())
        .await
        .unwrap()
        .unwrap()["role"]
        .clone();
    doc
}
#[tokio::test]
async fn native_authentication_controllers_keep_setup_policy_password_and_session_contracts() {
    use crate::api::Error;
    use axum::http::{HeaderMap, StatusCode};
    let f = Fixture::new().await;
    let repo = f.repo();
    let host = AuthHost::new(&f);
    let attempts = LoginAttempts::default();
    let mut headers = HeaderMap::new();
    headers.insert("host", "native.test".parse().unwrap());
    assert_eq!(
        crate::authentication_api::setup_status(&repo)
            .await
            .unwrap()
            .0,
        json!({"initialized":false})
    );
    let response = crate::authentication_api::setup_admin(
        &repo,
        &host,
        &attempts,
        &headers,
        &json!({"username":"controller-owner","password":concat!("fixture-contr", "oller-password")}),
        true, crate::AdmissionContext { now: 100, client: std::net::IpAddr::from([127,0,0,1]) })
    .await
    .unwrap();
    let (cookie, body) = controller_response(response).await;
    assert!(cookie["set-cookie"].to_str().unwrap().ends_with("; Secure"));
    assert!(body["csrf_token"].is_string());
    let token = controller_token(&cookie);
    let doc = controller_identity(&repo, &token, 100, RegistrationMode::Restricted).await;
    assert_eq!(
        crate::authentication_api::setup_status(&repo)
            .await
            .unwrap()
            .0,
        json!({"initialized":true})
    );
    let duplicate = crate::authentication_api::setup_admin(
        &repo,
        &host,
        &attempts,
        &headers,
        &json!({"password":concat!("another-fixt", "ure-password")}),
        true,
        crate::AdmissionContext {
            now: 100,
            client: std::net::IpAddr::from([127, 0, 0, 1]),
        },
    )
    .await;
    assert!(matches!(
        duplicate,
        Err(Error::Public(StatusCode::CONFLICT, _))
    ));
    let me = crate::authentication_api::me(&repo, &host, &doc)
        .await
        .unwrap()
        .0;
    assert_eq!(me["user"], "controller-owner");
    assert_eq!(me["is_admin"], true);
    assert!(me.get("password_hash").is_none());
    assert!(me.get("generation").is_none());
    assert_eq!(
        crate::self_service::session_policy(&repo, &doc)
            .await
            .unwrap()
            .0,
        json!({"days":1})
    );
    assert_eq!(
        crate::self_service::update_session_policy(&repo, &doc, &json!({"days":7}))
            .await
            .unwrap()
            .0,
        json!({"days":7})
    );
    assert!(matches!(
        crate::self_service::update_session_policy(&repo, &doc, &json!({"days":2})).await,
        Err(Error::Public(StatusCode::BAD_REQUEST, _))
    ));
    let second = crate::authentication_api::login(
        &repo,
        &host,
        &attempts,
        &headers,
        &json!({"username":"controller-owner","password":concat!("fixture-contr", "oller-password")}),
        true, crate::AdmissionContext { now: 101, client: std::net::IpAddr::from([127,0,0,1]) })
    .await
    .unwrap();
    let (second_cookie, _) = controller_response(second).await;
    assert!(second_cookie["set-cookie"]
        .to_str()
        .unwrap()
        .contains("Max-Age=604800"));
    let second_token = controller_token(&second_cookie);
    let second_session = repo
        .authenticate_session(&second_token, 101, RegistrationMode::Restricted)
        .await
        .unwrap()
        .unwrap();
    // A password sign-in is a fresh proof for connecting an outside agent.
    assert_eq!(second_session.document["authenticated_at"], 101);
    let second_id = second_session.document["id"].as_str().unwrap();
    let listing = crate::self_service::list_auth_sessions(&repo, &doc, 101)
        .await
        .unwrap()
        .0;
    assert_eq!(listing["sessions"].as_array().unwrap().len(), 2);
    assert_eq!(
        listing["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|session| session["current"] == true)
            .count(),
        1
    );
    assert_eq!(
        crate::self_service::revoke_auth_session(&repo, &doc, second_id, 101)
            .await
            .unwrap()
            .0["current"],
        false
    );
    assert!(repo
        .authenticate_session(&second_token, 101, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_none());
    let attempts = crate::LoginAttempts::default();
    let invalid = json!({"current_password":concat!("wrong-", "fixture-value"),"new_password":concat!("next-", "controller-password")});
    for _ in 0..5 {
        assert!(matches!(
            crate::self_service::change_password(&repo, &host, &doc, &invalid, &attempts, 100)
                .await,
            Err(crate::api::Error::Public(
                axum::http::StatusCode::FORBIDDEN,
                _
            ))
        ));
    }
    assert!(matches!(
        crate::self_service::change_password(&repo, &host, &doc, &invalid, &attempts, 100).await,
        Err(crate::api::Error::Public(
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            _
        ))
    ));
    assert!(matches!(
        crate::self_service::change_password(&repo, &host, &doc, &invalid, &attempts, 160).await,
        Err(crate::api::Error::Public(
            axum::http::StatusCode::FORBIDDEN,
            _
        ))
    ));
    assert_eq!(crate::self_service::change_password(&repo,&host,&doc,&json!({"current_password":"fixture-controller-password","new_password":"next-controller-password"}), &crate::LoginAttempts::default(), 100).await.unwrap().0["sign_in_required"],true);
    assert!(repo
        .authenticate_session(&token, 101, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_none());
    assert!(matches!(
        crate::authentication_api::login(
            &repo,
            &host,
            &attempts,
            &headers,
            &json!({"username":"controller-owner","password":concat!("fixture-contr", "oller-password")}),
            true, crate::AdmissionContext { now: 102, client: std::net::IpAddr::from([127,0,0,1]) })
        .await,
        Err(Error::Public(StatusCode::UNAUTHORIZED, _))
    ));
    let next = crate::authentication_api::login(
        &repo,
        &host,
        &attempts,
        &headers,
        &json!({"username":"controller-owner","password":concat!("next-control", "ler-password")}),
        true,
        crate::AdmissionContext {
            now: 103,
            client: std::net::IpAddr::from([127, 0, 0, 1]),
        },
    )
    .await
    .unwrap();
    let (next_cookie, _) = controller_response(next).await;
    let next_token = controller_token(&next_cookie);
    let mut logout_headers = HeaderMap::new();
    logout_headers.insert(
        "cookie",
        format!("v3_session={next_token}").parse().unwrap(),
    );
    crate::authentication_api::logout(&repo, &logout_headers)
        .await
        .unwrap();
    assert!(repo
        .authenticate_session(&next_token, 103, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_none());
}
#[tokio::test]
async fn native_registration_controllers_keep_pending_activation_guest_recovery_and_live_policy() {
    use crate::api::{Error, Host};
    use axum::http::{HeaderMap, StatusCode};
    let f = Fixture::new().await;
    let repo = f.repo();
    let host = AuthHost::new(&f);
    let attempts = LoginAttempts::default();
    let hash = hash_password("fixture-controller-password".into())
        .await
        .unwrap();
    host.create_administrator("root", &hash, "initial")
        .await
        .unwrap();
    let headers = HeaderMap::new();
    let response=crate::registration_api::register(&repo,&host,&attempts,&headers,&json!({"username":"pending-member","password":concat!("fixture-mem", "ber-password"),"display_name":"Pending member"}),true, crate::AdmissionContext { now: 100, client: std::net::IpAddr::from([127,0,0,1]) }).await.unwrap();
    let (pending_headers, pending) = controller_response(response).await;
    assert!(!pending_headers.contains_key("set-cookie"));
    assert_eq!(pending["pending_approval"], true);
    assert!(repo
        .verify_credentials("pending-member", "fixture-member-password".into())
        .await
        .unwrap()
        .is_none());
    let admin = json!({"_user_id":"admin"});
    assert_eq!(
        crate::registration_api::set_mode(
            &host,
            &admin,
            &json!({"access_mode":"public_registered","expected_revision":1}),
        )
        .await
        .unwrap()
        .0["guest_access"],
        true
    );
    assert_eq!(
        crate::registration_api::access_mode(&host).await.unwrap().0["guest_access"],
        true
    );
    assert!(matches!(
        crate::registration_api::set_mode(
            &host,
            &admin,
            &json!({"access_mode":"admin_approval","expected_revision":1})
        )
        .await,
        Err(Error::Public(StatusCode::CONFLICT, _))
    ));
    for _ in 0..5 {
        assert!(
            attempts
                .admit(
                    crate::Admission::Login,
                    std::net::IpAddr::from([127, 0, 0, 1]),
                    "active-member",
                    100
                )
                .await
        );
    }
    let response=crate::registration_api::register(&repo,&host,&attempts,&headers,&json!({"username":"active-member","password":concat!("fixture-mem", "ber-password"),"role":"administrator"}),true, crate::AdmissionContext { now: 100, client: std::net::IpAddr::from([127,0,0,1]) }).await.unwrap();
    let (member_headers, _) = controller_response(response).await;
    let member_token = controller_token(&member_headers);
    let member = repo
        .authenticate_session(&member_token, 100, RegistrationMode::Open)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        repo.account_state(&member.identity.user_id)
            .await
            .unwrap()
            .unwrap()["role"],
        "user"
    );
    let guest = crate::registration_api::guest_login(
        &repo,
        &host,
        &attempts,
        &headers,
        true,
        crate::AdmissionContext {
            now: 100,
            client: std::net::IpAddr::from([127, 0, 0, 1]),
        },
        false,
        Some(onboarding_target()),
        None,
    )
    .await
    .unwrap();
    let (first_headers, first) = controller_response(guest).await;
    let first_token = controller_token(&first_headers);
    let mut recovered_headers = HeaderMap::new();
    recovered_headers.insert(
        "cookie",
        format!("v3_session={first_token}").parse().unwrap(),
    );
    let recovered = crate::registration_api::guest_login(
        &repo,
        &host,
        &attempts,
        &recovered_headers,
        true,
        crate::AdmissionContext {
            now: 100,
            client: std::net::IpAddr::from([127, 0, 0, 1]),
        },
        false,
        Some(onboarding_target()),
        Some("Ana"),
    )
    .await
    .unwrap();
    let (next_headers, next) = controller_response(recovered).await;
    let next_token = controller_token(&next_headers);
    assert_eq!(next["user_id"], first["user_id"]);
    // A guest without a name gets the one typed; from then on it stays.
    let guest_id = first["user_id"].as_str().unwrap();
    let mut cookie = HeaderMap::new();
    cookie.insert(
        "cookie",
        format!("v3_session={next_token}").parse().unwrap(),
    );
    assert_eq!(
        repo.user_profile(guest_id).await.unwrap().unwrap()["display_name"],
        "Ana"
    );
    let again = crate::registration_api::guest_login(
        &repo,
        &host,
        &attempts,
        &cookie,
        true,
        crate::AdmissionContext {
            now: 100,
            client: std::net::IpAddr::from([127, 0, 0, 1]),
        },
        false,
        Some(onboarding_target()),
        Some("Eve"),
    )
    .await
    .unwrap();
    let (next_headers, _) = controller_response(again).await;
    let next_token = controller_token(&next_headers);
    assert_eq!(
        repo.user_profile(guest_id).await.unwrap().unwrap()["display_name"],
        "Ana"
    );
    assert!(next_token != first_token);
    assert!(repo
        .authenticate_session(&first_token, 100, RegistrationMode::Open)
        .await
        .unwrap()
        .is_none());
    assert!(repo
        .authenticate_session(&next_token, 100, RegistrationMode::Open)
        .await
        .unwrap()
        .is_some());
    let mut member_cookie = HeaderMap::new();
    member_cookie.insert(
        "cookie",
        format!("v3_session={member_token}").parse().unwrap(),
    );
    assert!(matches!(
        crate::registration_api::guest_login(
            &repo,
            &host,
            &attempts,
            &member_cookie,
            true,
            crate::AdmissionContext {
                now: 100,
                client: std::net::IpAddr::from([127, 0, 0, 1])
            },
            false,
            Some(onboarding_target()),
            None
        )
        .await,
        Err(Error::Public(StatusCode::CONFLICT, _))
    ));
    assert_eq!(
        crate::registration_api::set_mode(
            &host,
            &admin,
            &json!({"access_mode":"admin_approval","expected_revision":2}),
        )
        .await
        .unwrap()
        .0["guest_access"],
        false
    );
    assert!(repo
        .authenticate_session(&next_token, 100, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_none());
    assert!(matches!(
        crate::registration_api::guest_login(
            &repo,
            &host,
            &attempts,
            &headers,
            true,
            crate::AdmissionContext {
                now: 100,
                client: std::net::IpAddr::from([127, 0, 0, 1])
            },
            false,
            Some(onboarding_target()),
            None
        )
        .await,
        Err(Error::Public(StatusCode::FORBIDDEN, _))
    ));
}
#[test]
fn a_guest_name_is_short_and_plain() {
    use crate::registration_api::guest_name;
    let long = "x".repeat(41);
    for bad in [
        "",
        "  ",
        "a\nb",
        "a\u{7}b",
        "a\u{2028}b",
        "a\u{202e}b",
        long.as_str(),
    ] {
        assert_eq!(guest_name(bad), None, "{bad:?}");
    }
    assert_eq!(guest_name(" Ana Lee "), Some("Ana Lee"));
    assert_eq!(guest_name(&long[1..]), Some(&long[1..]));
}
#[tokio::test]
async fn session_candidate_defers_only_generation_check_and_never_exposes_credentials() {
    let f = Fixture::new().await;
    let user = f.active("candidate-owner").await;
    let repo = f.repo();
    let session = repo.fixture_session(&user, 100, "browser").await.unwrap();
    let mut account = repo.account_by_id(&user).await.unwrap().unwrap();
    account["generation"] = json!("rotated");
    f.save(&user, &account).await;
    let candidate = repo
        .inspect_session(&session.token, 100)
        .await
        .unwrap()
        .unwrap();
    assert!(candidate.account_state().get("password_hash").is_none());
    assert_eq!(candidate.account_state()["status"], "active");
    assert!(candidate.finish().is_none());
    account["status"] = json!("disabled");
    f.save(&user, &account).await;
    assert!(repo
        .inspect_session(&session.token, 100)
        .await
        .unwrap()
        .is_none());
}
#[test]
fn authorization_role_catalog_is_not_embedded_in_the_persistence_contract() {
    assert!(InitialAccess {
        role: "external_role",
        tier_id: "external_tier",
        profile_is_admin: false
    }
    .validate()
    .is_ok());
    assert!(InitialAccess {
        role: "bad role",
        tier_id: "external_tier",
        profile_is_admin: false
    }
    .validate()
    .is_err());
}
#[tokio::test]
async fn cloned_login_budgets_share_the_existing_window() {
    let budget = LoginAttempts::default();
    let peer = budget.clone();
    for _ in 0..4 {
        assert!(
            budget
                .admit(
                    crate::Admission::Login,
                    std::net::IpAddr::from([127, 0, 0, 1]),
                    "member",
                    100
                )
                .await
        );
    }
    assert!(
        peer.admit(
            crate::Admission::Login,
            std::net::IpAddr::from([127, 0, 0, 1]),
            "member",
            100
        )
        .await
    );
    assert!(
        !budget
            .admit(
                crate::Admission::Login,
                std::net::IpAddr::from([127, 0, 0, 1]),
                "member",
                100
            )
            .await
    );
    assert!(
        !peer
            .admit(
                crate::Admission::Login,
                std::net::IpAddr::from([127, 0, 0, 1]),
                "member",
                100
            )
            .await
    );
}

#[tokio::test]
async fn existing_admin_import_preserves_credentials_profiles_and_rollback_material() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let legacy = json!({"username":"imported-operator","password_hash":"legacy-fixture-hash","generation":"legacy-generation"});
    let blob = f.codec.seal(&legacy).unwrap();
    sqlx::query("INSERT INTO docs(key,value) VALUES('admin',?)")
        .bind(&blob)
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(repo.legacy_admin_exists().await.unwrap());
    repo.import_original_admin().await.unwrap();
    repo.import_original_admin().await.unwrap();
    let account = repo
        .account_by_username("imported-operator")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account["user_id"], "admin");
    assert_eq!(account["password_hash"], legacy["password_hash"]);
    assert_eq!(account["generation"], legacy["generation"]);
    assert_eq!(
        repo.user_profile("admin").await.unwrap().unwrap()["default_agent_id"],
        "shared_default"
    );
    let retained: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='admin'")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(retained, blob);
    let public = repo
        .account_state_by_username("imported-operator")
        .await
        .unwrap()
        .unwrap();
    assert!(public.get("password_hash").is_none());
}
#[tokio::test]
async fn trusted_browser_issuance_keeps_inspected_generation_and_account_status() {
    let f = Fixture::new().await;
    let id = f.active("trusted-browser-owner").await;
    let repo = f.repo();
    let mut account = repo.account_by_id(&id).await.unwrap().unwrap();
    let generation = account["generation"].as_str().unwrap().to_owned();
    let session = repo
        .issue_trusted_browser_session(
            &id,
            &generation,
            100,
            "bounded trusted browser",
            600,
            fixture_binding(),
        )
        .await
        .unwrap();
    assert_eq!(session.expires, 700);
    // The sign-in record names its kind and what it is bound to (S3).
    let record = repo.auth_document(&session.token).await.unwrap().unwrap();
    assert_eq!(record["kind"], AGENT_BROWSER_KIND);
    assert_eq!(record["agent_id"], "shared_default");
    assert_eq!(record["allowed_session_ids"], json!([]));
    assert!(repo
        .authenticate_session(&session.token, 100, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_some());
    account["generation"] = json!("rotated-browser-generation");
    f.save(&id, &account).await;
    assert!(repo
        .issue_trusted_browser_session(&id, &generation, 100, "browser", 600, fixture_binding())
        .await
        .is_err());
    assert!(repo
        .authenticate_session(&session.token, 100, RegistrationMode::Restricted)
        .await
        .unwrap()
        .is_none());
    account["status"] = json!("disabled");
    f.save(&id, &account).await;
    assert!(repo
        .issue_trusted_browser_session(
            &id,
            "rotated-browser-generation",
            100,
            "browser",
            600,
            fixture_binding()
        )
        .await
        .is_err());
}
#[tokio::test]
async fn initial_tier_repair_joins_transaction_and_preserves_identity_and_generation() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let guest = repo
        .create_guest_account(InitialAccess {
            role: "guest",
            tier_id: "free",
            profile_is_admin: false,
        })
        .await
        .unwrap();
    let id = guest["user_id"].as_str().unwrap();
    let before = repo.account_state(id).await.unwrap().unwrap();
    let mut tx = repo.begin().await.unwrap();
    repo.initialize_tier_assignment_in(&mut tx, "guest", "anonymous")
        .await
        .unwrap();
    drop(tx);
    assert_eq!(repo.account_state(id).await.unwrap().unwrap(), before);
    let mut tx = repo.begin().await.unwrap();
    repo.initialize_tier_assignment_in(&mut tx, "guest", "anonymous")
        .await
        .unwrap();
    repo.initialize_tier_assignment_in(&mut tx, "guest", "anonymous")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let after = repo.account_state(id).await.unwrap().unwrap();
    assert_eq!(after["user_id"], before["user_id"]);
    assert_eq!(after["generation"], before["generation"]);
    assert_eq!(after["tier_id"], "anonymous");
    assert_eq!(
        after["access_revision"].as_u64().unwrap(),
        before["access_revision"].as_u64().unwrap() + 1
    );
}

#[tokio::test]
async fn browser_session_references_keep_expiry_revocation_identity_and_namespace() {
    let f = Fixture::new().await;
    let id = f.active("reference-owner").await;
    let repo = f.repo();
    let first = repo
        .fixture_session(&id, 100, "source browser")
        .await
        .unwrap();
    let key = crate::sessions::auth_key(&first.token);
    let generation = repo.account_state(&id).await.unwrap().unwrap()["generation"].clone();
    assert!(repo
        .session_reference_live(&key, &id, &generation, 100)
        .await
        .unwrap());
    assert!(!repo
        .session_reference_live(&key, "other", &generation, 100)
        .await
        .unwrap());
    assert!(!repo
        .session_reference_live(&key, &id, &json!("wrong-generation"), 100)
        .await
        .unwrap());
    assert!(!repo
        .session_reference_live(&key, &id, &generation, first.expires)
        .await
        .unwrap());
    let doc = repo.auth_document(&first.token).await.unwrap().unwrap();
    sqlx::query("INSERT INTO docs(key,value) VALUES('notification_reader:fixture',?)")
        .bind(f.codec.seal(&doc).unwrap())
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(!repo
        .session_reference_live("notification_reader:fixture", &id, &generation, 100)
        .await
        .unwrap());
    let mut account = repo.account_by_id(&id).await.unwrap().unwrap();
    account["generation"] = json!("rotated-reference-generation");
    f.save(&id, &account).await;
    assert!(!repo
        .session_reference_live(&key, &id, &generation, 100)
        .await
        .unwrap());
    let next = repo
        .fixture_session(&id, 100, "next browser")
        .await
        .unwrap();
    let next_key = crate::sessions::auth_key(&next.token);
    let next_generation = account["generation"].clone();
    assert!(repo
        .session_reference_live(&next_key, &id, &next_generation, 100)
        .await
        .unwrap());
    repo.logout(&next.token).await.unwrap();
    assert!(!repo
        .session_reference_live(&next_key, &id, &next_generation, 100)
        .await
        .unwrap());
    let disabled = repo
        .fixture_session(&id, 100, "disabled browser")
        .await
        .unwrap();
    account["status"] = json!("disabled");
    f.save(&id, &account).await;
    assert!(!repo
        .session_reference_live(
            &crate::sessions::auth_key(&disabled.token),
            &id,
            &next_generation,
            100
        )
        .await
        .unwrap());
}

#[test]
fn password_minimum_counts_characters_and_bounds_bytes() {
    assert!(!crate::password_length_ok("short"));
    assert!(!crate::password_length_ok(&"é".repeat(7)));
    assert!(crate::password_length_ok(&"é".repeat(8)));
    assert!(!crate::password_length_ok(&"x".repeat(1025)));
}
#[tokio::test]
async fn login_protection_blocks_pairs_and_slows_accounts_from_live_policy() {
    use crate::api::Error;
    use axum::http::{HeaderMap, StatusCode};
    let f = Fixture::new().await;
    let repo = f.repo();
    let host = AuthHost::new(&f);
    host.policy.lock().unwrap()["login_protection"] = json!({
        "address": {"failures": 2, "block_seconds": 30},
        "account": {"failures": 3, "delay_seconds": 1, "max_delay_seconds": 1}
    });
    let attempts = LoginAttempts::default();
    let mut headers = HeaderMap::new();
    headers.insert("host", "native.test".parse().unwrap());
    let password = concat!("fixture-guard", "-password");
    let request = |n: u8| crate::AdmissionContext {
        now: 100,
        client: std::net::IpAddr::from([192, 0, 2, n]),
    };
    let (repo, host, attempts, headers) = (&repo, &host, &attempts, &headers);
    let login = |user: &'static str, secret: &'static str, n: u8| async move {
        let body = json!({"username": user, "password": secret});
        crate::authentication_api::login(repo, host, attempts, headers, &body, true, request(n))
            .await
    };
    crate::authentication_api::setup_admin(
        repo,
        host,
        attempts,
        headers,
        &json!({"username": "guard-owner", "password": password}),
        true,
        request(1),
    )
    .await
    .unwrap();
    let wrong = concat!("wrong-", "fixture-value");
    // Unthrottled failures measure this machine's password-check cost, so the timing
    // checks below compare the slowdown against it rather than a fixed second.
    let mut baseline = std::time::Duration::ZERO;
    for user in ["guard-owner", "nobody"] {
        for _ in 0..2 {
            let started = std::time::Instant::now();
            assert!(matches!(
                login(user, wrong, 1).await,
                Err(Error::Public(StatusCode::UNAUTHORIZED, _))
            ));
            baseline = baseline.max(started.elapsed());
        }
    }
    // The blocked pair is refused before the (correct) password is checked.
    let blocked = login("guard-owner", password, 1).await.unwrap();
    assert_eq!(blocked.status(), StatusCode::TOO_MANY_REQUESTS);
    let (blocked_headers, body) = controller_response(blocked).await;
    assert_eq!(blocked_headers["retry-after"], "30");
    assert_eq!(body["retry_after"], 30);
    assert!(body["error"].as_str().unwrap().contains("30 seconds"));
    let unknown = login("nobody", wrong, 1).await.unwrap();
    assert_eq!(unknown.status(), StatusCode::TOO_MANY_REQUESTS);
    // A third failure from another address starts the account-wide slowdown.
    assert!(matches!(
        login("guard-owner", wrong, 2).await,
        Err(Error::Public(StatusCode::UNAUTHORIZED, _))
    ));
    let started = std::time::Instant::now();
    assert!(matches!(
        login("guard-owner", wrong, 3).await,
        Err(Error::Public(StatusCode::UNAUTHORIZED, _))
    ));
    assert!(started.elapsed() >= std::time::Duration::from_secs(1));
    let started = std::time::Instant::now();
    let signed_in = login("guard-owner", password, 3).await.unwrap();
    assert_eq!(signed_in.status(), StatusCode::OK);
    assert!(started.elapsed() >= std::time::Duration::from_secs(1));
    // Success clears the account slowdown; the other address keeps its own block.
    let started = std::time::Instant::now();
    assert!(matches!(
        login("guard-owner", wrong, 3).await,
        Err(Error::Public(StatusCode::UNAUTHORIZED, _))
    ));
    assert!(started.elapsed() < baseline + std::time::Duration::from_millis(900));
    assert_eq!(
        login("guard-owner", password, 1).await.unwrap().status(),
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn every_identity_change_raises_auth_epoch_and_a_missing_account_has_none() {
    let f = Fixture::new().await;
    let r = f.repo();
    let a = f.active("member").await;
    let b = f.active("bystander").await;
    let epoch = |id: String| {
        let r = f.repo();
        async move { r.auth_epoch(&id).await.unwrap().unwrap() }
    };
    let mut last = epoch(a.clone()).await;
    let other = epoch(b.clone()).await;
    let mut raised = |now: i64, what: &str| {
        assert!(now > last, "{what} did not raise auth_epoch");
        last = now;
    };
    r.update_user_profile(&a, "renamed", "Member")
        .await
        .unwrap();
    raised(epoch(a.clone()).await, "username change");
    let generation = r.account_by_id(&a).await.unwrap().unwrap()["generation"].clone();
    r.replace_user_password(
        &a,
        generation.as_str().unwrap(),
        "replacement-hash-placeholder",
        "next",
    )
    .await
    .unwrap();
    raised(epoch(a.clone()).await, "password change");
    let mut tx = r.begin().await.unwrap();
    let revision = r.lock_account_in(&mut tx, &a).await.unwrap().unwrap()["access_revision"]
        .as_u64()
        .unwrap();
    r.apply_access_in(
        &mut tx,
        &a,
        AccessMutation {
            expected_revision: revision,
            status: AccountStatus::Disabled,
            role: "user",
            tier_id: "free",
            tier_until: None,
            sources: None,
            profile_is_admin: false,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    raised(
        epoch(a.clone()).await,
        "status, role, tier or approval change",
    );
    let mut tx = r.begin().await.unwrap();
    r.bump_access_version_in(&mut tx, &a, revision + 1)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    raised(epoch(a.clone()).await, "tier edit");
    let mut tx = r.begin().await.unwrap();
    r.initialize_tier_assignment_in(&mut tx, "user", "repaired")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    raised(epoch(a.clone()).await, "tier repair");
    // A rolled-back change leaves the epoch where it was.
    let mut tx = r.begin().await.unwrap();
    r.bump_access_version_in(&mut tx, &a, revision + 3)
        .await
        .unwrap();
    drop(tx);
    assert_eq!(epoch(a.clone()).await, last);
    // The repair changed every account of the role, so the bystander moved too.
    assert!(epoch(b).await > other);
    assert_eq!(r.auth_epoch("nobody").await.unwrap(), None);
}

/// The catalog switch decides over new model calls only: alone it leaves the access revision,
/// which running tools and open approvals are bound to, but cached identities still notice it.
#[tokio::test]
async fn the_catalog_switch_alone_keeps_the_access_revision() {
    let f = Fixture::new().await;
    let r = f.repo();
    let a = f.active("payer").await;
    let mut revision = 0;
    let mut epoch = 0;
    for (step, status, allowed, raised) in [
        ("first save", AccountStatus::Active, true, true),
        ("switch off", AccountStatus::Active, false, false),
        ("switch on", AccountStatus::Active, true, false),
        (
            "off with a status change",
            AccountStatus::Disabled,
            false,
            true,
        ),
    ] {
        let mut tx = r.begin().await.unwrap();
        let before = r.lock_account_in(&mut tx, &a).await.unwrap().unwrap();
        let before = before["access_revision"].as_u64().unwrap();
        r.apply_access_in(
            &mut tx,
            &a,
            AccessMutation {
                expected_revision: before,
                status,
                role: "user",
                tier_id: "free",
                tier_until: None,
                sources: Some(TierSources {
                    granted_tier: None,
                    paid: None,
                    catalog_models: Some(allowed),
                }),
                profile_is_admin: false,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let saved = r.account_by_id(&a).await.unwrap().unwrap();
        assert_eq!(saved["catalog_models"], allowed, "{step}");
        let after = saved["access_revision"].as_u64().unwrap();
        // The first save may also normalise the other stored fields.
        if step != "first save" {
            assert_eq!(after > before, raised, "{step}");
        }
        assert!(after >= revision, "{step}");
        revision = after;
        let now = r.auth_epoch(&a).await.unwrap().unwrap();
        assert!(now > epoch, "{step}");
        epoch = now;
    }
}

#[tokio::test]
async fn admin_assignment_raises_auth_epoch_and_old_databases_gain_the_column() {
    let f = Fixture::new().await;
    let r = f.repo();
    let mut tx = r.begin().await.unwrap();
    r.fixture_admin_in(
        &mut tx,
        "root",
        "fixture-password-hash-placeholder",
        "generation",
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let mut account = r.account_by_id("admin").await.unwrap().unwrap();
    account.as_object_mut().unwrap().remove("access_revision");
    f.save("admin", &account).await;
    let before = r.auth_epoch("admin").await.unwrap().unwrap();
    assert!(r
        .initialize_admin_assignment(AccountStatus::Active, "administrator", "administrator")
        .await
        .unwrap());
    assert!(r.auth_epoch("admin").await.unwrap().unwrap() > before);
    // A database made before the column existed gets it, with existing rows at 0.
    let old = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(f._root.path().join("old.db"))
                .create_if_missing(true),
        )
        .await
        .unwrap();
    sqlx::raw_sql("CREATE TABLE user_accounts(user_id TEXT PRIMARY KEY,username TEXT NOT NULL UNIQUE,value BLOB NOT NULL); INSERT INTO user_accounts VALUES('x','x',x'00');")
        .execute(&old)
        .await
        .unwrap();
    let repo = Repository::new(&old, &old, &f.codec);
    repo.initialize().await.unwrap();
    repo.initialize().await.unwrap();
    assert_eq!(repo.auth_epoch("x").await.unwrap(), Some(0));
}

fn fixture_binding() -> AgentBrowserBinding<'static> {
    AgentBrowserBinding {
        agent_id: "shared_default",
        allowed_session_ids: &[],
    }
}

fn test_access(status: AccountStatus, role: &str, tier: &str) -> AccessMutation<'static> {
    AccessMutation {
        expected_revision: 1,
        status,
        role: if role == "administrator" {
            "administrator"
        } else {
            "user"
        },
        tier_id: match tier {
            "administrator" => "administrator",
            "pro" => "pro",
            _ => "free",
        },
        tier_until: None,
        sources: None,
        profile_is_admin: role == "administrator",
    }
}

#[tokio::test]
async fn test_accounts_are_created_once_per_tier_flagged_and_passwordless() {
    let f = Fixture::new().await;
    let r = f.repo();
    let account = r
        .ensure_test_account("free", "user")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account["user_id"], "test_free");
    assert_eq!(account["username"], "test-free");
    assert_eq!(account["tier_id"], "free");
    assert_eq!(account["is_test_account"], true);
    // Idempotent: the same row, no epoch change.
    let epoch = crate::account_rows::auth_epoch(&f.pool, "test_free")
        .await
        .unwrap();
    r.ensure_test_account("free", "user")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        crate::account_rows::auth_epoch(&f.pool, "test_free")
            .await
            .unwrap(),
        epoch
    );
    assert_eq!(r.test_account_ids().await.unwrap(), ["test_free"]);
    assert!(r.is_test_account_id("test_free").await.unwrap());
    let member = f.active("member").await;
    assert!(!r.is_test_account_id(&member).await.unwrap());
    // Never for the administrator or anonymous tiers.
    assert!(r
        .ensure_test_account("administrator", "user")
        .await
        .is_err());
    assert!(r.ensure_test_account("pro", "administrator").await.is_err());
    assert!(r.ensure_test_account("anonymous", "guest").await.is_err());
    // A repaired tier raises the epoch (one writer) and keeps the flag.
    let mut record = r.account_by_id("test_free").await.unwrap().unwrap();
    record["tier_id"] = json!("pro");
    f.save("test_free", &record).await;
    let repaired = r
        .ensure_test_account("free", "user")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(repaired["tier_id"], "free");
    assert!(
        crate::account_rows::auth_epoch(&f.pool, "test_free")
            .await
            .unwrap()
            > epoch
    );
    // No password sign-in: even an empty password is refused, like an unknown name.
    assert!(r
        .verify_credentials("test-free", String::new())
        .await
        .unwrap()
        .is_none());
    let generation = repaired["generation"].as_str().unwrap().to_owned();
    let refused = r
        .replace_user_password(
            "test_free",
            &generation,
            "replacement-hash-placeholder",
            "next",
        )
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("no password"));
    // The visitor test guest is a guest of the anonymous tier, flagged.
    let guest = r
        .create_test_guest_account(crate::InitialAccess {
            role: "guest",
            tier_id: "anonymous",
            profile_is_admin: false,
        })
        .await
        .unwrap();
    assert_eq!(guest["is_test_account"], true);
    assert_eq!(guest["role"], "guest");
    let real_guest = r
        .create_guest_account(crate::InitialAccess {
            role: "guest",
            tier_id: "anonymous",
            profile_is_admin: false,
        })
        .await
        .unwrap();
    assert!(real_guest.get("is_test_account").is_none());
    assert_eq!(r.test_account_ids().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_taken_reserved_name_is_left_alone_and_people_cannot_take_one() {
    let f = Fixture::new().await;
    let r = f.repo();
    // Registration and administrator creation refuse the reserved prefix, any case.
    for name in ["test-free", "Test-pro", "TEST-x"] {
        assert!(r
            .create_user_account(
                name,
                "fixture-password-hash-placeholder",
                crate::InitialAccess {
                    role: "user",
                    tier_id: "free",
                    profile_is_admin: false
                }
            )
            .await
            .is_err());
    }
    assert!(r
        .create_user_account(
            "tester",
            "fixture-password-hash-placeholder",
            crate::InitialAccess {
                role: "user",
                tier_id: "free",
                profile_is_admin: false
            }
        )
        .await
        .is_ok());
    // A person renaming to a reserved name is refused; keeping an older such name is not.
    let member = f.active("member").await;
    assert!(r
        .update_user_profile(&member, "test-pro", "M")
        .await
        .is_err());
    assert!(r.update_user_profile(&member, "member2", "M").await.is_ok());
    // A legacy account that already holds the name keeps it, and no test account is made.
    let legacy = f.active("legacy").await;
    let mut record = r.account_by_id(&legacy).await.unwrap().unwrap();
    record["username"] = json!("test-pro");
    f.save(&legacy, &record).await;
    sqlx::query("UPDATE user_accounts SET username='test-pro' WHERE user_id=?")
        .bind(&legacy)
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(r
        .update_user_profile(&legacy, "test-pro", "L")
        .await
        .is_ok());
    assert!(r
        .ensure_test_account("pro", "user")
        .await
        .unwrap()
        .is_none());
    assert!(!r.is_test_account_id(&legacy).await.unwrap());
    // The test account itself keeps its name but may change its display name.
    r.ensure_test_account("free", "user")
        .await
        .unwrap()
        .unwrap();
    assert!(r
        .update_user_profile("test_free", "test-free", "Renamed")
        .await
        .is_ok());
    assert!(r
        .update_user_profile("test_free", "someone", "Renamed")
        .await
        .is_err());
}

#[tokio::test]
async fn a_test_account_keeps_its_tier_and_is_never_an_administrator() {
    let f = Fixture::new().await;
    let r = f.repo();
    r.ensure_test_account("free", "user")
        .await
        .unwrap()
        .unwrap();
    for (role, tier) in [("administrator", "administrator"), ("user", "pro")] {
        let mut tx = r.begin().await.unwrap();
        let refused = r
            .apply_access_in(
                &mut tx,
                "test_free",
                test_access(AccountStatus::Active, role, tier),
            )
            .await
            .unwrap_err();
        assert!(refused.to_string().contains("never an administrator"));
        tx.0.rollback().await.unwrap();
    }
    // Allowed: a status change that keeps the tier (an administrator may disable it).
    let mut tx = r.begin().await.unwrap();
    let disabled = r
        .apply_access_in(
            &mut tx,
            "test_free",
            test_access(AccountStatus::Disabled, "user", "free"),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(disabled["status"], "disabled");
    // A person's tier and role still change as before.
    let member = f.active("member").await;
    let mut tx = r.begin().await.unwrap();
    let promoted = r
        .apply_access_in(
            &mut tx,
            &member,
            test_access(AccountStatus::Active, "administrator", "administrator"),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(promoted["role"], "administrator");
}

#[test]
fn test_account_limits_parse_the_shipped_file_and_refuse_out_of_range_values() {
    let shipped = include_bytes!("../../../../config/accounts/test-accounts.json");
    // The file is live: its values may be changed on the server, within the checked range.
    crate::TestAccountLimits::parse(shipped).unwrap();
    let limits = crate::TestAccountLimits::default();
    assert_eq!(
        (
            limits.max_active_runs,
            limits.sign_in_minutes,
            limits.session_retention_days
        ),
        (2, 120, 7)
    );
    for bad in [
        json!({"schema_version":1,"max_active_runs":0,"sign_in_minutes":120,"session_retention_days":7}),
        json!({"schema_version":1,"max_active_runs":2,"sign_in_minutes":2000,"session_retention_days":7}),
        json!({"schema_version":1,"max_active_runs":2,"sign_in_minutes":120,"session_retention_days":0}),
        json!({"schema_version":2,"max_active_runs":2,"sign_in_minutes":120,"session_retention_days":7}),
        json!({"schema_version":1,"max_active_runs":2,"sign_in_minutes":120,"session_retention_days":7,"x":1}),
    ] {
        assert!(
            crate::TestAccountLimits::parse(bad.to_string().as_bytes()).is_err(),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn a_test_persona_sign_in_is_issued_only_for_an_active_test_account() {
    let f = Fixture::new().await;
    let r = f.repo();
    r.ensure_test_account("free", "user")
        .await
        .unwrap()
        .unwrap();
    let binding = || crate::TestPersonaBinding {
        creator_user_id: "admin",
        creator_session_id: "11111111-2222-4333-8444-555555555555",
        creator_run_id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
    };
    let issued = r
        .issue_test_persona_session("test_free", 100, 600, binding())
        .await
        .unwrap();
    assert_eq!(issued.expires, 700);
    let doc = r.auth_document(&issued.token).await.unwrap().unwrap();
    assert_eq!(doc["kind"], crate::TEST_PERSONA_KIND);
    assert_eq!(doc["creator_user_id"], "admin");
    let member = f.active("member").await;
    assert!(r
        .issue_test_persona_session(&member, 100, 600, binding())
        .await
        .is_err());
    let bad = crate::TestPersonaBinding {
        creator_run_id: "../x",
        ..binding()
    };
    assert!(r
        .issue_test_persona_session("test_free", 100, 600, bad)
        .await
        .is_err());
}
#[tokio::test]
async fn a_widget_trial_starts_once_and_never_again() {
    let f = Fixture::new().await;
    let r = f.repo();
    let owner = f.active("trial-owner").await;
    assert_eq!(r.widget_trial_started(&owner).await.unwrap(), None);
    let before = r.auth_epoch(&owner).await.unwrap().unwrap();
    assert_eq!(r.start_widget_trial(&owner, 1_000).await.unwrap(), 1_000);
    assert_eq!(r.auth_epoch(&owner).await.unwrap(), Some(before + 1));
    // A second start (another agent, a recreated agent) keeps the first and writes nothing.
    assert_eq!(r.start_widget_trial(&owner, 9_000).await.unwrap(), 1_000);
    assert_eq!(r.widget_trial_started(&owner).await.unwrap(), Some(1_000));
    assert_eq!(r.auth_epoch(&owner).await.unwrap(), Some(before + 1));
    // Another account has its own; a missing account has none and cannot start one.
    let other = f.active("other-owner").await;
    assert_eq!(r.widget_trial_started(&other).await.unwrap(), None);
    assert_eq!(r.widget_trial_started("missing").await.unwrap(), None);
    assert!(r.start_widget_trial("missing", 1_000).await.is_err());
    // Rewriting the account record (a tier change) keeps the start.
    let record = r.account_by_id(&owner).await.unwrap().unwrap();
    f.save(&owner, &record).await;
    assert_eq!(r.widget_trial_started(&owner).await.unwrap(), Some(1_000));
}

#[tokio::test]
async fn address_lookup_is_keyed_stable_and_ignores_case() {
    let f = Fixture::new().await;
    let one = f.repo().address_lookup("Owner@Example.com").await.unwrap();
    assert_eq!(one.len(), 32);
    assert_eq!(
        one,
        f.repo().address_lookup("owner@example.com").await.unwrap()
    );
    assert_ne!(
        one,
        f.repo().address_lookup("other@example.com").await.unwrap()
    );
    // The key is stored once (sealed, not the plain value) and reused.
    let stored: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT value FROM docs WHERE key='address_lookup_key'")
            .fetch_all(&f.app)
            .await
            .unwrap();
    assert_eq!(stored.len(), 1);
    assert!(
        f.codec.unseal_app(&stored[0]).unwrap()["key"]
            .as_str()
            .unwrap()
            .len()
            == 64
    );
    // The mail outbox is created beside the account tables.
    sqlx::query("SELECT COUNT(*) FROM mail_outbox")
        .fetch_one(&f.app)
        .await
        .unwrap();
}

mod guest_log_flows;

mod email_verification {
    use super::*;
    use crate::email;
    use webagent_notifications::mail::{Message, Settings};
    // Passkeys (R5) reuse this module's fixtures and second-step helpers.
    mod passkey_flows;

    fn settings() -> Settings {
        let mut value: Value =
            serde_json::from_slice(include_bytes!("../../../../config/notifications/mail.json"))
                .unwrap();
        value["smtp"]["host"] = json!("smtp.example.com");
        value["smtp"]["username"] = json!("sender");
        value["smtp"]["from_address"] = json!("noreply@example.com");
        value["app_url"] = json!("https://app.example.com");
        // The live file's limits may be changed on the server; tests use fixed ones.
        value["limits"] = serde_json::json!({"per_minute": 30, "per_day": 500, "per_address_per_hour": 3,
            "per_address_per_day": 6, "verification_per_account_per_hour": 3,
            "verification_per_account_per_day": 10});
        Settings::parse(&serde_json::to_vec(&value).unwrap()).unwrap()
    }
    fn set_up() -> Result<Settings, crate::api::Error> {
        Ok(settings())
    }

    /// The newest queued mail: its kind and message.
    async fn last_mail(f: &Fixture) -> Option<(String, Message)> {
        f.repo().hand_over_mail(0).await.unwrap();
        let row: Option<(String, Vec<u8>)> = sqlx::query_as(
            "SELECT kind,content FROM mail_outbox WHERE status='queued' ORDER BY id DESC LIMIT 1",
        )
        .fetch_optional(&f.app)
        .await
        .unwrap();
        row.map(|(kind, content)| {
            (
                kind,
                Message::from_value(&f.codec.unseal_app(&content).unwrap()).unwrap(),
            )
        })
    }
    async fn mails(f: &Fixture) -> i64 {
        f.repo().hand_over_mail(0).await.unwrap();
        sqlx::query_scalar("SELECT COUNT(*) FROM mail_outbox")
            .fetch_one(&f.app)
            .await
            .unwrap()
    }
    /// Ask for a link to `address` and return the token from the mail.
    /// A sign-in record of `id` (only its key matters to a verification link); its key.
    async fn sign_in_record(f: &Fixture, id: &str) -> String {
        let key = format!("auth:fixture-{id}");
        sqlx::query("INSERT OR IGNORE INTO docs(key,value) VALUES(?,?)")
            .bind(&key)
            .bind(
                f.repo()
                    .seal(&json!({"user_id": id, "expires": 4_000_000_000_u64}))
                    .unwrap(),
            )
            .execute(&f.pool)
            .await
            .unwrap();
        key
    }
    async fn link(f: &Fixture, id: &str, address: &str, now: i64) -> String {
        let key = sign_in_record(f, id).await;
        f.repo()
            .request_email_verification(&settings(), id, Some(&key), address, now)
            .await
            .unwrap();
        let (kind, message) = last_mail(f).await.unwrap();
        assert_eq!(kind, "verify_email");
        assert_eq!(message.to, address);
        let token = message
            .body
            .split("https://app.example.com/app#verify=")
            .nth(1)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned();
        assert_eq!(token.len(), 64);
        token
    }
    fn person(id: &str) -> Value {
        json!({"_user_id": id, "_credential": "person", "_role": "user"})
    }
    /// A person signed in with a sign-in record that proved itself at `now` (as a passkey or
    /// the password through `/auth/reauth` does): changes that need a proof are allowed.
    async fn proved(f: &Fixture, id: &str, now: i64) -> Value {
        let key = sign_in_record(f, id).await;
        let mut tx = f.pool.begin().await.unwrap();
        crate::account_tokens::record_reauth(
            &mut tx,
            id,
            &key,
            &f.repo().seal(&json!({})).unwrap(),
            now,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        json!({"_user_id": id, "_credential": "person", "_role": "user", "_auth_key": key})
    }
    fn host() -> ApiHost {
        ApiHost {
            admin: std::sync::atomic::AtomicBool::new(false),
            gate: webagent_gate::Gate::new(),
            notices: std::sync::Mutex::default(),
        }
    }
    /// The real time in seconds, for tests whose change also reads the clock (a password
    /// change, the administrator's removal): queued mail older than the clock is dropped.
    fn wall() -> i64 {
        i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        )
        .unwrap()
    }
    fn at(now: u64) -> crate::AdmissionContext {
        crate::AdmissionContext {
            now,
            client: std::net::Ipv4Addr::new(203, 0, 113, 9).into(),
        }
    }

    #[tokio::test]
    async fn unusable_links_are_refused_and_a_fresh_one_works_once() {
        let f = Fixture::new().await;
        let id = f.active("linkowner").await;
        let r = f.repo();
        let s = settings();
        let now = 1_000_000;
        // Links an hour apart, so no cap holds one back.
        let t = |k: i64| now + k * 3_601;
        // Unknown and malformed.
        assert!(!r.verify_email(&s, &"0".repeat(64), now).await.unwrap());
        assert!(!r.verify_email(&s, "not-a-token", now).await.unwrap());
        // Expired.
        let old = link(&f, &id, "owner@example.com", t(0)).await;
        assert!(!r.verify_email(&s, &old, t(0) + 86_400).await.unwrap());
        // Replaced by a newer link.
        let first = link(&f, &id, "owner@example.com", t(1)).await;
        let _second = link(&f, &id, "owner@example.com", t(2)).await;
        assert!(!r.verify_email(&s, &first, t(2) + 1).await.unwrap());
        // Another purpose.
        let mut tx = f.pool.begin().await.unwrap();
        let other = crate::account_tokens::issue(
            &mut tx,
            &id,
            "password_reset",
            None,
            &f.codec
                .seal(&json!({"address":"owner@example.com"}))
                .unwrap(),
            t(2),
            600,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        assert!(!r.verify_email(&s, &other, t(2) + 1).await.unwrap());
        // Stale: the account's generation changed (a password change) after the link.
        let stale = link(&f, &id, "owner@example.com", t(3)).await;
        let generation = r.account_by_id(&id).await.unwrap().unwrap()["generation"]
            .as_str()
            .unwrap()
            .to_owned();
        r.replace_user_password(&id, &generation, "fixture-password-hash-replacement", "g2")
            .await
            .unwrap();
        assert!(!r.verify_email(&s, &stale, t(3) + 1).await.unwrap());
        // Fresh: accepted once, then refused.
        let fresh = link(&f, &id, "owner@example.com", t(4)).await;
        assert!(r.verify_email(&s, &fresh, t(4) + 1).await.unwrap());
        assert!(!r.verify_email(&s, &fresh, t(4) + 2).await.unwrap());
        let account = r.account_by_id(&id).await.unwrap().unwrap();
        assert_eq!(account["email"], "owner@example.com");
        assert_eq!(account["email_verified_at"], t(4) + 1);
    }

    #[tokio::test]
    async fn verifying_raises_auth_epoch_and_keeps_the_generation() {
        let f = Fixture::new().await;
        let id = f.active("epochowner").await;
        let r = f.repo();
        let before = r.auth_epoch(&id).await.unwrap().unwrap();
        let generation = r.account_by_id(&id).await.unwrap().unwrap()["generation"].clone();
        let token = link(&f, &id, "epoch@example.com", 10).await;
        // Asking for a link writes only the token: the account row is unchanged.
        assert_eq!(r.auth_epoch(&id).await.unwrap().unwrap(), before);
        assert!(r.verify_email(&settings(), &token, 11).await.unwrap());
        assert_eq!(r.auth_epoch(&id).await.unwrap().unwrap(), before + 1);
        assert_eq!(
            r.account_by_id(&id).await.unwrap().unwrap()["generation"],
            generation
        );
    }

    #[tokio::test]
    async fn only_a_verified_address_of_an_active_account_is_handed_out() {
        let f = Fixture::new().await;
        let id = f.active("shopper").await;
        let r = f.repo();
        assert_eq!(r.verified_email(&id).await.unwrap(), None);
        let token = link(&f, &id, "Shopper@Example.com", 10).await;
        // Asked for but not yet verified: nothing.
        assert_eq!(r.verified_email(&id).await.unwrap(), None);
        assert!(r.verify_email(&settings(), &token, 11).await.unwrap());
        assert_eq!(
            r.verified_email(&id).await.unwrap().as_deref(),
            Some("shopper@example.com")
        );
        assert_eq!(r.verified_email("nobody").await.unwrap(), None);
        r.remove_email(&id, 12).await.unwrap();
        assert_eq!(r.verified_email(&id).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_new_username_needs_a_proof_and_taken_names_are_limited() {
        let f = Fixture::new().await;
        f.active("nameowner").await;
        let bob = f.active("namer").await;
        let h = host();
        let attempts = LoginAttempts::default();
        let rename = |doc: Value, username: &'static str| {
            let (f, h, attempts) = (&f, &h, &attempts);
            async move {
                crate::self_service::update_profile(
                    &f.repo(),
                    h,
                    attempts,
                    &doc,
                    &json!({"username": username, "display_name": "Bob"}),
                    20,
                )
                .await
            }
        };
        let status = |answer: crate::api::Api| match answer {
            Err(crate::api::Error::Public(status, _)) => status.as_u16(),
            Ok(_) => 200,
            Err(_) => 500,
        };
        // The display name alone needs no proof; a new username does.
        assert_eq!(status(rename(person(&bob), "namer").await), 200);
        assert_eq!(status(rename(person(&bob), "freename").await), 403);
        let doc = proved(&f, &bob, 20).await;
        for _ in 0..crate::self_service::NAME_TAKEN_TRIES {
            assert_eq!(status(rename(doc.clone(), "nameowner").await), 409);
        }
        // Past the day's limit every username change waits, free names included.
        assert_eq!(status(rename(doc.clone(), "nameowner").await), 429);
        assert_eq!(status(rename(doc.clone(), "freename").await), 429);
        assert_eq!(
            f.repo().account_by_id(&bob).await.unwrap().unwrap()["username"],
            "namer"
        );
        // Another account is not affected.
        let carol = f.active("namecarol").await;
        let carols = proved(&f, &carol, 20).await;
        assert_eq!(status(rename(carols, "carolnew").await), 200);
    }

    /// An account whose password is `words`, its record, and two sign-ins: the first proved.
    async fn recheck_account(f: &Fixture, name: &str, words: &str) -> (String, Value, Value) {
        let r = f.repo();
        let id = f.active(name).await;
        let hash = crate::hash_password(words.into()).await.unwrap();
        let mut record = r.account_by_id(&id).await.unwrap().unwrap();
        record["password_hash"] = json!(hash);
        f.save(&id, &record).await;
        let doc = proved(f, &id, 10).await;
        let other = format!("auth:fixture-other-{id}");
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(&other)
            .bind(
                r.seal(&json!({"user_id": id, "expires": 4_000_000_000_u64}))
                    .unwrap(),
            )
            .execute(&f.pool)
            .await
            .unwrap();
        let other = json!({"_user_id": id, "_credential": "person", "_role": "user",
            "_auth_key": other});
        (id, doc, other)
    }
    async fn doc_exists(f: &Fixture, doc: &Value) -> bool {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM docs WHERE key=?")
            .bind(doc["_auth_key"].as_str().unwrap())
            .fetch_one(&f.pool)
            .await
            .unwrap()
            == 1
    }
    fn refusal(result: Result<(), crate::api::Error>) -> (u16, String) {
        match result {
            Err(crate::api::Error::Public(status, message)) => (status.as_u16(), message),
            other => panic!("expected a refusal, got {:?}", other.is_ok()),
        }
    }

    #[tokio::test]
    async fn wrong_tries_count_per_sign_in_and_the_tenth_pauses_one_with_no_way_back() {
        let f = Fixture::new().await;
        let r = f.repo();
        let words = concat!("fixture", "-current-words");
        let (id, doc, other) = recheck_account(&f, "recheckowner", words).await;
        let account = r.account_by_id(&id).await.unwrap().unwrap();
        let h = host();
        let attempts = LoginAttempts::default();
        let wrong = "Current password is incorrect";
        let check = |doc: &Value, typed: &str, now: u64| {
            let (r, h, attempts, account) = (&r, &h, &attempts, &account);
            let (doc, typed) = (doc.clone(), typed.to_owned());
            async move {
                crate::second_factor::recheck_password(
                    r, h, attempts, &doc, account, &typed, wrong, now,
                )
                .await
            }
        };
        for n in 0..4 {
            assert_eq!(
                refusal(check(&doc, "wrong-words-here", 100 + n).await),
                (403, wrong.into())
            );
        }
        // From the fifth on, the answer says how many are left.
        let (status, message) = refusal(check(&doc, "wrong-words-here", 104).await);
        assert_eq!(status, 403);
        assert!(
            message.starts_with(wrong) && message.contains("5 tries left"),
            "{message}"
        );
        for n in 5..9 {
            refusal(check(&doc, "wrong-words-here", 100 + n).await);
        }
        // The right password still works after nine wrong ones.
        check(&doc, words, 110).await.unwrap();
        // The wrong ones count as failed sign-ins of the account: the sign-in page slows down.
        let protection = crate::LoginProtection::default();
        assert!(matches!(
            attempts
                .login_gate(&protection, std::net::Ipv4Addr::new(203, 0, 113, 9).into(), "recheckowner", 111)
                .await,
            crate::LoginGate::Proceed { delay } if delay > 0
        ));
        // No passkey and no address: the tenth keeps the sign-in but pauses its checks, and
        // writes an entry on the Notifications page.
        let (status, message) = refusal(check(&doc, "wrong-words-here", 112).await);
        assert_eq!(status, 403);
        assert!(
            message.contains("24 hours") && message.contains("keeps working"),
            "{message}"
        );
        assert!(doc_exists(&f, &doc).await);
        assert_eq!(
            h.notices.lock().unwrap().as_slice(),
            [(
                id.clone(),
                crate::sign_in_changes::Change::TooManyWrongTries
                    .notice()
                    .to_owned()
            )]
        );
        // Paused: even the right password is refused, before it is looked at.
        assert_eq!(refusal(check(&doc, words, 113).await).0, 403);
        // The pause is per sign-in only: other sign-ins of the account are not affected, the
        // sign-in page still checks the owner's password (slowed down, never refused), and a
        // sign-in made after the pause checks normally.
        check(&other, words, 114).await.unwrap();
        assert!(matches!(
            attempts
                .login_gate(
                    &protection,
                    std::net::Ipv4Addr::new(198, 51, 100, 7).into(),
                    "recheckowner",
                    115
                )
                .await,
            crate::LoginGate::Proceed { .. }
        ));
        let fresh = format!("auth:fixture-fresh-{id}");
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(&fresh)
            .bind(
                r.seal(&json!({"user_id": id, "expires": 4_000_000_000_u64}))
                    .unwrap(),
            )
            .execute(&f.pool)
            .await
            .unwrap();
        let fresh = json!({"_user_id": id, "_credential": "person", "_role": "user",
            "_auth_key": fresh});
        check(&fresh, words, 116).await.unwrap();
        // A paused sign-in that keeps asking is refused before the allowance all the account's
        // sign-ins share, so the owner can still change the password from another sign-in.
        let change = json!({"current_password": words, "new_password": "fixture-newer-words"});
        for n in 0..8 {
            let paused =
                crate::self_service::change_password(&r, &h, &doc, &change, &attempts, 120 + n)
                    .await;
            assert!(matches!(paused, Err(crate::api::Error::Public(status, _)) if status == 403));
        }
        crate::self_service::change_password(&r, &h, &other, &change, &attempts, 128)
            .await
            .unwrap();
        // A day after the tenth wrong try the sign-in may check again (against the password it
        // was given).
        check(&doc, words, 112 + 86_400).await.unwrap();
    }

    #[tokio::test]
    async fn the_tenth_wrong_try_ends_the_sign_in_when_a_mailed_address_leads_back() {
        let f = Fixture::new().await;
        let words = concat!("fixture", "-current-words");
        let (id, doc, other) = recheck_account(&f, "recheckmailed", words).await;
        let r = f.repo().with_mail_settings(settings());
        let mut record = r.account_by_id(&id).await.unwrap().unwrap();
        record["email"] = json!("back@example.com");
        record["email_verified_at"] = json!(1);
        f.save(&id, &record).await;
        let account = r.account_by_id(&id).await.unwrap().unwrap();
        let h = host();
        let attempts = LoginAttempts::default();
        let wrong = "Current password is incorrect";
        for n in 0..9 {
            let result = crate::second_factor::recheck_password(
                &r,
                &h,
                &attempts,
                &doc,
                &account,
                "wrong-words-here",
                wrong,
                100 + n,
            )
            .await;
            assert_eq!(refusal(result).0, 403);
        }
        let result = crate::second_factor::recheck_password(
            &r,
            &h,
            &attempts,
            &doc,
            &account,
            "wrong-words-here",
            wrong,
            110,
        )
        .await;
        assert_eq!(
            refusal(result),
            (401, crate::second_factor::RECHECK_SIGNED_OUT.into())
        );
        assert!(!doc_exists(&f, &doc).await);
        assert!(doc_exists(&f, &other).await);
        assert_eq!(h.notices.lock().unwrap().len(), 1);
        assert!(r.account_by_id(&id).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn with_an_authenticator_a_mailed_address_is_no_way_back_and_the_tenth_pauses() {
        let f = Fixture::new().await;
        let words = concat!("fixture", "-current-words");
        let (id, doc, _) = recheck_account(&f, "recheckcoded", words).await;
        let r = f.repo().with_mail_settings(settings());
        let mut record = r.account_by_id(&id).await.unwrap().unwrap();
        record["email"] = json!("coded@example.com");
        record["email_verified_at"] = json!(1);
        f.save(&id, &record).await;
        // A reset by mail keeps an older authenticator, and sign-in asks for its code.
        let mut tx = f.pool.begin().await.unwrap();
        let factors = json!({"totp": {"secret": crate::account_factors::new_secret(),
            "enabled_at": 1, "last_step": 0}, "recovery": []});
        crate::account_factors::write(&mut tx, &id, &r.seal(&factors).unwrap())
            .await
            .unwrap();
        r.new_generation_in(&mut tx, &id, "passkey_added")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let account = r.account_by_id(&id).await.unwrap().unwrap();
        let h = host();
        let attempts = LoginAttempts::default();
        let wrong = "Current password is incorrect";
        let mut last = (0, String::new());
        for n in 0..10 {
            last = refusal(
                crate::second_factor::recheck_password(
                    &r,
                    &h,
                    &attempts,
                    &doc,
                    &account,
                    "wrong-words-here",
                    wrong,
                    100 + n,
                )
                .await,
            );
        }
        assert_eq!(last.0, 403);
        assert!(last.1.contains("24 hours"), "{}", last.1);
        assert!(doc_exists(&f, &doc).await);
    }

    #[tokio::test]
    async fn wrong_codes_at_confirm_it_is_you_count_and_missing_ones_do_not() {
        let f = Fixture::new().await;
        let r = f.repo();
        let words = concat!("fixture", "-current-words");
        let (id, doc, _) = recheck_account(&f, "recheckcodes", words).await;
        let mut tx = f.pool.begin().await.unwrap();
        let factors = json!({"totp": {"secret": crate::account_factors::new_secret(),
            "enabled_at": 1, "last_step": 0}, "recovery": []});
        crate::account_factors::write(&mut tx, &id, &r.seal(&factors).unwrap())
            .await
            .unwrap();
        r.new_generation_in(&mut tx, &id, "passkey_added")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let h = host();
        let attempts = LoginAttempts::default();
        let reauth = |body: Value, now: u64| {
            let (r, h, attempts, doc) = (&r, &h, &attempts, &doc);
            async move {
                crate::second_factor::reauth(r, h, attempts, doc, &body, now)
                    .await
                    .map(|_| ())
            }
        };
        // A missing code is refused without counting (one request a minute: the window).
        for n in 0..12 {
            let missing = reauth(json!({"password": words}), 1_000 + n * 61).await;
            assert_eq!(refusal(missing).0, 403);
        }
        // So are an empty recovery code, a code of spaces and an empty password, as the pages
        // send them when a field is left empty.
        for n in 0..12 {
            for body in [
                json!({"password": words, "recovery_code": ""}),
                json!({"password": words, "code": "  "}),
                json!({"password": "", "code": "123456"}),
            ] {
                assert_eq!(refusal(reauth(body, 1_800 + n * 61).await).0, 403);
            }
        }
        // A right code typed with a space, as the app shows it, is accepted, also in the
        // recovery-code field; the same code again is told apart and not counted.
        let secret = secret_of(&f, &id).await;
        let right = code(&secret, 2_600);
        let spaced = format!("{} {}", &right[..3], &right[3..]);
        reauth(json!({"password": words, "recovery_code": spaced}), 2_600)
            .await
            .unwrap();
        assert_eq!(
            refusal(reauth(json!({"password": words, "code": right}), 2_610).await),
            (403, crate::second_factor::CODE_USED.to_owned())
        );
        // Wrong recovery codes count: the tenth pauses this sign-in (no way back), so nothing
        // above was counted.
        for n in 0..10 {
            let body = json!({"password": words, "recovery_code": "not-a-real-code"});
            let (status, message) = refusal(reauth(body, 2_700 + n * 61).await);
            assert_eq!(status, 403);
            if n == 8 {
                assert!(message.contains("1 tries left"), "{message}");
            }
        }
        let paused = reauth(json!({"password": words}), 3_400).await;
        assert!(refusal(paused).1.contains("24 hours"));
        assert_eq!(h.notices.lock().unwrap().len(), 1);
        // The rows that count these tries have an empty value, and the accounts' move and its way
        // back let exactly these go along unopened.
        let empty: Vec<(String, i64)> = sqlx::query_as(
            "SELECT purpose,COUNT(*) FROM account_tokens WHERE value=x'' GROUP BY purpose
            ORDER BY purpose DESC",
        )
        .fetch_all(&f.pool)
        .await
        .unwrap();
        let [tries, pause] = crate::account_tokens::WITHOUT_VALUE;
        assert_eq!(empty, [(tries.to_owned(), 10), (pause.to_owned(), 1)]);
    }

    #[tokio::test]
    async fn a_verification_link_works_only_while_the_asking_sign_in_lasts() {
        let f = Fixture::new().await;
        let r = f.repo();
        let id = f.active("boundlink").await;
        let token = link(&f, &id, "bound@example.com", 10).await;
        // The sign-in that asked ends (signed out or revoked): its link is refused.
        r.delete_auth_key(&format!("auth:fixture-{id}"))
            .await
            .unwrap();
        assert!(!r.verify_email(&settings(), &token, 11).await.unwrap());
        // A link asked for without a sign-in record is refused too.
        r.request_email_verification(&settings(), &id, None, "none@example.com", 12)
            .await
            .unwrap();
        let (_, message) = last_mail(&f).await.unwrap();
        let unbound = message
            .body
            .split("#verify=")
            .nth(1)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned();
        assert!(!r.verify_email(&settings(), &unbound, 13).await.unwrap());
        // While the asking sign-in lasts, the link works (from any browser: see the
        // acceptance test that opens it from another sign-in).
        let again = link(&f, &id, "bound@example.com", 14).await;
        assert!(r.verify_email(&settings(), &again, 15).await.unwrap());
    }

    #[tokio::test]
    async fn a_verified_address_belongs_to_one_account() {
        let f = Fixture::new().await;
        let alice = f.active("alicemail").await;
        let bob = f.active("bobmail").await;
        let r = f.repo();
        let token = link(&f, &alice, "Shared@Example.com", 10).await;
        assert!(r.verify_email(&settings(), &token, 11).await.unwrap());
        // Bob asks for the same address (any case): no link is mailed, the owner is told,
        // nothing changes. Bob's page and counts look as for a free address: a link waits.
        let bobs = sign_in_record(&f, &bob).await;
        r.request_email_verification(&settings(), &bob, Some(&bobs), "shared@example.com", 12)
            .await
            .unwrap();
        let (kind, message) = last_mail(&f).await.unwrap();
        assert_eq!(kind, "address_in_use");
        assert!(!message.body.contains("verify="));
        let mut tx = f.pool.begin().await.unwrap();
        assert_eq!(
            crate::account_tokens::issued_since(&mut tx, &bob, "verify_email", 0)
                .await
                .unwrap(),
            1
        );
        drop(tx);
        let view = |id: String| {
            let f = &f;
            async move {
                let axum::Json(view) = email::view(&f.repo(), &person(&id), 13).await.unwrap();
                view
            }
        };
        let carol = f.active("carolmail").await;
        link(&f, &carol, "free@example.com", 12).await;
        let (taken, free) = (view(bob.clone()).await, view(carol.clone()).await);
        assert_eq!(taken["pending"], "s…@example.com");
        assert_eq!(free["pending"], "f…@example.com");
        assert_eq!(taken["email"], free["email"]);
        assert!(r.account_by_id(&bob).await.unwrap().unwrap()["email"].is_null());
        assert_eq!(
            r.account_by_id(&alice).await.unwrap().unwrap()["email"],
            "Shared@Example.com"
        );
        // An unused address verifies for Bob.
        let own = link(&f, &bob, "bob@example.com", 13).await;
        assert!(r.verify_email(&settings(), &own, 14).await.unwrap());
        // Alice changes her address: the old one is told, and it becomes free.
        let next = link(&f, &alice, "alice@example.com", 15).await;
        assert!(r.verify_email(&settings(), &next, 16).await.unwrap());
        let (kind, message) = last_mail(&f).await.unwrap();
        assert_eq!(
            (kind.as_str(), message.to.as_str()),
            ("address_changed", "Shared@Example.com")
        );
        // An hour later (the address's hourly cap counted three mails): Bob may take it.
        let freed = link(&f, &bob, "shared@example.com", 17 + 3_601).await;
        assert!(r
            .verify_email(&settings(), &freed, 18 + 3_601)
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn the_fourth_link_in_an_hour_is_held_with_the_same_answer() {
        let f = Fixture::new().await;
        let id = f.active("capowner").await;
        let doc = proved(&f, &id, 1_000).await;
        let h = host();
        let attempts = LoginAttempts::default();
        let mut answers = Vec::new();
        for minute in 0..4u64 {
            let answer = email::request_in(
                &f.repo(),
                &h,
                &attempts,
                &doc,
                &json!({"email":"cap@example.com"}),
                at(1_000 + minute * 60),
                set_up,
            )
            .await
            .unwrap()
            .0;
            answers.push(answer);
            assert_eq!(mails(&f).await, i64::try_from(minute.min(2)).unwrap() + 1);
        }
        assert!(answers.windows(2).all(|pair| pair[0] == pair[1]));
    }

    #[tokio::test]
    async fn answers_for_a_used_and_an_unused_address_are_identical() {
        let f = Fixture::new().await;
        let alice = f.active("usedowner").await;
        let bob = f.active("asker").await;
        let token = link(&f, &alice, "used@example.com", 10).await;
        assert!(f
            .repo()
            .verify_email(&settings(), &token, 11)
            .await
            .unwrap());
        let h = host();
        let attempts = LoginAttempts::default();
        let doc = proved(&f, &bob, 100).await;
        let ask = |address: &'static str| {
            let f = &f;
            let (h, attempts, doc) = (&h, &attempts, doc.clone());
            async move {
                serde_json::to_vec(
                    &email::request_in(
                        &f.repo(),
                        h,
                        attempts,
                        &doc,
                        &json!({ "email": address }),
                        at(100),
                        set_up,
                    )
                    .await
                    .unwrap()
                    .0,
                )
                .unwrap()
            }
        };
        let used = ask("used@example.com").await;
        let unused = ask("fresh@example.com").await;
        assert_eq!(
            String::from_utf8(used).unwrap().replace("used@", "X@"),
            String::from_utf8(unused).unwrap().replace("fresh@", "X@")
        );
    }

    #[tokio::test]
    async fn only_people_may_use_the_address_routes() {
        let f = Fixture::new().await;
        let id = f.active("routeowner").await;
        let h = host();
        let attempts = LoginAttempts::default();
        for (credential, role) in [
            ("person", "guest"),
            ("test_persona", "user"),
            ("widget", "user"),
            ("agent_browser", "user"),
        ] {
            let doc = json!({"_user_id": id, "_credential": credential, "_role": role});
            let refused = email::request_in(
                &f.repo(),
                &h,
                &attempts,
                &doc,
                &json!({"email":"route@example.com"}),
                at(10),
                set_up,
            )
            .await
            .unwrap_err();
            assert!(
                matches!(refused, crate::api::Error::Public(status, _) if status == axum::http::StatusCode::FORBIDDEN),
                "{credential}/{role}"
            );
            assert!(email::view(&f.repo(), &doc, 10).await.is_err());
        }
        assert_eq!(mails(&f).await, 0);
        // The first address needs the password or a fresh proof too.
        let unproved = email::request_in(
            &f.repo(),
            &h,
            &attempts,
            &person(&id),
            &json!({"email":"route@example.com"}),
            at(10),
            set_up,
        )
        .await
        .unwrap_err();
        assert!(
            matches!(&unproved, crate::api::Error::Public(_, message) if message == email::CONFIRM_FIRST)
        );
        assert_eq!(mails(&f).await, 0);
        let allowed = email::request_in(
            &f.repo(),
            &h,
            &attempts,
            &proved(&f, &id, 10).await,
            &json!({"email":"route@example.com"}),
            at(10),
            set_up,
        )
        .await
        .unwrap();
        assert_eq!(allowed.0["ok"], true);
        let view = email::view(&f.repo(), &person(&id), 10).await.unwrap().0;
        assert_eq!(view["pending"], "r…@example.com");
        assert!(view["email"].is_null());
        // Not set up: the one refusal.
        let refused = email::request_in(
            &f.repo(),
            &h,
            &attempts,
            &person(&id),
            &json!({"email":"route@example.com"}),
            at(11),
            || {
                Err(crate::api::Error::Public(
                    axum::http::StatusCode::CONFLICT,
                    "x".into(),
                ))
            },
        )
        .await;
        assert!(refused.is_err());
    }

    #[tokio::test]
    async fn a_confirmed_address_changes_only_with_the_current_password() {
        let f = Fixture::new().await;
        let id = f.active("pwowner").await;
        let hash = crate::hash_password("fixture-current-words".into())
            .await
            .unwrap();
        let mut record = f.repo().account_by_id(&id).await.unwrap().unwrap();
        record["password_hash"] = json!(hash);
        f.save(&id, &record).await;
        let token = link(&f, &id, "first@example.com", 10).await;
        assert!(f
            .repo()
            .verify_email(&settings(), &token, 11)
            .await
            .unwrap());
        let h = host();
        let attempts = LoginAttempts::default();
        let ask = |body: Value| {
            let (f, h, attempts, id) = (&f, &h, &attempts, id.clone());
            async move {
                email::request_in(&f.repo(), h, attempts, &person(&id), &body, at(20), set_up).await
            }
        };
        let before = mails(&f).await;
        assert!(ask(json!({"email":"second@example.com"})).await.is_err());
        assert!(
            ask(json!({"email":"second@example.com","current_password":"wrong-words-here"}))
                .await
                .is_err()
        );
        assert_eq!(mails(&f).await, before);
        assert!(ask(
            json!({"email":"second@example.com","current_password":"fixture-current-words"})
        )
        .await
        .is_ok());
        assert_eq!(mails(&f).await, before + 1);
    }

    #[tokio::test]
    async fn removing_the_address_warns_it_first_and_writes_an_entry() {
        let f = Fixture::new().await;
        let r = f.repo().with_mail_settings(settings());
        let id = f.active("warnremove").await;
        let hash = crate::hash_password("fixture-current-words".into())
            .await
            .unwrap();
        let mut record = r.account_by_id(&id).await.unwrap().unwrap();
        record["password_hash"] = json!(hash);
        f.save(&id, &record).await;
        let token = link(&f, &id, "gone@example.com", 10).await;
        let h = host();
        let attempts = LoginAttempts::default();
        // Confirming the first address writes an entry.
        email::verify(
            &r,
            &h,
            &attempts,
            &axum::http::HeaderMap::new(),
            &json!({ "token": token }),
            false,
            at(11),
        )
        .await
        .unwrap_or_else(|_| panic!("verify"));
        let body = json!({"current_password":"fixture-current-words"});
        email::remove(&r, &h, &attempts, &person(&id), &body, 12)
            .await
            .unwrap();
        let (kind, message) = last_mail(&f).await.unwrap();
        assert_eq!(
            (kind.as_str(), message.to.as_str()),
            ("address_changed", "gone@example.com")
        );
        assert!(message.body.contains("was removed"));
        let notices: Vec<String> = h
            .notices
            .lock()
            .unwrap()
            .iter()
            .map(|n| n.1.clone())
            .collect();
        assert_eq!(
            notices,
            [
                crate::sign_in_changes::Change::AddressAdded.notice(),
                crate::sign_in_changes::Change::AddressRemoved.notice()
            ]
        );
    }

    #[tokio::test]
    async fn a_confirmed_address_with_a_second_factor_needs_a_proof_and_the_password() {
        let f = Fixture::new().await;
        let r = f.repo();
        let id = verified(&f, "strictowner", "strict@example.com").await;
        let hash = crate::hash_password("fixture-current-words".into())
            .await
            .unwrap();
        let mut record = r.account_by_id(&id).await.unwrap().unwrap();
        record["password_hash"] = json!(hash);
        f.save(&id, &record).await;
        let mut tx = f.pool.begin().await.unwrap();
        let factors = json!({"totp": {"secret": crate::account_factors::new_secret(),
            "enabled_at": 1, "last_step": 0}, "recovery": []});
        crate::account_factors::write(&mut tx, &id, &r.seal(&factors).unwrap())
            .await
            .unwrap();
        r.new_generation_in(&mut tx, &id, "passkey_added")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let h = host();
        let attempts = LoginAttempts::default();
        let password = json!({"email":"next@example.com",
            "current_password":"fixture-current-words"});
        let ask = |doc: Value, body: Value, now: u64| {
            let (r, h, attempts) = (&r, &h, &attempts);
            async move { email::request_in(r, h, attempts, &doc, &body, at(now), set_up).await }
        };
        // The password alone is not enough, nor a proof alone.
        let alone = ask(person(&id), password.clone(), 100).await.unwrap_err();
        assert!(
            matches!(&alone, crate::api::Error::Public(_, message) if message == email::CONFIRM_BOTH)
        );
        let proved_doc = proved(&f, &id, 200).await;
        let without = json!({"email":"next@example.com"});
        assert!(ask(proved_doc.clone(), without, 200).await.is_err());
        // Both together are.
        assert!(ask(proved_doc.clone(), password, 201).await.is_ok());
        // Removing the address follows the same rule.
        let words = json!({"current_password":"fixture-current-words"});
        let alone = email::remove(&r, &h, &attempts, &person(&id), &words, 300)
            .await
            .unwrap_err();
        assert!(
            matches!(&alone, crate::api::Error::Public(_, message) if message == email::CONFIRM_BOTH)
        );
        assert!(
            email::remove(&r, &h, &attempts, &proved_doc, &json!({}), 301)
                .await
                .is_err()
        );
        assert!(r.account_by_id(&id).await.unwrap().unwrap()["email_verified_at"].is_i64());
        email::remove(&r, &h, &attempts, &proved_doc, &words, 302)
            .await
            .unwrap();
        assert!(r.account_by_id(&id).await.unwrap().unwrap()["email_verified_at"].is_null());
    }

    #[tokio::test]
    async fn a_link_from_before_a_new_passkey_or_authenticator_is_shown_as_ended() {
        let f = Fixture::new().await;
        let r = f.repo();
        let id = f.active("genlink").await;
        let _token = link(&f, &id, "gen@example.com", 10).await;
        let doc = json!({"_user_id": id, "_credential": "person", "_role": "user",
            "_auth_key": format!("auth:fixture-{id}")});
        let view = email::view(&r, &doc, 11).await.unwrap().0;
        assert!(view["pending"].is_string());
        assert_eq!(view["here"], true);
        // A new generation (as adding a passkey or turning on an authenticator makes) ends it.
        let mut tx = f.pool.begin().await.unwrap();
        r.new_generation_in(&mut tx, &id, "passkey_added")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let view = email::view(&r, &doc, 12).await.unwrap().0;
        assert!(view["pending"].is_null());
        assert!(view["ended"].is_string());
        assert_eq!(view["here"], false);
    }

    #[tokio::test]
    async fn resending_needs_the_asking_sign_in_and_an_ended_link_is_not_shown_as_waiting() {
        let f = Fixture::new().await;
        let r = f.repo();
        let id = f.active("resender").await;
        let hash = crate::hash_password("fixture-current-words".into())
            .await
            .unwrap();
        let mut record = r.account_by_id(&id).await.unwrap().unwrap();
        record["password_hash"] = json!(hash);
        f.save(&id, &record).await;
        let h = host();
        let attempts = LoginAttempts::default();
        let asking = proved(&f, &id, 100).await;
        email::request_in(
            &r,
            &h,
            &attempts,
            &asking,
            &json!({"email":"wait@example.com"}),
            at(100),
            set_up,
        )
        .await
        .unwrap();
        let resend = |doc: Value, body: Value, now: u64| {
            let (r, h, attempts) = (&r, &h, &attempts);
            async move { email::resend_in(r, h, attempts, &doc, &body, at(now), set_up).await }
        };
        // Another sign-in without a proof cannot send it again; the asking one can.
        let stranger = json!({"_user_id": id, "_credential": "person", "_role": "user",
            "_auth_key": "auth:fixture-stranger"});
        assert!(resend(stranger.clone(), json!({}), 1_000).await.is_err());
        assert!(resend(asking.clone(), json!({}), 1_100).await.is_ok());
        assert!(resend(
            stranger,
            json!({"current_password":"fixture-current-words"}),
            1_200
        )
        .await
        .is_ok());
        // The newest link was asked for by the stranger's sign-in, which has no record: it
        // does not work, so the page does not show it as waiting.
        let view = email::view(&r, &person(&id), 1_201).await.unwrap().0;
        assert!(view["pending"].is_null());
        assert_eq!(view["ended"], "w…@example.com");
    }

    #[tokio::test]
    async fn removal_needs_no_paid_plan_and_frees_the_address() {
        let f = Fixture::new().await;
        let id = f.active("removeowner").await;
        let hash = crate::hash_password("fixture-current-words".into())
            .await
            .unwrap();
        let mut record = f.repo().account_by_id(&id).await.unwrap().unwrap();
        record["password_hash"] = json!(hash);
        f.save(&id, &record).await;
        let token = link(&f, &id, "remove@example.com", 10).await;
        assert!(f
            .repo()
            .verify_email(&settings(), &token, 11)
            .await
            .unwrap());
        let h = host();
        let attempts = LoginAttempts::default();
        let body = json!({"current_password":"fixture-current-words"});
        // A billing record keeps the address.
        let mut paid = f.repo().account_by_id(&id).await.unwrap().unwrap();
        paid["paid"] = json!({"until": 99, "reference": "r"});
        f.save(&id, &paid).await;
        assert!(
            email::remove(&f.repo(), &h, &attempts, &person(&id), &body, 12)
                .await
                .is_err()
        );
        paid.as_object_mut().unwrap().remove("paid");
        f.save(&id, &paid).await;
        assert!(
            email::remove(&f.repo(), &h, &attempts, &person(&id), &json!({}), 13)
                .await
                .is_err()
        );
        let _ = email::remove(&f.repo(), &h, &attempts, &person(&id), &body, 14)
            .await
            .unwrap();
        assert!(f.repo().account_by_id(&id).await.unwrap().unwrap()["email"].is_null());
        let other = f.active("nextowner").await;
        let again = link(&f, &other, "remove@example.com", 15).await;
        assert!(f
            .repo()
            .verify_email(&settings(), &again, 16)
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn mails_carry_no_account_text() {
        let f = Fixture::new().await;
        let id = f.active("Mallory <a href=x>").await;
        link(&f, &id, "victim@example.com", 10).await;
        let (_, message) = last_mail(&f).await.unwrap();
        assert!(!message.body.contains("Mallory") && !message.subject.contains("Mallory"));
        assert!(!message.body.contains("href"));
    }

    #[test]
    fn masks_keep_one_letter_and_the_domain() {
        assert_eq!(email::mask("alice@example.com"), "a…@example.com");
        assert_eq!(
            email::admin_summary(&json!({"email":"bob@example.com","email_verified_at":5})),
            json!({"verified": true, "masked": "b…@example.com"})
        );
        assert_eq!(
            email::admin_summary(&json!({"email":"bob@example.com"})),
            json!({"verified": false, "masked": null})
        );
    }

    /// Queued mails of `kind`, newest first.
    async fn mails_of(f: &Fixture, kind: &str) -> Vec<Message> {
        f.repo().hand_over_mail(0).await.unwrap();
        let rows: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT content FROM mail_outbox WHERE kind=? AND status='queued' ORDER BY id DESC",
        )
        .bind(kind)
        .fetch_all(&f.app)
        .await
        .unwrap();
        rows.iter()
            .map(|content| Message::from_value(&f.codec.unseal_app(content).unwrap()).unwrap())
            .collect()
    }
    fn reset_token(message: &Message) -> String {
        message
            .body
            .split("https://app.example.com/app#reset=")
            .nth(1)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned()
    }
    /// An active account with a verified address.
    async fn verified(f: &Fixture, name: &str, address: &str) -> String {
        let id = f.active(name).await;
        let token = link(f, &id, address, 10).await;
        assert!(f
            .repo()
            .verify_email(&settings(), &token, 11)
            .await
            .unwrap());
        id
    }
    /// Ask for a reset link, then run the mail sender's part of the request.
    async fn reset_requested(f: &Fixture, address: &str, now: i64) {
        f.repo().request_password_reset(address, now).await.unwrap();
        f.repo()
            .send_requested_resets(Some(&settings()), now)
            .await
            .unwrap();
    }
    /// The rows a reset request can write: queue entries, reset tokens and reset mails.
    async fn reset_rows(f: &Fixture) -> (i64, i64, i64) {
        f.repo().hand_over_mail(0).await.unwrap();
        let (requests, links): (i64, i64) = sqlx::query_as(
            "SELECT (SELECT COUNT(*) FROM password_reset_requests),
                (SELECT COUNT(*) FROM account_tokens WHERE purpose=?)",
        )
        .bind(crate::account_tokens::PASSWORD_RESET)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        let mails =
            sqlx::query_scalar("SELECT COUNT(*) FROM mail_outbox WHERE kind='password_reset'")
                .fetch_one(&f.app)
                .await
                .unwrap();
        (requests, links, mails)
    }

    #[tokio::test]
    async fn only_a_verified_active_person_gets_a_reset_link() {
        let f = Fixture::new().await;
        let r = f.repo();
        let id = verified(&f, "resetowner", "reset@example.com").await;
        // Unknown and unverified (pending link only) addresses: nothing queued.
        reset_requested(&f, "nobody@example.com", 100).await;
        let unverified = f.active("unverified").await;
        link(&f, &unverified, "pending@example.com", 100).await;
        reset_requested(&f, "pending@example.com", 101).await;
        assert!(mails_of(&f, "password_reset").await.is_empty());
        // Suspended: nothing queued.
        let mut record = r.account_by_id(&id).await.unwrap().unwrap();
        record["status"] = json!("suspended");
        f.save(&id, &record).await;
        reset_requested(&f, "reset@example.com", 102).await;
        assert!(mails_of(&f, "password_reset").await.is_empty());
        // Active and verified (any case): one link to the verified address.
        record["status"] = json!("active");
        f.save(&id, &record).await;
        reset_requested(&f, "RESET@example.com", 103).await;
        let sent = mails_of(&f, "password_reset").await;
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].to, "reset@example.com");
        assert_eq!(reset_token(&sent[0]).len(), 64);
    }

    #[tokio::test]
    async fn a_mail_reaches_the_outbox_once_wherever_the_hand_over_stops() {
        let f = Fixture::new().await;
        let r = f.repo();
        let set_up = settings();
        let id = f.active("handover").await;
        let asking = sign_in_record(&f, &id).await;
        let ask =
            |now| r.request_email_verification(&set_up, &id, Some(&asking), "one@example.com", now);
        let staged = |status: &'static str| {
            let pool = &f.pool;
            async move {
                sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM mail_stage WHERE status=?")
                    .bind(status)
                    .fetch_one(pool)
                    .await
                    .unwrap()
            }
        };
        let stop = |on: &'static str| {
            let pool = if on.contains("outbox") {
                &f.app
            } else {
                &f.pool
            };
            async move {
                sqlx::query(&format!(
                    "CREATE TRIGGER stop BEFORE {on} BEGIN SELECT RAISE(ABORT,'stopped'); END"
                ))
                .execute(pool)
                .await
                .unwrap();
            }
        };
        let go_on = || async {
            for file in [&f.app, &f.pool] {
                sqlx::query("DROP TRIGGER IF EXISTS stop")
                    .execute(file)
                    .await
                    .unwrap();
            }
        };
        // Stopped before the outbox has it, then after it but before the row is marked.
        ask(100).await.unwrap();
        for on in ["INSERT ON mail_outbox", "UPDATE ON mail_stage"] {
            stop(on).await;
            assert!(r.hand_over_mail(101).await.is_err(), "{on}");
            assert_eq!(staged("queued").await, 1, "{on}");
            go_on().await;
        }
        assert_eq!(r.hand_over_mail(102).await.unwrap(), 1);
        assert_eq!(r.hand_over_mail(103).await.unwrap(), 0);
        assert_eq!(mails(&f).await, 1);
        let kept: Option<Vec<u8>> = sqlx::query_scalar("SELECT content FROM mail_stage")
            .fetch_one(&f.pool)
            .await
            .unwrap();
        assert_eq!(kept, None);
        // The account change that fails leaves no mail.
        stop("INSERT ON mail_stage").await;
        assert!(ask(104).await.is_err());
        go_on().await;
        assert_eq!(r.hand_over_mail(105).await.unwrap(), 0);
        let links: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM account_tokens")
            .fetch_one(&f.pool)
            .await
            .unwrap();
        assert_eq!(links, 1);
        // Handed-over mail counts for a day and is then forgotten.
        assert_eq!(staged("done").await, 1);
        r.hand_over_mail(100 + 86_399).await.unwrap();
        assert_eq!(staged("done").await, 1);
        r.hand_over_mail(100 + 86_400).await.unwrap();
        assert_eq!(staged("done").await, 0);
    }

    #[tokio::test]
    async fn a_held_reset_mail_leaves_the_older_link_working() {
        let f = Fixture::new().await;
        let r = f.repo();
        let id = verified(&f, "heldreset", "held@example.com").await;
        let hash = || crate::hash_password("fixture-next-words".into());
        // The verification mail and two resets fill the address's hour (3).
        reset_requested(&f, "held@example.com", 200).await;
        reset_requested(&f, "held@example.com", 201).await;
        let mailed = reset_token(&mails_of(&f, "password_reset").await[0]);
        let (_, tokens, _) = reset_rows(&f).await;
        // Someone asks again: the mail is held back and no new link is issued.
        reset_requested(&f, "held@example.com", 202).await;
        assert_eq!(reset_rows(&f).await.1, tokens);
        let held: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM mail_outbox WHERE kind='password_reset' AND status='held'",
        )
        .fetch_one(&f.app)
        .await
        .unwrap();
        assert_eq!(held, 1);
        // The link already mailed still works.
        assert_eq!(
            r.confirm_password_reset(&mailed, &hash().await.unwrap(), 203)
                .await
                .unwrap()
                .as_deref(),
            Some(id.as_str())
        );
    }

    #[tokio::test]
    async fn a_reset_removes_only_recent_passkeys_and_authenticators_and_warns() {
        const DAY: i64 = 86_400;
        let f = Fixture::new().await;
        let r = f.repo().with_mail_settings(settings());
        let id = verified(&f, "resetkeys", "keys@example.com").await;
        let other = f.active("otherkeys").await;
        let now = wall();
        // The owner's passkey is 40 days old; the intruder's and another account's are new.
        for (user, credential, label, added) in [
            (&id, &b"cred-mine"[..], "mine", now - 40 * DAY),
            (&id, &b"cred-intruder"[..], "intruder", now - DAY),
            (&other, &b"cred-theirs"[..], "theirs", now - DAY),
        ] {
            let mut tx = f.pool.begin().await.unwrap();
            let sealed = r.seal(&json!({"label": label})).unwrap();
            let new = crate::account_passkeys::New {
                credential_id: credential,
                user_id: user,
                user_handle: &[7; 16],
                sign_count: 0,
                value: &sealed,
            };
            assert!(crate::account_passkeys::insert(&mut tx, &new, added)
                .await
                .unwrap());
            r.new_generation_in(&mut tx, user, "passkey_added")
                .await
                .unwrap();
            tx.commit().await.unwrap();
        }
        // An authenticator turned on yesterday (the intruder's too).
        let mut tx = f.pool.begin().await.unwrap();
        let factors = json!({"totp": {"secret": crate::account_factors::new_secret(),
            "enabled_at": now - DAY, "last_step": 0}, "recovery": []});
        crate::account_factors::write(&mut tx, &id, &r.seal(&factors).unwrap())
            .await
            .unwrap();
        r.new_generation_in(&mut tx, &id, "authenticator_enabled")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        reset_requested(&f, "keys@example.com", now).await;
        let token = reset_token(&mails_of(&f, "password_reset").await[0]);
        // Looking shows the username, this account's passkeys (opaque ids) and the
        // authenticator, each marked removable or not, and keeps the link.
        let view = r.reset_link_view(&token, now + 1).await.unwrap().unwrap();
        assert_eq!(view["username"], "resetkeys");
        let listed = view["passkeys"].as_array().unwrap();
        assert_eq!(listed.len(), 2);
        let row = |label: &str| listed.iter().find(|p| p["label"] == label).unwrap().clone();
        assert_eq!(row("mine")["removable"], false);
        assert_eq!(row("intruder")["removable"], true);
        assert_eq!(
            row("intruder")["id"],
            crate::password_reset::reset_row_id(b"cred-intruder")
        );
        assert!(listed.iter().all(|p| p.as_object().unwrap().len() == 5));
        assert_eq!(view["authenticator"]["removable"], true);
        assert!(r
            .reset_link_view(&"0".repeat(64), now + 1)
            .await
            .unwrap()
            .is_none());
        // Asking to remove everything removes only the recent ones of this account.
        let ids = vec![
            crate::password_reset::reset_row_id(b"cred-mine"),
            crate::password_reset::reset_row_id(b"cred-intruder"),
            crate::password_reset::reset_row_id(b"cred-theirs"),
            crate::password_reset::AUTHENTICATOR_ID.to_owned(),
        ];
        let hash = crate::hash_password("fixture-next-words".into())
            .await
            .unwrap();
        let done = r
            .confirm_password_reset_removing(&token, &hash, &ids, now + 2)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(done.user_id, id);
        assert!(done.removed);
        assert_eq!((done.passkeys_left, done.authenticator_on), (1, false));
        let mut conn = f.pool.acquire().await.unwrap();
        let left: Vec<_> = crate::account_passkeys::of_user(&mut conn, &id)
            .await
            .unwrap()
            .into_iter()
            .map(|p| p.credential_id)
            .collect();
        assert_eq!(left, vec![b"cred-mine".to_vec()]);
        assert_eq!(
            crate::account_passkeys::count(&mut conn, &other)
                .await
                .unwrap(),
            1
        );
        drop(conn);
        // With the link alone the old passkey, and so the second step, stays.
        assert!(crate::account_rows::has_second_factor(&f.pool, &id)
            .await
            .unwrap());
        // The removal is warned by mail in the same transaction.
        assert_eq!(mails_of(&f, "sign_in_changed").await.len(), 1);
        // A used link shows nothing.
        assert!(r.reset_link_view(&token, now + 3).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn removing_a_passkey_or_all_factors_sends_one_mail_and_one_entry() {
        let f = Fixture::new().await;
        let r = f.repo().with_mail_settings(settings());
        let id = verified(&f, "warnedkeys", "warned@example.com").await;
        let mut tx = f.pool.begin().await.unwrap();
        let sealed = r.seal(&json!({"label": "laptop"})).unwrap();
        let new = crate::account_passkeys::New {
            credential_id: b"cred-warned",
            user_id: &id,
            user_handle: &[7; 16],
            sign_count: 0,
            value: &sealed,
        };
        let now = wall();
        assert!(crate::account_passkeys::insert(&mut tx, &new, now - 20)
            .await
            .unwrap());
        r.new_generation_in(&mut tx, &id, "passkey_added")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let h = host();
        let doc = proved(&f, &id, now - 10).await;
        crate::passkeys::remove(
            &r,
            &h,
            &doc,
            &axum::http::HeaderMap::new(),
            &crate::webauthn::base64url(b"cred-warned"),
            false,
            u64::try_from(now).unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(mails_of(&f, "sign_in_changed").await.len(), 1);
        let removed = crate::sign_in_changes::Change::PasskeyRemoved
            .notice()
            .to_owned();
        assert_eq!(
            h.notices.lock().unwrap().as_slice(),
            [(id.clone(), removed)]
        );
        // The administrator removing every factor warns the same way, and the stored event
        // names the administrator.
        h.admin.store(true, std::sync::atomic::Ordering::SeqCst);
        let helper = json!({"_user_id": "helper-admin"});
        let add_passkey = |user: String, credential: &'static [u8]| {
            let (f, r) = (&f, &r);
            async move {
                let mut tx = f.pool.begin().await.unwrap();
                let sealed = r.seal(&json!({"label": "phone"})).unwrap();
                let new = crate::account_passkeys::New {
                    credential_id: credential,
                    user_id: &user,
                    user_handle: &[7; 16],
                    sign_count: 0,
                    value: &sealed,
                };
                assert!(crate::account_passkeys::insert(&mut tx, &new, 40)
                    .await
                    .unwrap());
                r.new_generation_in(&mut tx, &user, "passkey_added")
                    .await
                    .unwrap();
                tx.commit().await.unwrap();
            }
        };
        add_passkey(id.clone(), b"cred-again").await;
        crate::second_factor::admin_remove(&r, &h, &helper, &id)
            .await
            .unwrap();
        assert_eq!(mails_of(&f, "sign_in_changed").await.len(), 2);
        assert_eq!(h.notices.lock().unwrap().len(), 2);
        let by: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM events WHERE kind='second_factors_removed_by_administrator'",
        )
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!(by, 1);
        // Nothing to remove: refused, nothing changes, no entry.
        let refused = |result: crate::api::Api| match result {
            Err(crate::api::Error::Public(status, message)) => (status.as_u16(), message),
            _ => panic!("expected a refusal"),
        };
        let before = r.account_by_id(&id).await.unwrap().unwrap()["generation"].clone();
        assert_eq!(
            refused(crate::second_factor::admin_remove(&r, &h, &helper, &id).await),
            (409, crate::second_factor::ADMIN_REMOVE_NOTHING.to_owned())
        );
        assert_eq!(
            r.account_by_id(&id).await.unwrap().unwrap()["generation"],
            before
        );
        assert_eq!(h.notices.lock().unwrap().len(), 2);
        // Never one's own account, never the original administrator's.
        assert_eq!(
            refused(crate::second_factor::admin_remove(&r, &h, &helper, "admin").await),
            (403, crate::second_factor::ADMIN_REMOVE_ORIGINAL.to_owned())
        );
        add_passkey(id.clone(), b"cred-own").await;
        assert_eq!(
            refused(
                crate::second_factor::admin_remove(&r, &h, &json!({"_user_id": id}), &id).await
            ),
            (403, crate::second_factor::ADMIN_REMOVE_OWN.to_owned())
        );
        // Without a confirmed address there is no mail, and the entry is still written.
        let plain = f.active("unwarned").await;
        add_passkey(plain.clone(), b"cred-plain").await;
        crate::second_factor::admin_remove(&r, &h, &helper, &plain)
            .await
            .unwrap();
        assert_eq!(mails_of(&f, "sign_in_changed").await.len(), 2);
        assert_eq!(h.notices.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn a_connected_outside_agent_has_a_mail_of_its_own() {
        let f = Fixture::new().await;
        let r = f.repo().with_mail_settings(settings());
        let id = verified(&f, "connected", "connected@example.com").await;
        let notice = r.outside_agent_connected(&id, wall()).await.unwrap();
        assert!(notice.contains("outside agent"));
        let (_, message) = last_mail(&f).await.unwrap();
        assert_eq!(message.to, "connected@example.com");
        assert_eq!(
            message.subject,
            format!(
                "An outside agent was connected to your {} account",
                webagent_configuration::brand::name()
            )
        );
        assert!(message.body.contains("change or reset your password"));
        // The advice for a changed sign-in would send the person looking for a passkey.
        assert!(!message.body.contains("passkey"));
    }

    #[tokio::test]
    async fn each_sign_in_change_sends_one_mail_and_one_entry() {
        use crate::sign_in_changes::Change;
        let f = Fixture::new().await;
        let r = f.repo().with_mail_settings(settings());
        let id = verified(&f, "allwarned", "all@example.com").await;
        let h = host();
        let attempts = LoginAttempts::default();
        let headers = axum::http::HeaderMap::new();
        // Real times: the rename reads the clock, and older queued mail would be dropped. Warnings
        // to one address are capped per hour (3 in this file's settings), so the first three
        // changes happen an hour before the rename: each change still sends exactly one mail.
        let now = wall();
        let early = now - 3_720;
        let at = |later: i64| u64::try_from(now + later).unwrap();
        // Authenticator on.
        let doc = proved(&f, &id, early).await;
        crate::second_factor::totp_setup(&r, &h, &doc, at(-3_720))
            .await
            .unwrap();
        let secret = secret_of(&f, &id).await;
        crate::second_factor::totp_enable(
            &r,
            &h,
            &doc,
            &headers,
            &json!({"code": code(&secret, early)}),
            false,
            at(-3_720),
        )
        .await
        .unwrap();
        assert_eq!(mails_of(&f, "sign_in_changed").await.len(), 1);
        // New recovery codes.
        let doc = proved(&f, &id, early + 40).await;
        crate::second_factor::new_recovery_codes(&r, &h, &doc, &headers, false, at(-3_680))
            .await
            .unwrap();
        assert_eq!(mails_of(&f, "sign_in_changed").await.len(), 2);
        // Authenticator off.
        let doc = proved(&f, &id, early + 80).await;
        crate::second_factor::totp_disable(&r, &h, &doc, &headers, false, at(-3_640))
            .await
            .unwrap();
        assert_eq!(mails_of(&f, "sign_in_changed").await.len(), 3);
        // A new username, by the person, now.
        let doc = proved(&f, &id, now).await;
        crate::self_service::update_profile(
            &r,
            &h,
            &attempts,
            &doc,
            &json!({"username": "allwarned-renamed", "display_name": "All"}),
            at(0),
        )
        .await
        .unwrap();
        assert_eq!(mails_of(&f, "sign_in_changed").await.len(), 4);
        // Each mail goes to the confirmed address and says which change it was.
        let (kind, message) = last_mail(&f).await.unwrap();
        assert_eq!(
            (kind.as_str(), message.to.as_str()),
            ("sign_in_changed", "all@example.com")
        );
        assert!(message.body.contains(
            &Change::UsernameChanged
                .mail_sentence()
                .unwrap()
                .replace("{app}", &webagent_configuration::brand::name())
        ));
        assert!(!message.body.contains("{app}"));
        let notices: Vec<String> = h
            .notices
            .lock()
            .unwrap()
            .iter()
            .map(|n| n.1.clone())
            .collect();
        assert_eq!(
            notices,
            [
                Change::AuthenticatorOn.notice(),
                Change::RecoveryCodesReplaced.notice(),
                Change::AuthenticatorOff.notice(),
                Change::UsernameChanged.notice(),
            ]
        );
    }

    #[tokio::test]
    async fn a_reset_keeps_an_older_authenticator_and_sign_in_still_asks_for_a_code() {
        const DAY: i64 = 86_400;
        let f = Fixture::new().await;
        let r = f.repo().with_mail_settings(settings());
        let id = verified(&f, "oldfactor", "old@example.com").await;
        let now = wall();
        let mut tx = f.pool.begin().await.unwrap();
        let factors = json!({"totp": {"secret": crate::account_factors::new_secret(),
            "enabled_at": now - 40 * DAY, "last_step": 0}, "recovery": []});
        crate::account_factors::write(&mut tx, &id, &r.seal(&factors).unwrap())
            .await
            .unwrap();
        r.new_generation_in(&mut tx, &id, "authenticator_enabled")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        reset_requested(&f, "old@example.com", now).await;
        let token = reset_token(&mails_of(&f, "password_reset").await[0]);
        let view = r.reset_link_view(&token, now + 1).await.unwrap().unwrap();
        assert_eq!(view["authenticator"]["removable"], false);
        let hash = crate::hash_password("fixture-next-words".into())
            .await
            .unwrap();
        let ids = vec![crate::password_reset::AUTHENTICATOR_ID.to_owned()];
        let done = r
            .confirm_password_reset_removing(&token, &hash, &ids, now + 2)
            .await
            .unwrap()
            .unwrap();
        assert!(!done.removed);
        assert!(done.authenticator_on);
        assert!(crate::account_rows::has_second_factor(&f.pool, &id)
            .await
            .unwrap());
        assert_eq!(mails_of(&f, "sign_in_changed").await.len(), 0);
    }

    #[tokio::test]
    async fn the_reset_route_answers_inspect_and_refuses_malformed_lists() {
        let f = Fixture::new().await;
        let r = f.repo().with_mail_settings(settings());
        let id = verified(&f, "resetroute", "route@example.com").await;
        // A passkey added just before the reset, which the route removes.
        let mut tx = f.pool.begin().await.unwrap();
        let sealed = r.seal(&json!({"label": "new"})).unwrap();
        let new = crate::account_passkeys::New {
            credential_id: b"cred-route",
            user_id: &id,
            user_handle: &[7; 16],
            sign_count: 0,
            value: &sealed,
        };
        assert!(crate::account_passkeys::insert(&mut tx, &new, 150)
            .await
            .unwrap());
        r.new_generation_in(&mut tx, &id, "passkey_added")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        reset_requested(&f, "route@example.com", 200).await;
        let token = reset_token(&mails_of(&f, "password_reset").await[0]);
        let h = host();
        let attempts = LoginAttempts::default();
        let headers = axum::http::HeaderMap::new();
        let call = |body: Value, now: u64| {
            let (r, h, attempts, headers) = (&r, &h, &attempts, &headers);
            async move {
                crate::password_reset::confirm(r, h, attempts, headers, &body, false, at(now))
                    .await
                    .map(|axum::Json(answer)| answer)
            }
        };
        let view = call(json!({"token": token, "inspect": true}), 201)
            .await
            .unwrap();
        assert_eq!(view["username"], "resetroute");
        assert_eq!(view["passkeys"].as_array().unwrap().len(), 1);
        assert_eq!(view["passkeys"][0]["removable"], true);
        assert!(view["authenticator"].is_null());
        let bad = call(json!({"token": "0".repeat(64), "inspect": true}), 202).await;
        assert!(matches!(bad, Err(crate::api::Error::Public(status, _)) if status == 400));
        for list in [
            json!("all"),
            json!(["short"]),
            json!(vec!["a".repeat(16); 12]),
        ] {
            let refused = call(
                json!({"token": token, "new_password": "fixture-next-words",
                    "remove_passkeys": list}),
                203,
            )
            .await;
            assert!(matches!(
                refused,
                Err(crate::api::Error::Public(status, ref message))
                    if status == 400 && message == "Invalid passkey list"
            ));
        }
        let done = call(
            json!({"token": token, "new_password": "fixture-next-words",
                "remove_passkeys": [crate::password_reset::reset_row_id(b"cred-route")]}),
            204,
        )
        .await
        .unwrap();
        assert_eq!(done["username"], "resetroute");
        assert_eq!(
            (
                done["passkeys_left"].clone(),
                done["authenticator_on"].clone()
            ),
            (json!(0), json!(false))
        );
        // The removal writes its entry.
        assert_eq!(
            h.notices.lock().unwrap().as_slice(),
            [(
                id.clone(),
                crate::sign_in_changes::Change::RemovedByReset
                    .notice()
                    .to_owned()
            )]
        );
    }

    #[tokio::test]
    async fn a_reset_link_dies_with_newer_links_and_account_changes() {
        let f = Fixture::new().await;
        let r = f.repo();
        let s = settings();
        let id = verified(&f, "resetlinks", "links@example.com").await;
        let hash = || crate::hash_password("fixture-next-words".into());
        // A newer link retires the older one.
        reset_requested(&f, "links@example.com", 200).await;
        let older = reset_token(&mails_of(&f, "password_reset").await[0]);
        reset_requested(&f, "links@example.com", 201).await;
        let newer = reset_token(&mails_of(&f, "password_reset").await[0]);
        assert_ne!(older, newer);
        assert!(r
            .confirm_password_reset(&older, &hash().await.unwrap(), 202)
            .await
            .unwrap()
            .is_none());
        // A password change since the link (new generation) kills it.
        let generation = r.account_by_id(&id).await.unwrap().unwrap()["generation"]
            .as_str()
            .unwrap()
            .to_owned();
        r.replace_user_password(&id, &generation, "fixture-password-hash-replacement", "g9")
            .await
            .unwrap();
        assert!(r
            .confirm_password_reset(&newer, &hash().await.unwrap(), 203)
            .await
            .unwrap()
            .is_none());
        // An address change since the link kills it.
        reset_requested(&f, "links@example.com", 3_900).await;
        let before_move = reset_token(&mails_of(&f, "password_reset").await[0]);
        let moved = link(&f, &id, "moved@example.com", 3_901).await;
        assert!(r.verify_email(&s, &moved, 3_902).await.unwrap());
        assert!(r
            .confirm_password_reset(&before_move, &hash().await.unwrap(), 3_903)
            .await
            .unwrap()
            .is_none());
        // Expired after 30 minutes.
        reset_requested(&f, "moved@example.com", 4_000).await;
        let late = reset_token(&mails_of(&f, "password_reset").await[0]);
        assert!(r
            .confirm_password_reset(&late, &hash().await.unwrap(), 4_000 + 1_800)
            .await
            .unwrap()
            .is_none());
        // The newest live link works once.
        reset_requested(&f, "moved@example.com", 8_000).await;
        let fresh = reset_token(&mails_of(&f, "password_reset").await[0]);
        let before = r.account_by_id(&id).await.unwrap().unwrap()["generation"].clone();
        assert_eq!(
            r.confirm_password_reset(&fresh, &hash().await.unwrap(), 8_001)
                .await
                .unwrap()
                .as_deref(),
            Some(id.as_str())
        );
        assert!(r
            .confirm_password_reset(&fresh, &hash().await.unwrap(), 8_002)
            .await
            .unwrap()
            .is_none());
        let after = r.account_by_id(&id).await.unwrap().unwrap();
        // New generation: every earlier sign-in is refused on its next request.
        assert_ne!(after["generation"], before);
        assert!(crate::verify_password(
            after["password_hash"].as_str().unwrap().into(),
            "fixture-next-words".into()
        )
        .await
        .unwrap());
    }

    #[tokio::test]
    async fn the_reset_request_answer_is_the_same_for_every_address() {
        let f = Fixture::new().await;
        verified(&f, "sameanswer", "known@example.com").await;
        let suspended = verified(&f, "suspendedone", "away@example.com").await;
        let mut record = f.repo().account_by_id(&suspended).await.unwrap().unwrap();
        record["status"] = json!("suspended");
        f.save(&suspended, &record).await;
        let h = host();
        let attempts = LoginAttempts::default();
        let headers = axum::http::HeaderMap::new();
        let mut answers = Vec::new();
        let mut writes = Vec::new();
        for (minute, address) in [
            "known@example.com",
            "unknown@example.com",
            "away@example.com",
        ]
        .into_iter()
        .enumerate()
        {
            let (status, axum::Json(body)) = crate::password_reset::request_in(
                &f.repo(),
                &h,
                &attempts,
                &headers,
                &json!({ "email": address }),
                false,
                at(300 + 60 * u64::try_from(minute).unwrap()),
                set_up,
            )
            .await
            .unwrap();
            answers.push((status, body.to_string()));
            writes.push(reset_rows(&f).await);
        }
        // Identical status and body for a verified active, an unknown and a suspended address.
        assert!(answers.iter().all(|answer| *answer == answers[0]));
        assert_eq!(answers[0].0, axum::http::StatusCode::ACCEPTED);
        // The same single write for each: one more queue entry, and no token or mail yet.
        assert_eq!(writes, vec![(1, 0, 0), (2, 0, 0), (3, 0, 0)]);
        // The mail sender's pass empties the queue; only the verified active account got a link.
        assert_eq!(
            f.repo()
                .send_requested_resets(Some(&settings()), 480)
                .await
                .unwrap(),
            1
        );
        assert_eq!(reset_rows(&f).await, (0, 1, 1));
        assert_eq!(
            mails_of(&f, "password_reset").await[0].to,
            "known@example.com"
        );
    }

    #[tokio::test]
    async fn a_full_reset_queue_drops_requests_with_the_same_answer() {
        let f = Fixture::new().await;
        verified(&f, "queuefull", "full@example.com").await;
        // The queue at its limit, with lookup values no account uses.
        sqlx::query(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<?)
             INSERT INTO password_reset_requests(lookup,created_at) SELECT CAST(i AS BLOB),700 FROM n",
        )
        .bind(crate::password_reset::REQUEST_QUEUE_LIMIT)
        .execute(&f.pool)
        .await
        .unwrap();
        let full = (crate::password_reset::REQUEST_QUEUE_LIMIT, 0, 0);
        assert_eq!(reset_rows(&f).await, full);
        let (status, axum::Json(body)) = crate::password_reset::request_in(
            &f.repo(),
            &host(),
            &LoginAttempts::default(),
            &axum::http::HeaderMap::new(),
            &json!({"email": "full@example.com"}),
            false,
            at(700),
            set_up,
        )
        .await
        .unwrap();
        assert_eq!(status, axum::http::StatusCode::ACCEPTED);
        assert_eq!(body["message"], crate::password_reset::REQUESTED);
        // Dropped: nothing was added, and the drop is counted for the mail sender's log.
        assert_eq!(reset_rows(&f).await, full);
        assert!(crate::password_reset::take_dropped_requests() >= 1);
        // One pass handles every entry and sends nothing; then a request fits again.
        assert_eq!(
            f.repo()
                .send_requested_resets(Some(&settings()), 701)
                .await
                .unwrap(),
            0
        );
        assert_eq!(reset_rows(&f).await, (0, 0, 0));
        reset_requested(&f, "full@example.com", 702).await;
        assert_eq!(reset_rows(&f).await, (0, 1, 1));
    }

    #[tokio::test]
    async fn repeated_reset_requests_for_one_address_share_one_entry() {
        let f = Fixture::new().await;
        verified(&f, "repeated", "again@example.com").await;
        let r = f.repo();
        for (now, address) in [
            (800, "again@example.com"),
            (801, "AGAIN@example.com"),
            (802, "again@example.com"),
        ] {
            r.request_password_reset(address, now).await.unwrap();
        }
        assert_eq!(reset_rows(&f).await, (1, 0, 0));
        assert_eq!(
            r.send_requested_resets(Some(&settings()), 803)
                .await
                .unwrap(),
            1
        );
        assert_eq!(reset_rows(&f).await, (0, 1, 1));
    }

    #[tokio::test]
    async fn reset_requests_left_for_an_hour_are_dropped_unsent() {
        let f = Fixture::new().await;
        verified(&f, "latereset", "late@example.com").await;
        let r = f.repo();
        r.request_password_reset("late@example.com", 900)
            .await
            .unwrap();
        // Mail not set up: the entry waits, and goes when it is an hour old.
        assert_eq!(r.send_requested_resets(None, 900 + 3_599).await.unwrap(), 0);
        assert_eq!(reset_rows(&f).await, (1, 0, 0));
        assert_eq!(r.send_requested_resets(None, 900 + 3_600).await.unwrap(), 0);
        assert_eq!(reset_rows(&f).await, (0, 0, 0));
        // A request that is an hour old when mail works again is dropped, not sent late.
        r.request_password_reset("late@example.com", 10_000)
            .await
            .unwrap();
        assert_eq!(
            r.send_requested_resets(Some(&settings()), 10_000 + 3_600)
                .await
                .unwrap(),
            0
        );
        assert_eq!(reset_rows(&f).await, (0, 0, 0));
    }

    #[tokio::test]
    async fn a_failing_reset_request_is_dropped_without_holding_up_the_rest() {
        let f = Fixture::new().await;
        let broken = verified(&f, "brokenrecord", "broken@example.com").await;
        verified(&f, "nextinline", "next@example.com").await;
        let r = f.repo();
        r.request_password_reset("broken@example.com", 950)
            .await
            .unwrap();
        r.request_password_reset("next@example.com", 951)
            .await
            .unwrap();
        // The first account's record no longer opens, so its request fails.
        sqlx::query("UPDATE user_accounts SET value=x'00' WHERE user_id=?")
            .bind(&broken)
            .execute(&f.pool)
            .await
            .unwrap();
        assert!(r
            .send_requested_resets(Some(&settings()), 952)
            .await
            .is_err());
        // Both entries are gone, and the second still got its link.
        assert_eq!(reset_rows(&f).await, (0, 1, 1));
        assert_eq!(
            mails_of(&f, "password_reset").await[0].to,
            "next@example.com"
        );
    }

    #[tokio::test]
    async fn the_sixth_reset_request_in_a_minute_from_one_address_is_refused() {
        let f = Fixture::new().await;
        let h = host();
        let attempts = LoginAttempts::default();
        let headers = axum::http::HeaderMap::new();
        for n in 0..6 {
            let reply = crate::password_reset::request_in(
                &f.repo(),
                &h,
                &attempts,
                &headers,
                &json!({"email":"nobody@example.com"}),
                false,
                at(1_000 + n),
                set_up,
            )
            .await;
            if n < 5 {
                assert!(reply.is_ok(), "request {n}");
            } else {
                assert!(
                    matches!(reply, Err(crate::api::Error::Public(status, _)) if status == axum::http::StatusCode::TOO_MANY_REQUESTS)
                );
            }
        }
        // Another client address is still admitted in the same minute.
        let other = crate::AdmissionContext {
            now: 1_005,
            client: std::net::Ipv4Addr::new(198, 51, 100, 7).into(),
        };
        assert!(crate::password_reset::request_in(
            &f.repo(),
            &h,
            &attempts,
            &headers,
            &json!({"email":"nobody@example.com"}),
            false,
            other,
            set_up,
        )
        .await
        .is_ok());
    }

    #[tokio::test]
    async fn administrators_alone_send_a_reset_and_never_see_the_link() {
        let f = Fixture::new().await;
        let id = verified(&f, "adminreset", "helped@example.com").await;
        let h = host();
        let identity = json!({"_user_id": "admin"});
        let refused =
            crate::password_reset::admin_send_in(&f.repo(), &h, &identity, &id, 500, set_up)
                .await
                .unwrap_err();
        assert!(
            matches!(refused, crate::api::Error::Public(status, _) if status == axum::http::StatusCode::FORBIDDEN)
        );
        assert!(mails_of(&f, "password_reset").await.is_empty());
        h.admin.store(true, Ordering::SeqCst);
        let answer =
            crate::password_reset::admin_send_in(&f.repo(), &h, &identity, &id, 501, set_up)
                .await
                .unwrap()
                .0;
        assert_eq!(answer["sent"], true);
        assert!(!answer.to_string().contains("reset="));
        assert_eq!(mails_of(&f, "password_reset").await.len(), 1);
        // An account without a verified address: "no verified address", nothing queued.
        let plain = f.active("noaddress").await;
        let answer =
            crate::password_reset::admin_send_in(&f.repo(), &h, &identity, &plain, 502, set_up)
                .await
                .unwrap()
                .0;
        assert_eq!(answer["sent"], false);
        assert_eq!(mails_of(&f, "password_reset").await.len(), 1);
    }

    #[tokio::test]
    async fn reset_mail_carries_no_account_text() {
        let f = Fixture::new().await;
        verified(&f, "Mallory <b>", "victim2@example.com").await;
        reset_requested(&f, "victim2@example.com", 600).await;
        let message = &mails_of(&f, "password_reset").await[0];
        assert!(!message.body.contains("Mallory") && !message.subject.contains("Mallory"));
    }

    /// An active account with a real password hash, and its person sign-in document.
    async fn person_with_password(f: &Fixture, name: &str) -> (String, Value) {
        let id = f.active(name).await;
        let hash = crate::hash_password(concat!("fixture", "-sign-words").into())
            .await
            .unwrap();
        let mut record = f.repo().account_by_id(&id).await.unwrap().unwrap();
        record["password_hash"] = json!(hash);
        f.save(&id, &record).await;
        let doc = json!({"_user_id": id, "_credential": "person", "_role": "user",
            "_auth_key": format!("auth:{name}-sign-in")});
        (id, doc)
    }
    /// The current (pending or enabled) authenticator secret, read as the server holds it.
    async fn secret_of(f: &Fixture, id: &str) -> Vec<u8> {
        let sealed: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM account_factors WHERE user_id=?")
                .bind(id)
                .fetch_one(&f.pool)
                .await
                .unwrap();
        let value = f.codec.unseal(&sealed).unwrap();
        let hex = value["totp"]["secret"]
            .as_str()
            .or(value["pending"]["secret"].as_str())
            .unwrap()
            .to_owned();
        (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
            .collect()
    }
    fn code(secret: &[u8], now: i64) -> String {
        crate::account_factors::code_at(secret, now / 30)
    }
    /// Re-authenticate, set up and enable the authenticator at `now`; returns the recovery codes.
    async fn enable(f: &Fixture, id: &str, doc: &Value, now: u64) -> Vec<String> {
        let h = host();
        let attempts = LoginAttempts::default();
        let _ = crate::second_factor::reauth(
            &f.repo(),
            &h,
            &attempts,
            doc,
            &json!({"password": concat!("fixture", "-sign-words")}),
            now,
        )
        .await
        .unwrap();
        let setup = crate::second_factor::totp_setup(&f.repo(), &h, doc, now)
            .await
            .unwrap()
            .0;
        assert!(setup["link"]
            .as_str()
            .unwrap()
            .starts_with("otpauth://totp/"));
        let secret = secret_of(f, id).await;
        let response = crate::second_factor::totp_enable(
            &f.repo(),
            &h,
            doc,
            &axum::http::HeaderMap::new(),
            &json!({"code": code(&secret, i64::try_from(now).unwrap())}),
            false,
            now,
        )
        .await
        .unwrap();
        assert!(
            response.headers().get("set-cookie").is_some(),
            "the current sign-in is re-issued"
        );
        let body = axum::body::to_bytes(response.into_body(), 65_536)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        body["recovery_codes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|code| code.as_str().unwrap().to_owned())
            .collect()
    }
    async fn sign_in(f: &Fixture, name: &str, now: u64) -> axum::response::Response {
        crate::authentication_api::login(
            &f.repo(),
            &host(),
            &LoginAttempts::default(),
            &axum::http::HeaderMap::new(),
            &json!({"username": name, "password": concat!("fixture", "-sign-words")}),
            false,
            at(now),
        )
        .await
        .unwrap()
    }
    async fn json_of(response: axum::response::Response) -> Value {
        serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), 65_536)
                .await
                .unwrap(),
        )
        .unwrap()
    }
    async fn second(
        f: &Fixture,
        attempts: &LoginAttempts,
        body: Value,
        now: u64,
    ) -> Result<axum::response::Response, crate::api::Error> {
        crate::second_factor::second_step(
            &f.repo(),
            &host(),
            attempts,
            &axum::http::HeaderMap::new(),
            &body,
            false,
            at(now),
        )
        .await
    }

    #[tokio::test]
    async fn a_second_factor_turns_the_password_into_a_step_token_and_no_cookie() {
        let f = Fixture::new().await;
        let (id, doc) = person_with_password(&f, "stepowner").await;
        // Without a factor: the cookie as today.
        let plain = sign_in(&f, "stepowner", 1_000).await;
        assert!(plain.headers().get("set-cookie").is_some());
        let codes = enable(&f, &id, &doc, 2_000).await;
        assert_eq!(codes.len(), 10);
        // With a factor: no cookie, a step token.
        let stepped = sign_in(&f, "stepowner", 3_000).await;
        assert!(stepped.headers().get("set-cookie").is_none());
        let body = json_of(stepped).await;
        assert_eq!(body["second_factor"], true);
        let step = body["step"].as_str().unwrap().to_owned();
        let secret = secret_of(&f, &id).await;
        let attempts = LoginAttempts::default();
        // A wrong code is refused; the right one signs in with a cookie.
        assert!(second(
            &f,
            &attempts,
            json!({"step": step, "code": "000000"}),
            3_010
        )
        .await
        .is_err());
        let done = second(
            &f,
            &attempts,
            json!({"step": step, "code": code(&secret, 3_010)}),
            3_010,
        )
        .await
        .unwrap();
        assert!(done.headers().get("set-cookie").is_some());
        // The used step token is dead; the same TOTP step is never accepted twice.
        assert!(second(
            &f,
            &attempts,
            json!({"step": step, "code": code(&secret, 3_010)}),
            3_011
        )
        .await
        .is_err());
        let again = json_of(sign_in(&f, "stepowner", 3_012).await).await["step"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(second(
            &f,
            &attempts,
            json!({"step": again, "code": code(&secret, 3_010)}),
            3_012
        )
        .await
        .is_err());
        // The next step is accepted.
        assert!(second(
            &f,
            &attempts,
            json!({"step": again, "code": code(&secret, 3_040)}),
            3_040
        )
        .await
        .is_ok());
    }

    #[tokio::test]
    async fn step_tokens_die_after_five_tries_or_five_minutes_and_wrong_codes_count() {
        let f = Fixture::new().await;
        let (id, doc) = person_with_password(&f, "triesowner").await;
        enable(&f, &id, &doc, 2_000).await;
        let secret = secret_of(&f, &id).await;
        let attempts = LoginAttempts::default();
        let step = json_of(sign_in(&f, "triesowner", 3_000).await).await["step"]
            .as_str()
            .unwrap()
            .to_owned();
        for _ in 0..5 {
            assert!(second(
                &f,
                &attempts,
                json!({"step": step, "code": "000000"}),
                3_001
            )
            .await
            .is_err());
        }
        // Five wrong codes: blocked like five wrong passwords, and the token is dead.
        assert!(matches!(
            attempts
                .login_gate(
                    &crate::LoginProtection::default(),
                    std::net::Ipv4Addr::new(203, 0, 113, 9).into(),
                    "triesowner",
                    3_002
                )
                .await,
            crate::LoginGate::Blocked { .. }
        ));
        assert!(second(
            &f,
            &LoginAttempts::default(),
            json!({"step": step, "code": code(&secret, 3_002)}),
            3_002
        )
        .await
        .is_err());
        // After 5 minutes a fresh token is refused even with the right code.
        let late = json_of(sign_in(&f, "triesowner", 4_000).await).await["step"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(second(
            &f,
            &LoginAttempts::default(),
            json!({"step": late, "code": code(&secret, 4_300)}),
            4_300
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn a_recovery_code_works_once() {
        let f = Fixture::new().await;
        let (id, doc) = person_with_password(&f, "recoveryowner").await;
        let codes = enable(&f, &id, &doc, 2_000).await;
        let attempts = LoginAttempts::default();
        let step = json_of(sign_in(&f, "recoveryowner", 3_000).await).await["step"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(second(
            &f,
            &attempts,
            json!({"step": step, "recovery_code": codes[0].to_lowercase()}),
            3_001
        )
        .await
        .is_ok());
        let step = json_of(sign_in(&f, "recoveryowner", 3_002).await).await["step"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(second(
            &f,
            &attempts,
            json!({"step": step, "recovery_code": codes[0]}),
            3_003
        )
        .await
        .is_err());
        assert!(second(
            &f,
            &attempts,
            json!({"step": step, "recovery_code": codes[1]}),
            3_004
        )
        .await
        .is_ok());
        let summary = f.repo().second_factor_summary(&id).await.unwrap();
        assert_eq!(
            summary,
            json!({"totp": true, "recovery_codes_left": 8, "passkeys": 0})
        );
    }

    #[tokio::test]
    async fn sign_in_method_changes_need_a_fresh_proof_and_end_other_sign_ins() {
        let f = Fixture::new().await;
        let (id, doc) = person_with_password(&f, "reauthowner").await;
        let h = host();
        let attempts = LoginAttempts::default();
        // No proof yet: setup refused.
        assert!(crate::second_factor::totp_setup(&f.repo(), &h, &doc, 1_000)
            .await
            .is_err());
        // A wrong password does not count as a proof.
        assert!(crate::second_factor::reauth(
            &f.repo(),
            &h,
            &attempts,
            &doc,
            &json!({"password":"wrong-words"}),
            1_000
        )
        .await
        .is_err());
        let before = f.repo().account_by_id(&id).await.unwrap().unwrap()["generation"].clone();
        let epoch = f.repo().auth_epoch(&id).await.unwrap().unwrap();
        enable(&f, &id, &doc, 1_000).await;
        // Enabling gave a new generation (every other sign-in ends) and raised auth_epoch.
        let after = f.repo().account_by_id(&id).await.unwrap().unwrap();
        assert_ne!(after["generation"], before);
        assert!(f.repo().auth_epoch(&id).await.unwrap().unwrap() > epoch);
        // Eleven minutes later the proof is stale: turning it off is refused.
        let off = crate::second_factor::totp_disable(
            &f.repo(),
            &h,
            &doc,
            &axum::http::HeaderMap::new(),
            false,
            1_000 + 660,
        )
        .await;
        assert!(off.is_err());
        // With a fresh proof (password and a code), allowed.
        let secret = secret_of(&f, &id).await;
        let _ = crate::second_factor::reauth(
            &f.repo(),
            &h,
            &attempts,
            &doc,
            &json!({"password": concat!("fixture", "-sign-words"), "code": code(&secret, 1_700)}),
            1_700,
        )
        .await
        .unwrap();
        // The password alone is not enough once a factor is on.
        let other = json!({"_user_id": id, "_credential": "person", "_role": "user", "_auth_key": "auth:other"});
        assert!(crate::second_factor::reauth(
            &f.repo(),
            &h,
            &attempts,
            &other,
            &json!({"password": concat!("fixture", "-sign-words")}),
            1_710
        )
        .await
        .is_err());
        assert!(crate::second_factor::totp_disable(
            &f.repo(),
            &h,
            &doc,
            &axum::http::HeaderMap::new(),
            false,
            1_720
        )
        .await
        .is_ok());
        assert_eq!(
            f.repo().second_factor_summary(&id).await.unwrap()["totp"],
            false
        );
        // No route returns a secret: the summary holds only flags and counts.
        assert!(!f
            .repo()
            .second_factor_summary(&id)
            .await
            .unwrap()
            .to_string()
            .contains("secret"));
    }

    #[tokio::test]
    async fn only_people_use_the_factor_routes_and_administrators_alone_remove_them() {
        let f = Fixture::new().await;
        let (id, doc) = person_with_password(&f, "factoradmin").await;
        enable(&f, &id, &doc, 1_000).await;
        let h = host();
        for (credential, role) in [
            ("person", "guest"),
            ("test_persona", "user"),
            ("widget", "user"),
            ("agent_browser", "user"),
        ] {
            let other = json!({"_user_id": id, "_credential": credential, "_role": role, "_auth_key": "auth:x"});
            assert!(
                crate::second_factor::summary(&f.repo(), &other)
                    .await
                    .is_err(),
                "{credential}"
            );
            assert!(
                crate::second_factor::totp_setup(&f.repo(), &h, &other, 1_001)
                    .await
                    .is_err()
            );
        }
        let identity = json!({"_user_id": "admin"});
        assert!(
            crate::second_factor::admin_remove(&f.repo(), &h, &identity, &id)
                .await
                .is_err()
        );
        assert_eq!(
            f.repo().second_factor_summary(&id).await.unwrap()["totp"],
            true
        );
        h.admin.store(true, Ordering::SeqCst);
        let _ = crate::second_factor::admin_remove(&f.repo(), &h, &identity, &id)
            .await
            .unwrap();
        assert_eq!(
            f.repo().second_factor_summary(&id).await.unwrap()["totp"],
            false
        );
        // Without a factor the password signs in with a cookie again.
        assert!(sign_in(&f, "factoradmin", 2_000)
            .await
            .headers()
            .get("set-cookie")
            .is_some());
    }

    /// The sealed `account_factors` value of `id`, as the server holds it.
    async fn factors_of(f: &Fixture, id: &str) -> Value {
        let sealed: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM account_factors WHERE user_id=?")
                .bind(id)
                .fetch_one(&f.pool)
                .await
                .unwrap();
        f.codec.unseal(&sealed).unwrap()
    }

    async fn enable_with(
        f: &Fixture,
        doc: &Value,
        code: &str,
        now: u64,
    ) -> Result<axum::response::Response, crate::api::Error> {
        crate::second_factor::totp_enable(
            &f.repo(),
            &host(),
            doc,
            &axum::http::HeaderMap::new(),
            &json!({"code": code}),
            false,
            now,
        )
        .await
    }

    /// A step token taken while the account was usable, answered with the right code after
    /// one field of the account changed: refused (`second_step` re-reads the account).
    async fn step_after_change(name: &str, field: &str, changed: Value) {
        let f = Fixture::new().await;
        let (id, doc) = person_with_password(&f, name).await;
        enable(&f, &id, &doc, 2_000).await;
        let secret = secret_of(&f, &id).await;
        let original = f.repo().account_by_id(&id).await.unwrap().unwrap();
        let step = json_of(sign_in(&f, name, 3_000).await).await["step"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut record = original.clone();
        record[field] = changed;
        f.save(&id, &record).await;
        let refused = second(
            &f,
            &LoginAttempts::default(),
            json!({"step": step, "code": code(&secret, 3_000)}),
            3_000,
        )
        .await;
        assert!(
            matches!(
                refused,
                Err(crate::api::Error::Public(
                    axum::http::StatusCode::UNAUTHORIZED,
                    _
                ))
            ),
            "{field} changed after the password: the step must be refused"
        );
        // Control: the same account unchanged, a new step and the next code sign in.
        f.save(&id, &original).await;
        let step = json_of(sign_in(&f, name, 3_100).await).await["step"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(second(
            &f,
            &LoginAttempts::default(),
            json!({"step": step, "code": code(&secret, 3_100)}),
            3_100
        )
        .await
        .is_ok());
    }

    #[tokio::test]
    async fn refusal_step_after_the_account_is_suspended() {
        step_after_change("stepsuspended", "status", json!("suspended")).await;
    }

    #[tokio::test]
    async fn refusal_step_after_the_approval_is_withdrawn() {
        step_after_change("stepunapproved", "is_approved", json!(false)).await;
    }

    #[tokio::test]
    async fn refusal_step_after_the_generation_changed() {
        step_after_change("stepgeneration", "generation", json!("a-later-generation")).await;
    }

    #[tokio::test]
    async fn refusal_second_setup_while_on_changes_nothing() {
        let f = Fixture::new().await;
        let (id, doc) = person_with_password(&f, "setuptwice").await;
        enable(&f, &id, &doc, 1_000).await;
        let secret = secret_of(&f, &id).await;
        let h = host();
        // A fresh proof (password and code), so only the "already on" rule can refuse.
        let _ = crate::second_factor::reauth(
            &f.repo(),
            &h,
            &LoginAttempts::default(),
            &doc,
            &json!({"password": concat!("fixture", "-sign-words"), "code": code(&secret, 1_100)}),
            1_100,
        )
        .await
        .unwrap();
        // Read after the proof: its code moved the authenticator's last accepted step.
        let before = factors_of(&f, &id).await;
        let again = crate::second_factor::totp_setup(&f.repo(), &h, &doc, 1_110).await;
        assert!(matches!(
            again,
            Err(crate::api::Error::Public(
                axum::http::StatusCode::CONFLICT,
                _
            ))
        ));
        // Nothing pending, the enabled secret and recovery codes untouched.
        let after = factors_of(&f, &id).await;
        assert!(after["pending"].is_null());
        assert_eq!(after, before);
    }

    #[tokio::test]
    async fn refusal_enable_with_an_expired_pending_secret() {
        let f = Fixture::new().await;
        let (id, doc) = person_with_password(&f, "enablelate").await;
        let h = host();
        let _ = crate::second_factor::reauth(
            &f.repo(),
            &h,
            &LoginAttempts::default(),
            &doc,
            &json!({"password": concat!("fixture", "-sign-words")}),
            1_000,
        )
        .await
        .unwrap();
        let _ = crate::second_factor::totp_setup(&f.repo(), &h, &doc, 1_000)
            .await
            .unwrap();
        let secret = secret_of(&f, &id).await;
        // The pending secret lives 10 minutes; one second later its right code is refused.
        let late = enable_with(&f, &doc, &code(&secret, 1_601), 1_601).await;
        assert!(matches!(
            late,
            Err(crate::api::Error::Public(
                axum::http::StatusCode::FORBIDDEN,
                _
            ))
        ));
        assert_eq!(
            f.repo().second_factor_summary(&id).await.unwrap()["totp"],
            false
        );
        assert!(!crate::account_rows::has_second_factor(&f.pool, &id)
            .await
            .unwrap());
        // Control: the same pending secret inside its 10 minutes (the refused try wrote
        // nothing): the right code turns it on.
        let live = enable_with(&f, &doc, &code(&secret, 1_590), 1_590).await;
        assert!(live.is_ok());
    }

    #[tokio::test]
    async fn refusal_enable_with_a_wrong_code() {
        let f = Fixture::new().await;
        let (id, doc) = person_with_password(&f, "enablewrong").await;
        let h = host();
        let _ = crate::second_factor::reauth(
            &f.repo(),
            &h,
            &LoginAttempts::default(),
            &doc,
            &json!({"password": concat!("fixture", "-sign-words")}),
            1_000,
        )
        .await
        .unwrap();
        let _ = crate::second_factor::totp_setup(&f.repo(), &h, &doc, 1_000)
            .await
            .unwrap();
        let secret = secret_of(&f, &id).await;
        let right = code(&secret, 1_010);
        // A code that is not the current one (nor one step either side).
        let wrong = (0..1_000_000)
            .map(|n| format!("{n:06}"))
            .find(|candidate| {
                (-2..=2).all(|offset| *candidate != code(&secret, 1_010 + offset * 30))
            })
            .unwrap();
        let refused = enable_with(&f, &doc, &wrong, 1_010).await;
        assert!(matches!(
            refused,
            Err(crate::api::Error::Public(
                axum::http::StatusCode::FORBIDDEN,
                _
            ))
        ));
        assert_eq!(
            f.repo().second_factor_summary(&id).await.unwrap()["totp"],
            false
        );
        assert!(!crate::account_rows::has_second_factor(&f.pool, &id)
            .await
            .unwrap());
        // Control: the right code still turns it on.
        assert!(enable_with(&f, &doc, &right, 1_010).await.is_ok());
    }
}

#[test]
fn hmac_sha256_matches_rfc_4231_test_case_one() {
    let actual = hmac_sha256(&[0x0b; 20], b"Hi There")
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        actual,
        "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
    );
}
/// Signing in is a proof for ten minutes, for that person and that sign-in only; a sign-in the
/// app made by itself is none.
#[tokio::test]
async fn a_sign_in_shows_who_it_is_for_ten_minutes() {
    let f = Fixture::new().await;
    let r = f.repo();
    let id = f.active("fresh").await;
    let other = f.active("someone").await;
    let session = r.fixture_session(&id, 100, "browser").await.unwrap();
    let key = session_key(&session.token).unwrap();
    assert!(!r.confirmed_recently(&id, &key, 101).await.unwrap());

    let mut record = r.sign_in_record(&key).await.unwrap().unwrap();
    record["authenticated_at"] = json!(100);
    store_document(&f, &key, &record).await;
    for (user, now, expected) in [
        (&id, 100, true),
        (&id, 699, true),
        (&id, 700, false),
        (&id, 99, false),
        (&other, 101, false),
    ] {
        let found = r.confirmed_recently(user, &key, now).await.unwrap();
        assert_eq!(found, expected, "at {now}");
    }
    assert!(!r.confirmed_recently(&id, "auth:other", 101).await.unwrap());
}
/// A sign-in record's sealed bytes and its document.
async fn sign_in_record(repo: &Repository<'_, &Codec>, key: &str) -> (Vec<u8>, Value) {
    let blob: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
        .bind(key)
        .fetch_one(repo.accounts)
        .await
        .unwrap();
    let doc = repo.unseal(&blob).unwrap();
    (blob, doc)
}
#[tokio::test]
async fn a_guest_sign_in_rolls_forward_once_a_day_of_it_is_used() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let guest = repo
        .create_guest_account(crate::InitialAccess {
            role: "guest",
            tier_id: "anonymous",
            profile_is_admin: false,
        })
        .await
        .unwrap();
    let account = repo
        .account_by_id(guest["user_id"].as_str().unwrap())
        .await
        .unwrap()
        .unwrap();
    let identity = crate::identity(&account).unwrap();
    let length = 30 * 86_400;
    let session = repo
        .issue_record(
            &identity,
            account["generation"].as_str().unwrap(),
            100,
            "Guest browser",
            length,
            json!({"rolling": length}),
        )
        .await
        .unwrap();
    let key = crate::sessions::auth_key(&session.token);
    let (blob, doc) = sign_in_record(&repo, &key).await;
    // Within a day of being issued nothing is written.
    assert_eq!(
        repo.extend_rolling_session(&key, &blob, &doc, 100 + 3_600)
            .await
            .unwrap(),
        None
    );
    // Two days later the end moves to now plus the length, and the cookie gets the length.
    let later = 100 + 2 * 86_400;
    assert_eq!(
        repo.extend_rolling_session(&key, &blob, &doc, later)
            .await
            .unwrap(),
        Some(length)
    );
    let (renewed_blob, renewed) = sign_in_record(&repo, &key).await;
    assert_eq!(renewed["expires"], later + length);
    // A record that changed since it was read (the stale bytes) is never overwritten.
    assert_eq!(
        repo.extend_rolling_session(&key, &blob, &doc, later + 5 * 86_400)
            .await
            .unwrap(),
        None
    );
    assert_eq!(sign_in_record(&repo, &key).await.0, renewed_blob);
    // An ordinary sign-in (no `rolling`) never moves.
    let user = f.active("fixed-sign-in").await;
    let fixed = repo.fixture_session(&user, 100, "browser").await.unwrap();
    let fixed_key = crate::sessions::auth_key(&fixed.token);
    let (blob, doc) = sign_in_record(&repo, &fixed_key).await;
    assert_eq!(
        repo.extend_rolling_session(&fixed_key, &blob, &doc, later)
            .await
            .unwrap(),
        None
    );
}
#[tokio::test]
async fn only_plain_guests_can_be_deleted_and_upgraded_or_test_accounts_never() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let access = || crate::InitialAccess {
        role: "guest",
        tier_id: "anonymous",
        profile_is_admin: false,
    };
    let guest = repo.create_guest_account(access()).await.unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let tester = repo.create_test_guest_account(access()).await.unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let upgraded = repo.create_guest_account(access()).await.unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let generation = repo.account_by_id(&upgraded).await.unwrap().unwrap()["generation"]
        .as_str()
        .unwrap()
        .to_owned();
    repo.upgrade_guest(
        &upgraded,
        &generation,
        "upgraded-member",
        &"h".repeat(40),
        "Member",
        fixture_user_access(),
    )
    .await
    .unwrap();
    let member = f.active("registered-member").await;
    // A new guest records when it was created; the others are not guests to this pass.
    assert!(repo.guest_created_at(&guest, 5).await.unwrap().is_some());
    for other in [&tester, &upgraded, &member, &"admin".to_owned()] {
        assert_eq!(repo.guest_created_at(other, 5).await.unwrap(), None);
        assert_eq!(
            repo.delete_guest(other, &json!({})).await.unwrap(),
            crate::GuestDeletion::NotGuest
        );
        if other != "admin" {
            assert!(repo.account_exists(other).await.unwrap());
        }
    }
    assert_eq!(
        repo.delete_guest(&guest, &json!({"chats":0}))
            .await
            .unwrap(),
        crate::GuestDeletion::Deleted
    );
    assert!(!repo.account_exists(&guest).await.unwrap());
    let profiles: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM user_profiles WHERE user_id=?")
        .bind(&guest)
        .fetch_one(repo.accounts)
        .await
        .unwrap();
    assert_eq!(profiles, 0);
    assert_eq!(
        repo.delete_guest(&guest, &json!({})).await.unwrap(),
        crate::GuestDeletion::NotGuest
    );
}

/// The password and hash now pass through wiping holders inside `hash_password` and
/// `verify_password`; the answers are unchanged (right password accepted, wrong one and a
/// malformed hash refused).
#[tokio::test]
async fn password_checks_decide_the_same_through_wiping_holders() {
    let hash = hash_password("fixture-admin-password".into())
        .await
        .unwrap();
    assert!(
        verify_password(hash.clone(), "fixture-admin-password".into())
            .await
            .unwrap()
    );
    assert!(!verify_password(hash, "fixture-other-password".into())
        .await
        .unwrap());
    assert!(
        !verify_password("not-a-hash".into(), "fixture-admin-password".into())
            .await
            .unwrap()
    );
}

/// The start-up read keeps the hash of a valid token, nothing for an empty one, and the same
/// refusal for an invalid one (each case through its own holder, as `main` sets it once).
#[test]
fn the_start_up_token_read_keeps_only_the_hash() {
    use webagent_platform::secret::SecretBytes;
    assert_eq!(start_message_api_token_hash().unwrap(), None);
    let token = "t".repeat(40);
    take_message_api_token(Some(SecretBytes::new(token.clone().into_bytes())));
    let hash = start_message_api_token_hash().unwrap();
    assert_eq!(hash, message_api_token_hash(&token).unwrap());
    let header = format!("Bearer {token}");
    assert!(message_api_authorized(hash.as_ref(), Some(&header)));
    assert!(!message_api_authorized(hash.as_ref(), Some("Bearer wrong")));
    // Set once: a later call changes nothing.
    take_message_api_token(None);
    assert_eq!(start_message_api_token_hash().unwrap(), hash);
}

#[tokio::test]
async fn the_users_page_refuses_an_administrators_own_new_username_and_warns_others() {
    let f = Fixture::new().await;
    let r = f.repo();
    let admin = f.active("pageadmin").await;
    let member = f.active("pagemember").await;
    let host = ApiHost {
        admin: std::sync::atomic::AtomicBool::new(true),
        gate: webagent_gate::Gate::new(),
        notices: std::sync::Mutex::default(),
    };
    let identity = json!({"_user_id": admin});
    let change = |username: &str| crate::api::ProfileChange {
        username: username.to_owned(),
        display_name: "Shown".to_owned(),
    };
    // One's own username: refused here, pointing to Manage account.
    let refused =
        crate::api::change_profile(&r, &host, &identity, &admin, change("renamedadmin")).await;
    assert!(matches!(
        refused,
        Err(crate::api::Error::Public(status, ref message))
            if status == 403 && message == crate::api::OWN_USERNAME_ON_ACCOUNT_PAGE
    ));
    // One's own display name still changes.
    crate::api::change_profile(&r, &host, &identity, &admin, change("pageadmin"))
        .await
        .unwrap_or_else(|_| panic!("display name"));
    // Another person's username changes, and that person gets an entry.
    crate::api::change_profile(&r, &host, &identity, &member, change("pagemember2"))
        .await
        .unwrap_or_else(|_| panic!("rename"));
    assert_eq!(
        host.notices.lock().unwrap().as_slice(),
        [(
            member.clone(),
            crate::sign_in_changes::Change::UsernameChanged
                .notice()
                .to_owned()
        )]
    );
}

/// An index row as Access writes it, with both end times.
fn fixture_tier_row(user_id: &str) -> TierRow {
    TierRow {
        user_id: user_id.to_owned(),
        tier_id: "pro".to_owned(),
        admin_tier: "free".to_owned(),
        grant_until: Some(200),
        paid_tier: Some("pro".to_owned()),
        paid_until: Some(300),
        since: Some(100),
    }
}

/// How many `tier_changed` audit rows there are.
async fn tier_audits(f: &Fixture) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM events WHERE kind='tier_changed'")
        .fetch_one(&f.pool)
        .await
        .unwrap()
}

/// Stores a sealed document the way any part of the app could.
async fn store_document(f: &Fixture, key: &str, value: &Value) {
    sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
        .bind(key)
        .bind(f.codec.seal(value).unwrap())
        .execute(&f.pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_tier_index_writes_reads_and_removes_in_the_callers_transaction() {
    let f = Fixture::new().await;
    let r = f.repo();
    // Nothing creates the table before the first tier change; the Plan panel reads that as no plan.
    assert!(r.tier_row("member").await.is_err());
    let row = fixture_tier_row("member");
    let mut tx = r.begin().await.unwrap();
    r.index_tier_in(&mut tx, "member", Some(&row))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(r.tier_row("member").await.unwrap(), Some(row.clone()));
    assert_eq!(r.accounts_above_free().await.unwrap(), [row.clone()]);
    // A second write replaces the row; without a time of change it keeps the stored one.
    let changed = TierRow {
        grant_until: None,
        ..row
    };
    let mut tx = r.begin().await.unwrap();
    let timeless = TierRow {
        since: None,
        ..changed.clone()
    };
    r.index_tier_in(&mut tx, "member", Some(&timeless))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(r.accounts_above_free().await.unwrap(), [changed.clone()]);
    // A dropped transaction neither adds nor removes.
    let mut tx = r.begin_immediate().await.unwrap();
    r.index_tier_in(&mut tx, "member", None).await.unwrap();
    r.index_tier_in(&mut tx, "other", Some(&fixture_tier_row("other")))
        .await
        .unwrap();
    drop(tx);
    assert_eq!(r.accounts_above_free().await.unwrap(), [changed]);
    let mut tx = r.begin().await.unwrap();
    r.index_tier_in(&mut tx, "member", None).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(r.tier_row("member").await.unwrap(), None);
    assert!(r.accounts_above_free().await.unwrap().is_empty());
}

#[tokio::test]
async fn an_older_tier_index_gets_its_new_columns_and_keeps_its_rows() {
    let f = Fixture::new().await;
    sqlx::raw_sql("DROP TABLE IF EXISTS account_tiers;
        CREATE TABLE account_tiers(user_id TEXT PRIMARY KEY,tier_id TEXT NOT NULL,admin_tier TEXT NOT NULL,grant_until INTEGER,paid_until INTEGER) WITHOUT ROWID;
        INSERT INTO account_tiers VALUES('member','pro','free',200,300);")
        .execute(&f.pool)
        .await
        .unwrap();
    // The second run finds nothing left to add.
    for _ in 0..2 {
        crate::ensure_tier_tables(&f.pool, 0, false).await.unwrap();
    }
    let expected = TierRow {
        paid_tier: None,
        since: None,
        ..fixture_tier_row("member")
    };
    assert_eq!(
        f.repo().tier_row("member").await.unwrap(),
        Some(expected.clone())
    );
    // The previous release names its columns, so it can still write after a return to it.
    sqlx::query("INSERT INTO account_tiers(user_id,tier_id,admin_tier,grant_until,paid_until) VALUES('member','max','free',NULL,300) ON CONFLICT(user_id) DO UPDATE SET tier_id=excluded.tier_id,admin_tier=excluded.admin_tier,grant_until=excluded.grant_until,paid_until=excluded.paid_until")
        .execute(&f.pool)
        .await
        .unwrap();
    let written = f.repo().tier_row("member").await.unwrap().unwrap();
    assert_eq!(
        (written.tier_id.as_str(), written.grant_until),
        ("max", None)
    );
}

/// Notes one change of `member` to `tier` at `since`, in a transaction of its own.
async fn note_change(f: &Fixture, tier: &str, since: u64, commit: bool) {
    let r = f.repo();
    let mut tx = r.begin().await.unwrap();
    let change = TierChange {
        tier: tier.to_owned(),
        source: "grant",
        grant_until: Some(since + 10),
        paid_until: None,
        since,
    };
    r.note_tier_changes_in(&mut tx, "member", &[change])
        .await
        .unwrap();
    if commit {
        tx.commit().await.unwrap();
    }
}

#[tokio::test]
async fn tier_changes_are_numbered_always_and_kept_only_for_billing() {
    let f = Fixture::new().await;
    crate::ensure_tier_tables(&f.pool, 0, false).await.unwrap();
    note_change(&f, "pro", 1_000, true).await;
    note_change(&f, "max", 1_001, false).await;
    assert_eq!(crate::newest_tier_change(&f.pool).await.unwrap(), 1);
    assert_eq!(crate::waiting_tier_changes(&f.pool).await.unwrap(), 0);
    crate::keep_tier_changes(&f.pool, 1_002).await.unwrap();
    for (tier, since) in [("max", 1_003), ("free", 1_004)] {
        note_change(&f, tier, since, true).await;
    }
    // A row and its number are read together; one rolled back leaves neither.
    note_change(&f, "pro", 1_005, false).await;
    assert_eq!(f.repo().tier_rows_and_change().await.unwrap().1, 3);
    assert_eq!(crate::waiting_tier_changes(&f.pool).await.unwrap(), 2);
    let first = crate::next_tier_change(&f.pool).await.unwrap().unwrap();
    assert_eq!(
        first,
        crate::WaitingChange {
            change: 2,
            user_id: "member".to_owned(),
            tier: "max".to_owned(),
            source: "grant".to_owned(),
            grant_until: Some(1_013),
            paid_until: None,
            since: 1_003,
        }
    );
    crate::forget_tier_change(&f.pool, 2).await.unwrap();
    // The next greeting after 400 days drops what waited longer, and only that.
    let kept = 400 * 86_400;
    for (now, left) in [(1_004 + kept, 1), (1_005 + kept, 0)] {
        crate::keep_tier_changes(&f.pool, now).await.unwrap();
        assert_eq!(crate::waiting_tier_changes(&f.pool).await.unwrap(), left);
    }
    assert_eq!(crate::newest_tier_change(&f.pool).await.unwrap(), 3);
}

#[tokio::test]
async fn the_change_counter_goes_on_from_an_earlier_release() {
    let f = Fixture::new().await;
    // An earlier release's table with a change that still waits.
    sqlx::raw_sql(
        "CREATE TABLE tier_changes(change INTEGER PRIMARY KEY, user_id TEXT NOT NULL,
            tier TEXT NOT NULL, source TEXT NOT NULL, grant_until INTEGER, paid_until INTEGER,
            since INTEGER NOT NULL);
        INSERT INTO tier_changes VALUES(7,'member','pro','grant',NULL,NULL,1000);",
    )
    .execute(&f.pool)
    .await
    .unwrap();
    crate::ensure_tier_tables(&f.pool, 7, true).await.unwrap();
    note_change(&f, "max", 1_001, true).await;
    // A later start brings the old number again, and one after a time on the earlier release a
    // higher one. The counter never falls, and keeping is not switched off.
    for (given, newest) in [(7, 8), (0, 8), (12, 12)] {
        crate::ensure_tier_tables(&f.pool, given, false)
            .await
            .unwrap();
        assert_eq!(crate::newest_tier_change(&f.pool).await.unwrap(), newest);
    }
    note_change(&f, "free", 1_002, true).await;
    let numbers: Vec<i64> = sqlx::query_scalar("SELECT change FROM tier_changes ORDER BY change")
        .fetch_all(&f.pool)
        .await
        .unwrap();
    assert_eq!(numbers, [7, 8, 13]);
}

#[tokio::test]
async fn an_account_transaction_commits_whole_or_not_at_all() {
    let f = Fixture::new().await;
    let id = f.active("member").await;
    let r = f.repo();
    // The table exists before the first attempt, so only the rows tell the two outcomes apart.
    assert!(r.accounts_above_free().await.unwrap().is_empty());
    let before = r.account_by_id(&id).await.unwrap().unwrap();
    for commit in [false, true] {
        let mut tx = r.begin().await.unwrap();
        let locked = r.lock_account_in(&mut tx, &id).await.unwrap().unwrap();
        assert_eq!(locked["user_id"], id.as_str());
        assert_eq!(locked["access_revision"], 1);
        assert!(locked.get("password_hash").is_none());
        assert!(r
            .lock_account_in(&mut tx, "nobody")
            .await
            .unwrap()
            .is_none());
        r.apply_access_in(
            &mut tx,
            &id,
            test_access(AccountStatus::Active, "user", "pro"),
        )
        .await
        .unwrap();
        r.index_tier_in(&mut tx, &id, Some(&fixture_tier_row(&id)))
            .await
            .unwrap();
        r.audit_in(&mut tx, "tier_changed", &json!({"tier_id":"pro"}))
            .await
            .unwrap();
        if commit {
            tx.commit().await.unwrap();
            let after = r.account_by_id(&id).await.unwrap().unwrap();
            assert_eq!(after["tier_id"], "pro");
            assert_eq!(after["access_revision"], 2);
            assert_eq!(r.tier_row(&id).await.unwrap(), Some(fixture_tier_row(&id)));
            assert_eq!(tier_audits(&f).await, 1);
        } else {
            drop(tx);
            assert_eq!(r.account_by_id(&id).await.unwrap().unwrap(), before);
            assert_eq!(r.tier_row(&id).await.unwrap(), None);
            assert_eq!(tier_audits(&f).await, 0);
        }
    }
}

#[tokio::test]
async fn sign_in_record_and_exists_answer_only_for_sign_in_keys() {
    let f = Fixture::new().await;
    let id = f.active("member").await;
    let r = f.repo();
    let session = r.fixture_session(&id, 100, "browser").await.unwrap();
    let key = session_key(&session.token).unwrap();
    let record = r.sign_in_record(&key).await.unwrap().unwrap();
    assert_eq!(record["user_id"], id.as_str());
    assert!(r.sign_in_exists(&key).await.unwrap());
    // An ended sign-in is still returned: the caller compares its end.
    let mut ended = record;
    ended["expires"] = json!(1);
    store_document(&f, &key, &ended).await;
    assert_eq!(r.sign_in_record(&key).await.unwrap(), Some(ended));
    assert!(r.sign_in_exists(&key).await.unwrap());
    r.logout(&session.token).await.unwrap();
    assert_eq!(r.sign_in_record(&key).await.unwrap(), None);
    assert!(!r.sign_in_exists(&key).await.unwrap());
    // Other documents stay out of reach, even when the row exists.
    for other in ["embed:credential:x", "admin", ""] {
        store_document(&f, other, &json!({"expires":1})).await;
        assert_eq!(r.sign_in_record(other).await.unwrap(), None);
        assert!(!r.sign_in_exists(other).await.unwrap());
    }
}

#[tokio::test]
async fn guest_ids_leave_out_people_test_accounts_and_the_administrator() {
    let f = Fixture::new().await;
    let r = f.repo();
    let guest = r.fixture_guest().await.unwrap();
    let upgraded = r.fixture_guest().await.unwrap();
    r.upgrade_guest(
        upgraded["user_id"].as_str().unwrap(),
        upgraded["generation"].as_str().unwrap(),
        "upgraded",
        &"x".repeat(40),
        "Visitor",
        fixture_user_access(),
    )
    .await
    .unwrap();
    let test_guest = r
        .create_test_guest_account(InitialAccess {
            role: "guest",
            tier_id: "anonymous",
            profile_is_admin: false,
        })
        .await
        .unwrap();
    assert_eq!(test_guest["is_test_account"], true);
    f.active("member").await;
    // The administrator's username may equal its id, so the id itself is left out.
    let mut tx = r.begin().await.unwrap();
    r.fixture_admin_in(
        &mut tx,
        "admin",
        "fixture-password-hash-placeholder",
        "generation",
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        r.guest_ids().await.unwrap(),
        [guest["user_id"].as_str().unwrap()]
    );
}

#[tokio::test]
async fn the_account_list_version_moves_when_an_account_is_added() {
    let f = Fixture::new().await;
    let r = f.repo();
    let empty = r.account_list_version().await.unwrap();
    assert_eq!(empty, (0, 0));
    let id = f.active("member").await;
    let one = r.account_list_version().await.unwrap();
    assert_ne!(one, empty);
    // A change to an existing account does not move it.
    r.update_user_profile(&id, "renamed", "Member")
        .await
        .unwrap();
    assert_eq!(r.account_list_version().await.unwrap(), one);
    r.fixture_guest().await.unwrap();
    assert_ne!(r.account_list_version().await.unwrap(), one);
}

#[tokio::test]
async fn the_bootstrap_credential_without_a_generation_is_removed_and_a_real_one_kept() {
    let f = Fixture::new().await;
    let r = f.repo();
    // No document: nothing to do.
    r.retire_bootstrap_credential().await.unwrap();
    let temporary = json!({"username":"operator","password_hash":"fixture-hash"});
    store_document(&f, "admin", &temporary).await;
    assert!(r.legacy_admin_exists().await.unwrap());
    r.retire_bootstrap_credential().await.unwrap();
    assert!(!r.legacy_admin_exists().await.unwrap());
    r.retire_bootstrap_credential().await.unwrap();
    let real = json!({"username":"operator","password_hash":"fixture-hash","generation":"kept"});
    store_document(&f, "admin", &real).await;
    r.retire_bootstrap_credential().await.unwrap();
    assert!(r.legacy_admin_exists().await.unwrap());
}
