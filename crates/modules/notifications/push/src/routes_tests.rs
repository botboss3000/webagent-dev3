// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

//! Every rule of the routes, run with set settings, a set public address, set mail settings
//! and a fake push service: who may use them (each refusal on its own, so removing one rule
//! fails a test), what turning on keeps and tells, every answer of opening, and that a
//! concurrent writer does not fail a turn-on or an opening.
use super::*;
use base64::Engine as _;
use sqlx::SqlitePool;
use std::time::Duration;
use webagent_access::{Principal, Role};
use webagent_accounts::AccountStatus;
use webagent_accounts_host::AccountsStore;

const ORIGIN: &str = "https://app.example";

/// The push service, faked: answers `status`, keeps the text it was sent, and can delete a
/// sign-in record while a message is on its way (a revoke during the send).
struct Fake {
    status: Mutex<u16>,
    sent: Mutex<Vec<Value>>,
    revoke: Mutex<Option<(SqlitePool, String)>>,
}

impl Fake {
    fn answer(&self, status: u16) {
        *self.status.lock().unwrap() = status;
    }
    fn sent(&self) -> Vec<Value> {
        self.sent.lock().unwrap().clone()
    }
}

impl Sender for Fake {
    fn post(
        &self,
        _to: &Subscription,
        _device: &str,
        _key: &ServerKey,
        _subject: &str,
        message: &Message<'_>,
        _now: u64,
    ) -> impl std::future::Future<Output = anyhow::Result<u16>> + Send {
        self.sent
            .lock()
            .unwrap()
            .push(crate::send::payload(message));
        let revoke = self.revoke.lock().unwrap().take();
        let status = *self.status.lock().unwrap();
        async move {
            if let Some((pool, key)) = revoke {
                sqlx::query("DELETE FROM docs WHERE key=?")
                    .bind(key)
                    .execute(&pool)
                    .await?;
            }
            Ok::<u16, anyhow::Error>(status)
        }
    }
}

struct World {
    _root: tempfile::TempDir,
    store: StorageStore,
    attempts: LoginAttempts,
    fake: Fake,
}

async fn world() -> World {
    let root = tempfile::tempdir().unwrap();
    let core = webagent_host_core::test_support::store_core(root.path(), "alice").await;
    core.accounts_repository().initialize().await.unwrap();
    let store = StorageStore { core };
    store.ensure_default_agent_directory().await.unwrap();
    world_of(root, store)
}

fn world_of(root: tempfile::TempDir, store: StorageStore) -> World {
    World {
        _root: root,
        store,
        attempts: LoginAttempts::default(),
        fake: Fake {
            status: Mutex::new(201),
            sent: Mutex::new(Vec::new()),
            revoke: Mutex::new(None),
        },
    }
}

/// Mail set up as an administrator would, from the shipped file.
fn mail_settings() -> mail::Settings {
    let mut value: Value = serde_json::from_slice(include_bytes!(
        "../../../../../config/notifications/mail.json"
    ))
    .unwrap();
    value["smtp"]["host"] = json!("smtp.example.com");
    value["smtp"]["username"] = json!("sender");
    value["smtp"]["from_address"] = json!("noreply@example.com");
    value["app_url"] = json!(ORIGIN);
    // The live file's limits may be changed on the server; tests use fixed ones.
    value["limits"] = json!({"per_minute": 30, "per_day": 500, "per_address_per_hour": 3,
        "per_address_per_day": 6, "verification_per_account_per_hour": 3,
        "verification_per_account_per_day": 10});
    mail::Settings::parse(&serde_json::to_vec(&value).unwrap()).unwrap()
}

impl World {
    fn core(&self) -> &StoreCore {
        &self.store.core
    }

    fn push(&self, audience: Audience) -> Push<'_, Fake> {
        Push {
            store: &self.store,
            attempts: &self.attempts,
            settings: Settings {
                audience,
                finished_after_seconds: 60,
            },
            origin: Some(ORIGIN.into()),
            mail: Some(mail_settings()),
            sender: &self.fake,
        }
    }

    /// The sign-in record of `who`, as the sign-in layer found it.
    async fn signed_in(&self, who: &Identity) {
        sqlx::query("INSERT OR IGNORE INTO docs(key,value) VALUES(?,x'00')")
            .bind(&who.credential_key)
            .execute(&self.core().accounts_pool)
            .await
            .unwrap();
    }

    /// An account for `user` whose address was verified.
    async fn verified(&self, user: &str, address: &str) {
        let record = json!({"user_id": user, "username": user, "email": address,
            "email_verified_at": 1});
        sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES(?,?,?)")
            .bind(user)
            .bind(user)
            .bind(self.core().seal_account(&record).unwrap())
            .execute(&self.core().accounts_pool)
            .await
            .unwrap();
    }

    async fn key(&self) -> ServerKey {
        keys::current(&self.core().app_pool, self.core())
            .await
            .unwrap()
    }

    async fn device(&self, id: &str) -> Option<Device> {
        store::get(&mut self.core().app_pool.acquire().await.unwrap(), id)
            .await
            .unwrap()
    }

    async fn devices(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM push_device")
            .fetch_one(&self.core().app_pool)
            .await
            .unwrap()
    }

    async fn mails(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM mail_outbox WHERE kind='push_device_added'")
            .fetch_one(&self.core().app_pool)
            .await
            .unwrap()
    }

    /// The Notifications page entries about devices, waiting up to two seconds for `at_least`
    /// (they are written by their own task).
    async fn entries(&self, at_least: usize) -> Vec<String> {
        for _ in 0..40 {
            let listed = self.store.notices().await.unwrap();
            let entries: Vec<String> = listed["notices"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|notice| notice["kind"] == "device")
                .map(|notice| notice["message"].as_str().unwrap().to_owned())
                .collect();
            if entries.len() >= at_least {
                return entries;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Vec::new()
    }
}

fn someone(user: &str, role: Role, kind: CredentialKind, test_account: bool) -> Identity {
    Identity {
        principal: Principal {
            user_id: user.into(),
            status: AccountStatus::Active,
            role,
            tier_id: "free".into(),
            access_revision: 1,
            test_account,
        },
        username: user.into(),
        generation: "g1".into(),
        auth_epoch: Some(1),
        kind,
        credential_key: format!("auth:{user}:{}", kind.name()),
        credential_record: Vec::new(),
        agent_id: None,
    }
}

fn member(user: &str) -> Identity {
    someone(user, Role::User, CredentialKind::Person, false)
}

fn administrator(user: &str) -> Identity {
    someone(user, Role::Administrator, CredentialKind::Person, false)
}

/// A real browser key: a fresh P-256 public key.
fn browser_key() -> Vec<u8> {
    use ring::agreement::{EphemeralPrivateKey, ECDH_P256};
    EphemeralPrivateKey::generate(&ECDH_P256, &SystemRandom::new())
        .unwrap()
        .compute_public_key()
        .unwrap()
        .as_ref()
        .to_vec()
}

/// The subscription of browser `n`.
fn browser(n: u32) -> Value {
    json!({
        "endpoint": format!("https://fcm.googleapis.com/fcm/send/browser-{n}"),
        "keys": {
            "p256dh": URL_SAFE_NO_PAD.encode(browser_key()),
            "auth": URL_SAFE_NO_PAD.encode([9u8; 16]),
        },
    })
}

fn doc() -> Value {
    json!({"expires": 4_000_000_000_i64})
}

fn headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        "user-agent",
        "Mozilla/5.0 (Linux; Android 14) Chrome/131.0 Mobile Safari/537.36"
            .parse()
            .unwrap(),
    );
    headers
}

type Answer = Result<Value, (StatusCode, String)>;

fn answer(result: Api) -> Answer {
    result
        .map(|Json(value)| value)
        .map_err(|ApiError(status, text)| (status, text))
}

fn refusal(status: StatusCode, text: &str) -> Answer {
    Err((status, text.into()))
}

async fn turn_on_as(w: &World, push: &Push<'_, Fake>, who: &Identity, browser: &Value) -> Answer {
    let body = json!({"subscription": browser, "key_id": w.key().await.id()});
    answer(turn_on_in(push, Some(who), &doc(), &headers(), &body).await)
}

async fn open_as(push: &Push<'_, Fake>, who: &Identity, body: Value) -> Answer {
    answer(opened_in(push, Some(who), &doc(), &headers(), &body).await)
}

/// Turn on and return the device id and the proof value.
async fn turned_on(
    w: &World,
    push: &Push<'_, Fake>,
    who: &Identity,
    browser: &Value,
) -> (String, String) {
    let on = turn_on_as(w, push, who, browser).await.unwrap();
    assert_eq!(on["state"], "on");
    (
        on["id"].as_str().unwrap().to_owned(),
        on["proof"].as_str().unwrap().to_owned(),
    )
}

fn switches_off() -> Value {
    json!({"switches": {"needs_you": false, "stopped": false, "resumed": false, "finished": false,
        "scheduled": false, "model_problem": false, "messages": false}})
}

#[tokio::test]
async fn every_route_needs_a_persons_own_sign_in() {
    let w = world().await;
    let push = w.push(Audience::Everyone);
    let alice = member("alice");
    w.signed_in(&alice).await;
    let (id, proof) = turned_on(&w, &push, &alice, &browser(1)).await;
    // Each refused on its own: everything else about them would be let in.
    let guest = someone("guest", Role::Guest, CredentialKind::Person, false);
    let test_account = someone("tester", Role::User, CredentialKind::Person, true);
    let persona = someone("alice", Role::User, CredentialKind::TestPersona, false);
    let widget = someone("alice", Role::User, CredentialKind::Widget, false);
    let agent = someone("alice", Role::User, CredentialKind::AgentBrowser, false);
    let bearer = someone("alice", Role::User, CredentialKind::MessagingBearer, false);
    let nameless = member("");
    let refused_ones = [
        &guest,
        &test_account,
        &persona,
        &widget,
        &agent,
        &bearer,
        &nameless,
    ];
    let not_yours = refusal(StatusCode::FORBIDDEN, NOT_YOURS);
    for (n, who) in (10..).zip(refused_ones) {
        w.signed_in(who).await;
        let what = format!("{:?} {}", who.kind, who.user_id());
        // A guest learns only that an account would get notifications (every member does).
        let status = if who.principal.role == Role::Guest {
            Ok(json!({"available": false, "account": true}))
        } else {
            not_yours.clone()
        };
        assert_eq!(answer(status_in(&push, Some(who)).await), status, "{what}");
        assert_eq!(
            turn_on_as(&w, &push, who, &browser(n)).await,
            not_yours,
            "{what}"
        );
        let body = json!({"id": id, "subscription": browser(1), "key_id": w.key().await.id(),
            "proof": proof});
        assert_eq!(open_as(&push, who, body).await, not_yours, "{what}");
        let change = change_in(&push, Some(who), &id, &switches_off()).await;
        assert_eq!(answer(change), not_yours, "{what}");
        let test = change_in(&push, Some(who), &id, &json!({"test": true})).await;
        assert_eq!(answer(test), not_yours, "{what}");
        let remove = remove_in(w.core(), Some(who), &id).await;
        assert_eq!(answer(remove), not_yours, "{what}");
    }
    // Without a sign-in.
    let no_sign_in = refusal(StatusCode::UNAUTHORIZED, SIGN_IN);
    assert_eq!(answer(status_in(&push, None).await), no_sign_in);
    let body = json!({"subscription": browser(30), "key_id": w.key().await.id()});
    let on = turn_on_in(&push, None, &doc(), &headers(), &body).await;
    assert_eq!(answer(on), no_sign_in);
    let open = opened_in(&push, None, &doc(), &headers(), &body).await;
    assert_eq!(answer(open), no_sign_in);
    assert_eq!(
        answer(change_in(&push, None, &id, &switches_off()).await),
        no_sign_in
    );
    assert_eq!(answer(remove_in(w.core(), None, &id).await), no_sign_in);
    // Nothing of Alice's changed, and nobody else got a device.
    let kept = w.device(&id).await.unwrap();
    assert!(kept.on && kept.switches.needs_you);
    assert_eq!(w.devices().await, 1);
    assert_eq!(w.fake.sent().len(), 1);
}

/// Outside the audience, whoever is staff of any agent turns on devices for requests for staff.
#[tokio::test]
async fn staff_of_an_agent_may_turn_on_outside_the_audience() {
    let team = crate::staff_requests::tests::fixture::team().await;
    let w = world_of(team.root, team.store);
    let admins = w.push(Audience::Administrators);
    let not_available = refusal(StatusCode::FORBIDDEN, NOT_AVAILABLE);
    for (n, user) in [(1, "olga"), (2, "oscar")] {
        let who = member(user);
        w.signed_in(&who).await;
        turned_on(&w, &admins, &who, &browser(n)).await;
        let listed = answer(status_in(&admins, Some(&who)).await).unwrap();
        assert_eq!(
            (&listed["available"], &listed["staff_only"]),
            (&json!(true), &json!(true))
        );
        // Off is off for them too.
        let off = w.push(Audience::Off);
        assert_eq!(turn_on_as(&w, &off, &who, &browser(n)).await, not_available);
    }
    // A member, a removed and a suspended Operator.
    for user in ["vera", "rene", "susan"] {
        let who = member(user);
        w.signed_in(&who).await;
        assert_eq!(
            turn_on_as(&w, &admins, &who, &browser(3)).await,
            not_available,
            "{user}"
        );
    }
}

#[tokio::test]
async fn the_audience_and_the_public_address_decide_who_may_turn_on() {
    let w = world().await;
    let (alice, root) = (member("alice"), administrator("root"));
    w.signed_in(&alice).await;
    w.signed_in(&root).await;
    let not_available = refusal(StatusCode::FORBIDDEN, NOT_AVAILABLE);
    let unavailable = Ok(json!({"available": false}));
    // Off: nobody, administrators included.
    let off = w.push(Audience::Off);
    for who in [&alice, &root] {
        assert_eq!(answer(status_in(&off, Some(who)).await), unavailable);
        assert_eq!(turn_on_as(&w, &off, who, &browser(1)).await, not_available);
        let body = json!({"id": null, "subscription": browser(1), "key_id": "k"});
        assert_eq!(open_as(&off, who, body).await, not_available);
        let change = change_in(&off, Some(who), "any", &switches_off()).await;
        assert_eq!(answer(change), not_available);
    }
    // Administrators: an administrator, not a member.
    let admins = w.push(Audience::Administrators);
    assert_eq!(answer(status_in(&admins, Some(&alice)).await), unavailable);
    assert_eq!(
        turn_on_as(&w, &admins, &alice, &browser(2)).await,
        not_available
    );
    turned_on(&w, &admins, &root, &browser(3)).await;
    let listed = answer(status_in(&admins, Some(&root)).await).unwrap();
    assert_eq!(listed["available"], true);
    assert_eq!(listed["staff_only"], false);
    // Everyone: a member too.
    let everyone = w.push(Audience::Everyone);
    turned_on(&w, &everyone, &alice, &browser(4)).await;
    // Without a public https address nothing is available, whatever the audience.
    let mut nowhere = w.push(Audience::Everyone);
    nowhere.origin = None;
    assert_eq!(answer(status_in(&nowhere, Some(&root)).await), unavailable);
    assert_eq!(
        turn_on_as(&w, &nowhere, &root, &browser(5)).await,
        not_available
    );
    assert_eq!(w.devices().await, 2);
}

#[tokio::test]
async fn turning_on_keeps_the_device_tells_the_person_and_hands_out_a_proof() {
    let w = world().await;
    let push = w.push(Audience::Everyone);
    let alice = member("alice");
    w.signed_in(&alice).await;
    w.verified("alice", "alice@example.com").await;
    let (id, proof) = turned_on(&w, &push, &alice, &browser(1)).await;
    assert_eq!(proof.len(), 43);
    let device = w.device(&id).await.unwrap();
    assert!(device.on && device.sent_at.is_some());
    assert_eq!(device.user_id, "alice");
    assert_eq!(device.proof, proof_digest(&proof));
    // The first notification is about the device and opens the app.
    let sent = w.fake.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0]["notification"]["title"],
        webagent_configuration::brand::name()
    );
    assert_eq!(
        sent[0]["notification"]["navigate"],
        "https://app.example/app?from=push"
    );
    // The person is told: one mail, queued with the device, and one entry.
    assert_eq!(w.mails().await, 1);
    let entries = w.entries(1).await;
    assert_eq!(
        entries,
        ["Notifications were turned on for Chrome on Android."]
    );
    // The same browser again: the same device, a new proof, nothing more to tell.
    let again = turn_on_as(&w, &push, &alice, &browser(1)).await.unwrap();
    assert_eq!(again["id"], id.as_str());
    assert_ne!(again["proof"], proof.as_str());
    assert_eq!(w.mails().await, 1);
    // Removed, then turned on again: told again, as a new device.
    assert_eq!(
        answer(remove_in(w.core(), Some(&alice), &id).await),
        Ok(json!({"removed": true}))
    );
    turned_on(&w, &push, &alice, &browser(1)).await;
    assert_eq!(w.mails().await, 2);
    assert_eq!(w.entries(2).await.len(), 2);
    // The list shows the device without its address, keys or proof.
    let listed = answer(status_in(&push, Some(&alice)).await).unwrap();
    let devices = listed["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0]["id"], id.as_str());
    let shown = devices[0].to_string();
    assert!(!shown.contains("browser-1") && !shown.contains("proof"));
}

#[tokio::test]
async fn a_refused_first_notification_keeps_nothing() {
    let w = world().await;
    let push = w.push(Audience::Everyone);
    let alice = member("alice");
    w.signed_in(&alice).await;
    w.verified("alice", "alice@example.com").await;
    let gone = refusal(StatusCode::CONFLICT, SUBSCRIPTION_GONE);
    let not_delivered = refusal(StatusCode::FAILED_DEPENDENCY, NOT_DELIVERED);
    for (n, status, expected) in [
        (1, 410, &gone),
        (2, 404, &gone),
        (3, 403, &not_delivered),
        (4, 429, &not_delivered),
        (5, 500, &not_delivered),
    ] {
        w.fake.answer(status);
        assert_eq!(
            &turn_on_as(&w, &push, &alice, &browser(n)).await,
            expected,
            "{status}"
        );
    }
    assert_eq!((w.devices().await, w.mails().await), (0, 0));
    assert!(w.entries(1).await.is_empty());
}

#[tokio::test]
async fn a_revoke_while_the_first_notification_is_on_its_way_keeps_nothing() {
    let w = world().await;
    let push = w.push(Audience::Everyone);
    let alice = member("alice");
    w.signed_in(&alice).await;
    w.verified("alice", "alice@example.com").await;
    *w.fake.revoke.lock().unwrap() =
        Some((w.core().accounts_pool.clone(), alice.credential_key.clone()));
    assert_eq!(
        turn_on_as(&w, &push, &alice, &browser(1)).await,
        refusal(StatusCode::UNAUTHORIZED, SIGN_IN)
    );
    assert_eq!((w.devices().await, w.mails().await), (0, 0));
}

thread_local! {
    /// The sign-in that ends between the two looks for it (each test has a thread of its own).
    static ENDS: std::cell::RefCell<Option<(SqlitePool, String)>> =
        const { std::cell::RefCell::new(None) };
}

/// Called right before the second look, when the device is written.
pub(super) async fn between_the_looks() {
    let Some((accounts, key)) = ENDS.with(|ends| ends.borrow_mut().take()) else {
        return;
    };
    sqlx::query("DELETE FROM docs WHERE key=?")
        .bind(key)
        .execute(&accounts)
        .await
        .unwrap();
}

/// Ends the sign-in of `who` after the next device is written, so the look before the write
/// still found it and only the look after it can tell.
fn revoke_during(w: &World, who: &Identity) {
    let sign_in = (w.core().accounts_pool.clone(), who.credential_key.clone());
    ENDS.with(|ends| *ends.borrow_mut() = Some(sign_in));
}

async fn sign_in_gone(w: &World, who: &Identity) {
    sqlx::query("DELETE FROM docs WHERE key=?")
        .bind(&who.credential_key)
        .execute(&w.core().accounts_pool)
        .await
        .unwrap();
}

async fn end_reasons(w: &World) -> Vec<(String, Option<String>)> {
    sqlx::query_as("SELECT status,end_reason FROM push_device")
        .fetch_all(&w.core().app_pool)
        .await
        .unwrap()
}

fn revoked() -> Vec<(String, Option<String>)> {
    vec![("ended".into(), Some("revoked".into()))]
}

#[tokio::test]
async fn a_revoke_during_the_turn_on_or_the_opening_ends_the_device() {
    for write in ["INSERT", "UPDATE"] {
        let w = world().await;
        let push = w.push(Audience::Everyone);
        let alice = member("alice");
        w.signed_in(&alice).await;
        let answered = if write == "INSERT" {
            revoke_during(&w, &alice);
            turn_on_as(&w, &push, &alice, &browser(1)).await
        } else {
            let here = browser(1);
            let (id, proof) = turned_on(&w, &push, &alice, &here).await;
            revoke_during(&w, &alice);
            let key = w.key().await;
            let body = json!({"id": id, "subscription": here, "key_id": key.id(), "proof": proof});
            open_as(&push, &alice, body).await
        };
        assert_eq!(
            answered,
            refusal(StatusCode::UNAUTHORIZED, SIGN_IN),
            "{write}"
        );
        assert_eq!(end_reasons(&w).await, revoked(), "{write}");
    }
}

#[tokio::test]
async fn a_test_notification_needs_the_sign_in_of_its_device() {
    let w = world().await;
    let push = w.push(Audience::Everyone);
    let alice = member("alice");
    w.signed_in(&alice).await;
    let (id, _) = turned_on(&w, &push, &alice, &browser(1)).await;
    sign_in_gone(&w, &alice).await;
    let test = change_in(&push, Some(&alice), &id, &json!({"test": true})).await;
    assert_eq!(answer(test), refusal(StatusCode::CONFLICT, DEVICE_OFF));
    assert_eq!(end_reasons(&w).await, revoked());
    assert_eq!(w.fake.sent().len(), 1, "only the first notification");
}

/// The queued last call of a device not opened for 28 days, with and without its sign-in.
#[tokio::test]
async fn a_last_call_needs_the_sign_in_of_its_device() {
    use webagent_notifications::push::jobs;
    let w = world().await;
    let push = w.push(Audience::Everyone);
    let alice = member("alice");
    w.signed_in(&alice).await;
    turned_on(&w, &push, &alice, &browser(1)).await;
    let at = stamp(now());
    sqlx::query("UPDATE push_device SET opened_at=?")
        .bind(at - 28 * 86_400)
        .execute(&w.core().app_pool)
        .await
        .unwrap();
    let done = crate::sender::clean_up_now(&w.store, at).await.unwrap();
    assert_eq!(done.last_calls, 1);
    let queued = jobs::take(&w.core().app_pool, "google", at + 60).await;
    let job = queued.unwrap().unwrap();
    assert_eq!(job.kind, jobs::LAST_CALL);
    assert_eq!(crate::sender::device_job(&w.store, &job, at).await, "send");
    sign_in_gone(&w, &alice).await;
    assert_eq!(
        crate::sender::device_job(&w.store, &job, at).await,
        "signed_out"
    );
    assert_eq!(end_reasons(&w).await, revoked());
}

/// A sign-in that cannot be read is not a missing one: the clean-up leaves its device.
#[tokio::test]
async fn the_clean_up_ends_no_device_when_sign_ins_cannot_be_read() {
    let w = world().await;
    let push = w.push(Audience::Everyone);
    let alice = member("alice");
    w.signed_in(&alice).await;
    let (id, _) = turned_on(&w, &push, &alice, &browser(1)).await;
    let at = stamp(now());
    for (statement, on) in [
        ("ALTER TABLE docs RENAME TO docs_away", true),
        ("ALTER TABLE docs_away RENAME TO docs", true),
        ("DELETE FROM docs", false),
    ] {
        sqlx::query("UPDATE push_device SET auth_expires=?")
            .bind(at + 1_000)
            .execute(&w.core().app_pool)
            .await
            .unwrap();
        sqlx::query(statement)
            .execute(&w.core().accounts_pool)
            .await
            .unwrap();
        crate::sender::clean_up_now(&w.store, at).await.unwrap();
        assert_eq!(w.device(&id).await.unwrap().on, on, "{statement}");
    }
}

#[tokio::test]
async fn opening_answers_on_resubscribe_stopped_or_other() {
    let w = world().await;
    let push = w.push(Audience::Everyone);
    let (alice, bob) = (member("alice"), member("bob"));
    w.signed_in(&alice).await;
    w.signed_in(&bob).await;
    let here = browser(1);
    let (id, proof) = turned_on(&w, &push, &alice, &here).await;
    let key = w.key().await;
    let open = |body: Value| open_as(&push, &alice, body);
    // The browser it was turned on in: on, nothing new handed out.
    let body = json!({"id": id, "subscription": here, "key_id": key.id(), "proof": proof});
    assert_eq!(
        open(body).await,
        Ok(json!({"state": "on", "id": id, "open": [], "closed": [], "newest": null}))
    );
    // The same address without the proof (the browser's storage was cleared): a new proof.
    let body = json!({"id": id, "subscription": here, "key_id": key.id()});
    let renewed = open(body).await.unwrap();
    assert_eq!(
        (&renewed["state"], &renewed["id"]),
        (&json!("on"), &json!(id))
    );
    let renewed = renewed["proof"].as_str().unwrap().to_owned();
    assert_ne!(renewed, proof);
    // A new address: stopped without a fitting proof, moved with it.
    let moved = browser(2);
    for stale in [json!(proof), json!(null), json!("x".repeat(65))] {
        let body = json!({"id": id, "subscription": moved, "key_id": key.id(), "proof": stale});
        assert_eq!(open(body).await, Ok(json!({"state": "stopped"})));
    }
    assert_eq!(
        w.device(&id).await.unwrap().address_digest,
        address::digest(here["endpoint"].as_str().unwrap())
    );
    let body = json!({"id": id, "subscription": moved, "key_id": key.id(), "proof": renewed});
    assert_eq!(
        open(body).await,
        Ok(json!({"state": "on", "id": id, "open": [], "closed": [], "newest": null}))
    );
    // Subscribed with an older key: resubscribe, with the current key.
    let body = json!({"id": id, "subscription": moved, "key_id": "older", "proof": renewed});
    assert_eq!(
        open(body).await,
        Ok(json!({"state": "resubscribe", "id": id, "key": key.public(), "key_id": key.id()}))
    );
    // No subscription any more: stopped, and the device ends as gone.
    let body = json!({"id": id, "subscription": null, "key_id": key.id(), "proof": renewed});
    assert_eq!(open(body).await, Ok(json!({"state": "stopped"})));
    assert_eq!(
        w.device(&id).await.unwrap().end_reason.as_deref(),
        Some("gone")
    );
    // Another person opens the app in a browser where Alice's device is on: it ends.
    let shared = browser(3);
    let (second, _) = turned_on(&w, &push, &alice, &shared).await;
    let body = json!({"id": null, "subscription": shared, "key_id": key.id()});
    assert_eq!(
        open_as(&push, &bob, body).await,
        Ok(json!({"state": "other"}))
    );
    assert_eq!(
        w.device(&second).await.unwrap().end_reason.as_deref(),
        Some("other_person")
    );
    // The sign-in record is gone: refused, nothing written.
    sqlx::query("DELETE FROM docs WHERE key=?")
        .bind(&alice.credential_key)
        .execute(&w.core().accounts_pool)
        .await
        .unwrap();
    let body = json!({"id": second, "subscription": shared, "key_id": key.id()});
    assert_eq!(open(body).await, refusal(StatusCode::UNAUTHORIZED, SIGN_IN));
    assert!(!w.device(&second).await.unwrap().on);
}

#[tokio::test]
async fn another_persons_device_cannot_be_changed_tested_removed_or_ended_by_id() {
    let w = world().await;
    let push = w.push(Audience::Everyone);
    let (alice, bob) = (member("alice"), member("bob"));
    w.signed_in(&alice).await;
    w.signed_in(&bob).await;
    let (id, proof) = turned_on(&w, &push, &alice, &browser(1)).await;
    let no_device = refusal(StatusCode::NOT_FOUND, NO_DEVICE);
    let change = change_in(&push, Some(&bob), &id, &switches_off()).await;
    assert_eq!(answer(change), no_device);
    let test = change_in(&push, Some(&bob), &id, &json!({"test": true})).await;
    assert_eq!(answer(test), no_device);
    assert_eq!(
        answer(remove_in(w.core(), Some(&bob), &id).await),
        no_device
    );
    // Bob knows the id and the proof, but sends his own subscription, or none.
    let key = w.key().await;
    for subscription in [browser(9), json!(null)] {
        let body =
            json!({"id": id, "subscription": subscription, "key_id": key.id(), "proof": proof});
        assert_eq!(
            open_as(&push, &bob, body).await,
            Ok(json!({"state": "stopped"}))
        );
    }
    let kept = w.device(&id).await.unwrap();
    assert!(kept.on && kept.switches.needs_you);
    assert_eq!(w.fake.sent().len(), 1);
    // Its owner can.
    let change = change_in(&push, Some(&alice), &id, &switches_off()).await;
    assert_eq!(answer(change), Ok(json!({"changed": true})));
    let changed = w.device(&id).await.unwrap();
    assert!(!changed.switches.needs_you && !changed.switches.messages);
}

#[tokio::test]
async fn turning_on_and_tests_are_limited_per_person_per_hour() {
    let w = world().await;
    let push = w.push(Audience::Everyone);
    let alice = member("alice");
    w.signed_in(&alice).await;
    let too_often = refusal(StatusCode::TOO_MANY_REQUESTS, TOO_OFTEN);
    let (id, _) = turned_on(&w, &push, &alice, &browser(0)).await;
    let test_body = json!({"test": true});
    for _ in 0..PER_HOUR {
        let test = change_in(&push, Some(&alice), &id, &test_body).await;
        assert_eq!(answer(test), Ok(json!({"sent": true})));
    }
    let test = change_in(&push, Some(&alice), &id, &test_body).await;
    assert_eq!(answer(test), too_often);
    // Turn-ons count on their own; the first one above was one of them.
    for n in 1..PER_HOUR {
        let (other, _) = turned_on(&w, &push, &alice, &browser(n)).await;
        answer(remove_in(w.core(), Some(&alice), &other).await).unwrap();
    }
    assert_eq!(turn_on_as(&w, &push, &alice, &browser(99)).await, too_often);
}

#[tokio::test]
async fn a_test_notification_says_why_it_did_not_arrive() {
    let w = world().await;
    let push = w.push(Audience::Everyone);
    let alice = member("alice");
    w.signed_in(&alice).await;
    let (id, _) = turned_on(&w, &push, &alice, &browser(1)).await;
    let test_body = json!({"test": true});
    let test = || change_in(&push, Some(&alice), &id, &test_body);
    assert_eq!(answer(test().await), Ok(json!({"sent": true})));
    w.fake.answer(500);
    assert_eq!(
        answer(test().await),
        refusal(StatusCode::FAILED_DEPENDENCY, NOT_DELIVERED)
    );
    assert_eq!(
        w.device(&id).await.unwrap().last_result.as_deref(),
        Some("failed")
    );
    w.fake.answer(410);
    assert_eq!(
        answer(test().await),
        refusal(StatusCode::CONFLICT, SUBSCRIPTION_GONE)
    );
    assert_eq!(
        w.device(&id).await.unwrap().end_reason.as_deref(),
        Some("gone")
    );
    // The account's sign-in settings changed since the device was opened: it stops.
    w.fake.answer(201);
    let (other, _) = turned_on(&w, &push, &alice, &browser(2)).await;
    let mut changed = member("alice");
    changed.generation = "g2".into();
    let test = change_in(&push, Some(&changed), &other, &test_body).await;
    assert_eq!(answer(test), refusal(StatusCode::CONFLICT, ACCOUNT_CHANGED));
    assert_eq!(
        w.device(&other).await.unwrap().end_reason.as_deref(),
        Some("account_changed")
    );
}

#[tokio::test]
async fn a_new_key_refuses_old_subscriptions_until_the_app_is_opened() {
    let w = world().await;
    let push = w.push(Audience::Everyone);
    let (alice, root) = (member("alice"), administrator("root"));
    w.signed_in(&alice).await;
    let here = browser(1);
    let (id, proof) = turned_on(&w, &push, &alice, &here).await;
    let old = w.key().await;
    let only_administrators = refusal(StatusCode::FORBIDDEN, "Administrators only");
    assert_eq!(
        answer(new_key_in(w.core(), None).await),
        only_administrators
    );
    assert_eq!(
        answer(new_key_in(w.core(), Some(&alice)).await),
        only_administrators
    );
    let made = answer(new_key_in(w.core(), Some(&root)).await).unwrap();
    let new = w.key().await;
    assert_eq!(made["key_id"], new.id());
    assert_ne!(new.id(), old.id());
    let body = json!({"subscription": browser(2), "key_id": old.id()});
    let on = turn_on_in(&push, Some(&alice), &doc(), &headers(), &body).await;
    assert_eq!(answer(on), refusal(StatusCode::CONFLICT, NEW_KEY));
    let test = change_in(&push, Some(&alice), &id, &json!({"test": true})).await;
    assert_eq!(answer(test).unwrap_err().0, StatusCode::CONFLICT);
    let body = json!({"id": id, "subscription": here, "key_id": old.id(), "proof": proof});
    assert_eq!(
        open_as(&push, &alice, body).await,
        Ok(json!({"state": "resubscribe", "id": id, "key": new.public(), "key_id": new.id()}))
    );
}

#[tokio::test]
async fn outside_the_audience_opening_still_ends_another_persons_device() {
    let w = world().await;
    let admins = w.push(Audience::Administrators);
    let (alice, root) = (member("alice"), administrator("root"));
    w.signed_in(&alice).await;
    w.signed_in(&root).await;
    let shared = browser(1);
    let (id, _) = turned_on(&w, &admins, &root, &shared).await;
    let key = w.key().await;
    let body = json!({"id": null, "subscription": browser(2), "key_id": key.id()});
    assert_eq!(
        open_as(&admins, &alice, body).await,
        refusal(StatusCode::FORBIDDEN, NOT_AVAILABLE)
    );
    assert!(w.device(&id).await.unwrap().on);
    let body = json!({"id": null, "subscription": shared, "key_id": key.id()});
    assert_eq!(
        open_as(&admins, &alice, body).await,
        Ok(json!({"state": "other"}))
    );
    assert_eq!(
        w.device(&id).await.unwrap().end_reason.as_deref(),
        Some("other_person")
    );
    // People remove their own devices whatever the audience (the route reads no setting).
    let (mine, _) = turned_on(&w, &admins, &root, &browser(3)).await;
    assert_eq!(
        answer(remove_in(w.core(), Some(&root), &mine).await),
        Ok(json!({"removed": true}))
    );
}

/// Hold the application database's write lock for `hold`, with a write of its own.
async fn hold_write_lock(pool: &SqlitePool, hold: Duration) -> tokio::task::JoinHandle<()> {
    let pool = pool.clone();
    let (taken, ready) = tokio::sync::oneshot::channel();
    let holder = tokio::spawn(async move {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,x'00')")
            .bind(format!("writer:{}", uuid()))
            .execute(&mut *tx)
            .await
            .unwrap();
        taken.send(()).unwrap();
        tokio::time::sleep(hold).await;
        tx.commit().await.unwrap();
    });
    ready.await.unwrap();
    holder
}

#[tokio::test]
async fn turning_on_and_opening_wait_for_another_writer() {
    let w = world().await;
    let push = w.push(Audience::Everyone);
    let alice = member("alice");
    w.signed_in(&alice).await;
    let here = browser(1);
    let (id, proof) = turned_on(&w, &push, &alice, &here).await;
    let key = w.key().await;
    // Another writer holds app.db while the device is read and then written.
    let holder = hold_write_lock(&w.core().app_pool, Duration::from_millis(400)).await;
    let on = turn_on_as(&w, &push, &alice, &browser(2)).await;
    holder.await.unwrap();
    assert_eq!(on.unwrap()["state"], "on");
    let holder = hold_write_lock(&w.core().app_pool, Duration::from_millis(400)).await;
    let body = json!({"id": id, "subscription": here, "key_id": key.id(), "proof": proof});
    let opened = open_as(&push, &alice, body).await;
    holder.await.unwrap();
    assert_eq!(
        opened,
        Ok(json!({"state": "on", "id": id, "open": [], "closed": [], "newest": null}))
    );
}

#[tokio::test]
async fn the_stop_route_needs_only_the_address_and_only_silences() {
    let w = world().await;
    let push = w.push(Audience::Everyone);
    let alice = member("alice");
    w.signed_in(&alice).await;
    let here = browser(1);
    let (id, _) = turned_on(&w, &push, &alice, &here).await;
    let core = w.core();
    let stop = move |body: Value| async move { answer(stop_in(core, &body).await) };
    let unknown = json!({"endpoint": "https://fcm.googleapis.com/fcm/send/unknown"});
    assert_eq!(stop(unknown).await, Ok(json!({"on": false})));
    let invalid = json!({"endpoint": here["endpoint"], "reason": "removed"});
    assert_eq!(stop(invalid).await.unwrap_err().0, StatusCode::BAD_REQUEST);
    let body = json!({"endpoint": here["endpoint"], "reason": "signed_out"});
    assert_eq!(stop(body.clone()).await, Ok(json!({"on": true})));
    assert_eq!(stop(body).await, Ok(json!({"on": false})));
    assert_eq!(
        w.device(&id).await.unwrap().end_reason.as_deref(),
        Some("signed_out")
    );
}
