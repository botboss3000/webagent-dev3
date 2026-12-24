//! Passkeys (R5): registration, sign-in with a passkey alone, the second step after a
//! password, re-authentication and management, against a software authenticator whose ES256
//! and Ed25519 keys are made during the test with `ring`. Every refusal has an allowed twin.
use super::*;
use crate::passkeys;
use crate::webauthn::{base64url, from_base64url};
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, Ed25519KeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
use sha2::{Digest, Sha256};

const SECURE: bool = true;
const ORIGIN: &str = "https://app.example.com";

fn headers() -> axum::http::HeaderMap {
    let mut headers = axum::http::HeaderMap::new();
    headers.insert("host", "app.example.com".parse().unwrap());
    headers.insert("origin", ORIGIN.parse().unwrap());
    headers
}

enum Key {
    Es256(EcdsaKeyPair),
    Ed25519(Ed25519KeyPair),
}

/// What a ceremony answer looks like; each refusal test changes one part.
#[derive(Clone)]
struct Shape {
    kind: &'static str,
    origin: String,
    rp: String,
    flags: u8,
    alter_authenticator: bool,
    alter_client: bool,
    handle: Option<Vec<u8>>,
}

/// A software authenticator holding one credential.
struct Authenticator {
    key: Key,
    id: Vec<u8>,
    count: u32,
    handle: Vec<u8>,
}

fn random(length: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; length];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut bytes);
    bytes
}

fn cbor_bytes(bytes: &[u8]) -> Vec<u8> {
    let length = bytes.len();
    let mut out = match length {
        0..=23 => vec![0x40 | u8::try_from(length).unwrap()],
        24..=255 => vec![0x58, u8::try_from(length).unwrap()],
        _ => vec![
            0x59,
            u8::try_from(length >> 8).unwrap(),
            u8::try_from(length & 0xff).unwrap(),
        ],
    };
    out.extend_from_slice(bytes);
    out
}

impl Authenticator {
    fn es256() -> Self {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
            .unwrap();
        Self::with(Key::Es256(pair))
    }

    fn ed25519() -> Self {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        Self::with(Key::Ed25519(
            Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap(),
        ))
    }

    fn with(key: Key) -> Self {
        Self {
            key,
            id: random(32),
            count: 0,
            handle: Vec::new(),
        }
    }

    /// The COSE_Key of the public key.
    fn cose(&self) -> Vec<u8> {
        match &self.key {
            Key::Es256(pair) => {
                let point = pair.public_key().as_ref();
                let mut out = vec![0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21];
                out.extend(cbor_bytes(&point[1..33]));
                out.push(0x22);
                out.extend(cbor_bytes(&point[33..65]));
                out
            }
            Key::Ed25519(pair) => {
                let mut out = vec![0xa4, 0x01, 0x01, 0x03, 0x27, 0x20, 0x06, 0x21];
                out.extend(cbor_bytes(pair.public_key().as_ref()));
                out
            }
        }
    }

    fn sign(&self, message: &[u8]) -> Vec<u8> {
        match &self.key {
            Key::Es256(pair) => pair
                .sign(&SystemRandom::new(), message)
                .unwrap()
                .as_ref()
                .to_vec(),
            Key::Ed25519(pair) => pair.sign(message).as_ref().to_vec(),
        }
    }

    fn shape(&self, kind: &'static str, flags: u8) -> Shape {
        Shape {
            kind,
            origin: ORIGIN.into(),
            rp: "app.example.com".into(),
            flags,
            alter_authenticator: false,
            alter_client: false,
            handle: Some(self.handle.clone()),
        }
    }

    fn client(shape: &Shape, options: &Value) -> Vec<u8> {
        let mut client = json!({"type": shape.kind, "challenge": options["publicKey"]["challenge"],
            "origin": shape.origin, "crossOrigin": false});
        if shape.alter_client {
            client["extra"] = json!("changed after signing");
        }
        serde_json::to_vec(&client).unwrap()
    }

    fn authenticator_data(shape: &Shape, count: u32, attested: Option<&[u8]>) -> Vec<u8> {
        let mut out = Sha256::digest(shape.rp.as_bytes()).to_vec();
        out.push(shape.flags);
        out.extend(count.to_be_bytes());
        if let Some(attested) = attested {
            out.extend(attested);
        }
        out
    }

    /// A registration answer for creation `options`, the default shape changed by `change`.
    fn create(&mut self, options: &Value, change: impl Fn(&mut Shape)) -> Value {
        self.handle = from_base64url(options["publicKey"]["user"]["id"].as_str().unwrap()).unwrap();
        let mut shape = self.shape("webauthn.create", 0x45);
        change(&mut shape);
        let mut attested = vec![0u8; 16];
        attested.extend(u16::try_from(self.id.len()).unwrap().to_be_bytes());
        attested.extend(&self.id);
        attested.extend(self.cose());
        let data = Self::authenticator_data(&shape, 0, Some(&attested));
        let mut object = vec![
            0xa3, 0x63, b'f', b'm', b't', 0x64, b'n', b'o', b'n', b'e', 0x67, b'a', b't', b't',
            b'S', b't', b'm', b't', 0xa0, 0x68, b'a', b'u', b't', b'h', b'D', b'a', b't', b'a',
        ];
        object.extend(cbor_bytes(&data));
        let client = Self::client(&shape, options);
        json!({"credential": {"id": base64url(&self.id), "rawId": base64url(&self.id),
            "type": "public-key", "response": {"clientDataJSON": base64url(&client),
            "attestationObject": base64url(&object), "transports": ["internal", "hybrid"]}},
            "label": "Laptop"})
    }

    /// An assertion for request `options`, the default shape changed by `change`.
    fn get(&mut self, options: &Value, change: impl Fn(&mut Shape)) -> Value {
        let mut shape = self.shape("webauthn.get", 0x05);
        change(&mut shape);
        self.count += 1;
        let mut data = Self::authenticator_data(&shape, self.count, None);
        let client = Self::client(
            &Shape {
                alter_client: false,
                ..shape.clone()
            },
            options,
        );
        let mut message = data.clone();
        message.extend(Sha256::digest(&client));
        let signature = self.sign(&message);
        if shape.alter_authenticator {
            data[36] ^= 0x40;
        }
        let client = Self::client(&shape, options);
        json!({"id": base64url(&self.id), "rawId": base64url(&self.id), "type": "public-key",
            "response": {"clientDataJSON": base64url(&client),
            "authenticatorData": base64url(&data), "signature": base64url(&signature),
            "userHandle": shape.handle.as_deref().map(base64url)}})
    }
}

fn same(_: &mut Shape) {}

async fn reauth_by_password(f: &Fixture, doc: &Value, now: u64) {
    let _ = crate::second_factor::reauth(
        &f.repo(),
        &host(),
        &LoginAttempts::default(),
        doc,
        &json!({"password": concat!("fixture", "-sign-words")}),
        now,
    )
    .await
    .unwrap();
}

async fn options_to_add(f: &Fixture, doc: &Value, now: u64) -> Result<Value, crate::api::Error> {
    passkeys::register_options(
        &f.repo(),
        &host(),
        &LoginAttempts::default(),
        doc,
        &headers(),
        SECURE,
        now,
    )
    .await
    .map(|json| json.0)
}

async fn finish_add(
    f: &Fixture,
    doc: &Value,
    body: &Value,
    now: u64,
) -> Result<axum::response::Response, crate::api::Error> {
    passkeys::register_finish(&f.repo(), &host(), doc, &headers(), body, SECURE, now).await
}

/// Add `authenticator`'s passkey (the sign-in must hold a fresh proof).
async fn add(f: &Fixture, doc: &Value, authenticator: &mut Authenticator, now: u64) {
    let options = options_to_add(f, doc, now).await.unwrap();
    let body = authenticator.create(&options, same);
    let response = finish_add(f, doc, &body, now).await.unwrap();
    assert!(
        response.headers().get("set-cookie").is_some(),
        "the current sign-in is re-issued"
    );
}

async fn login_options(f: &Fixture, attempts: &LoginAttempts, now: u64) -> Value {
    passkeys::login_options(&f.repo(), &host(), attempts, &headers(), SECURE, at(now))
        .await
        .unwrap()
        .0
}

async fn login_finish(
    f: &Fixture,
    attempts: &LoginAttempts,
    credential: Value,
    now: u64,
) -> Result<axum::response::Response, crate::api::Error> {
    passkeys::login_finish(
        &f.repo(),
        &host(),
        attempts,
        &headers(),
        &json!({"credential": credential}),
        SECURE,
        at(now),
    )
    .await
}

/// A passkey sign-in with the default shape changed by `change`, with its own throttle state.
async fn passkey_login(
    f: &Fixture,
    authenticator: &mut Authenticator,
    now: u64,
    change: impl Fn(&mut Shape),
) -> Result<axum::response::Response, crate::api::Error> {
    let attempts = LoginAttempts::default();
    let options = login_options(f, &attempts, now).await;
    let credential = authenticator.get(&options, change);
    login_finish(f, &attempts, credential, now).await
}

fn refused_login(result: Result<axum::response::Response, crate::api::Error>) -> bool {
    matches!(
        result,
        Err(crate::api::Error::Public(
            axum::http::StatusCode::UNAUTHORIZED,
            _
        ))
    )
}

/// An account with a password, one passkey from `authenticator`, and its sign-in document.
async fn with_passkey(
    f: &Fixture,
    name: &str,
    authenticator: &mut Authenticator,
) -> (String, Value) {
    let (id, doc) = person_with_password(f, name).await;
    reauth_by_password(f, &doc, 1_000).await;
    add(f, &doc, authenticator, 1_010).await;
    (id, doc)
}

#[tokio::test]
async fn es256_and_ed25519_passkeys_register_and_sign_in_alone() {
    let f = Fixture::new().await;
    for (name, mut authenticator) in [
        ("passkeyes", Authenticator::es256()),
        ("passkeyed", Authenticator::ed25519()),
    ] {
        let (id, _) = with_passkey(&f, name, &mut authenticator).await;
        let response = passkey_login(&f, &mut authenticator, 2_000, same)
            .await
            .unwrap();
        assert!(response.headers().get("set-cookie").is_some());
        assert_eq!(json_of(response).await["user"], name);
        assert_eq!(
            f.repo().second_factor_summary(&id).await.unwrap()["passkeys"],
            1
        );
        assert!(crate::account_rows::has_second_factor(&f.pool, &id)
            .await
            .unwrap());
    }
}

#[tokio::test]
async fn sign_in_refuses_every_altered_answer() {
    let f = Fixture::new().await;
    let mut authenticator = Authenticator::es256();
    with_passkey(&f, "alteredowner", &mut authenticator).await;
    let cases: [(&str, fn(&mut Shape)); 8] = [
        ("wrong origin", |s| {
            s.origin = "https://evil.example.com".into()
        }),
        ("plain http origin", |s| {
            s.origin = "http://app.example.com".into()
        }),
        ("wrong relying party", |s| s.rp = "evil.example.com".into()),
        ("create where get is expected", |s| {
            s.kind = "webauthn.create"
        }),
        ("user not present", |s| s.flags = 0x04),
        ("user not verified", |s| s.flags = 0x01),
        ("authenticator data altered", |s| {
            s.alter_authenticator = true
        }),
        ("client data altered", |s| s.alter_client = true),
    ];
    for (now, (case, change)) in (3_000..).step_by(10).zip(cases) {
        assert!(
            refused_login(passkey_login(&f, &mut authenticator, now, change).await),
            "{case}"
        );
    }
    // The unchanged answer is accepted.
    assert!(passkey_login(&f, &mut authenticator, 3_100, same)
        .await
        .is_ok());
    // No user handle on a passkey sign-in alone: refused.
    assert!(refused_login(
        passkey_login(&f, &mut authenticator, 3_110, |s| s.handle = None).await
    ));
}

#[tokio::test]
async fn a_challenge_works_once_and_for_five_minutes() {
    let f = Fixture::new().await;
    let mut authenticator = Authenticator::ed25519();
    with_passkey(&f, "challengeowner", &mut authenticator).await;
    let attempts = LoginAttempts::default();
    let options = login_options(&f, &attempts, 2_000).await;
    let first = authenticator.get(&options, same);
    assert!(login_finish(&f, &attempts, first, 2_001).await.is_ok());
    let again = authenticator.get(&options, same);
    assert!(refused_login(
        login_finish(&f, &attempts, again, 2_002).await
    ));
    let late_options = login_options(&f, &LoginAttempts::default(), 3_000).await;
    let late = authenticator.get(&late_options, same);
    assert!(refused_login(
        login_finish(&f, &LoginAttempts::default(), late, 3_301).await
    ));
    let fresh_options = login_options(&f, &LoginAttempts::default(), 3_400).await;
    let fresh = authenticator.get(&fresh_options, same);
    assert!(
        login_finish(&f, &LoginAttempts::default(), fresh, 3_400 + 299)
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_sign_count_that_goes_back_is_refused_and_marked() {
    let f = Fixture::new().await;
    let mut authenticator = Authenticator::es256();
    let (_, doc) = with_passkey(&f, "countowner", &mut authenticator).await;
    assert!(passkey_login(&f, &mut authenticator, 2_000, same)
        .await
        .is_ok());
    assert!(passkey_login(&f, &mut authenticator, 2_010, same)
        .await
        .is_ok());
    // A copy of the key that never saw the last two sign-ins.
    authenticator.count = 0;
    assert!(refused_login(
        passkey_login(&f, &mut authenticator, 2_020, same).await
    ));
    let listed = passkeys::list(&f.repo(), &doc).await.unwrap().0;
    assert_eq!(listed["passkeys"][0]["possibly_copied"], true);
}

#[tokio::test]
async fn another_accounts_handle_a_removed_passkey_and_unusable_accounts_are_refused() {
    let f = Fixture::new().await;
    let mut mine = Authenticator::es256();
    let (id, doc) = with_passkey(&f, "handleowner", &mut mine).await;
    let mut theirs = Authenticator::ed25519();
    with_passkey(&f, "handleother", &mut theirs).await;
    // My credential presented with the other account's user handle.
    let other_handle = theirs.handle.clone();
    let change = move |s: &mut Shape| s.handle = Some(other_handle.clone());
    assert!(refused_login(
        passkey_login(&f, &mut mine, 2_000, change).await
    ));
    assert!(passkey_login(&f, &mut mine, 2_010, same).await.is_ok());
    // Disabled, suspended and unapproved accounts, and an account turned into a guest.
    let original = f.repo().account_by_id(&id).await.unwrap().unwrap();
    for (now, (field, value)) in (2_100..).step_by(10).zip([
        ("status", json!("disabled")),
        ("status", json!("suspended")),
        ("is_approved", json!(false)),
        ("role", json!("guest")),
        ("is_test_account", json!(true)),
    ]) {
        let mut record = original.clone();
        record[field] = value;
        f.save(&id, &record).await;
        assert!(
            refused_login(passkey_login(&f, &mut mine, now, same).await),
            "{field}"
        );
        f.save(&id, &original).await;
    }
    assert!(passkey_login(&f, &mut mine, 2_200, same).await.is_ok());
    // A removed passkey no longer signs in.
    reauth_by_passkey(&f, &doc, &mut mine, 2_300).await;
    let listed = passkeys::list(&f.repo(), &doc).await.unwrap().0;
    let credential = listed["passkeys"][0]["id"].as_str().unwrap().to_owned();
    passkeys::remove(
        &f.repo(),
        &host(),
        &doc,
        &headers(),
        &credential,
        SECURE,
        2_310,
    )
    .await
    .unwrap();
    assert!(refused_login(
        passkey_login(&f, &mut mine, 2_320, same).await
    ));
    // Without a factor left the password signs in with a cookie again.
    assert!(!crate::account_rows::has_second_factor(&f.pool, &id)
        .await
        .unwrap());
    assert!(sign_in(&f, "handleowner", 2_330)
        .await
        .headers()
        .get("set-cookie")
        .is_some());
}

#[tokio::test]
async fn failed_passkey_sign_ins_count_toward_the_accounts_block() {
    let f = Fixture::new().await;
    let mut authenticator = Authenticator::es256();
    with_passkey(&f, "blockowner", &mut authenticator).await;
    let attempts = LoginAttempts::default();
    for now in 2_000..2_005 {
        let options = login_options(&f, &attempts, now).await;
        let credential = authenticator.get(&options, |s| s.flags = 0x01);
        assert!(refused_login(
            login_finish(&f, &attempts, credential, now).await
        ));
    }
    // Blocked now, even with a correct answer.
    let options = login_options(&f, &attempts, 2_006).await;
    let credential = authenticator.get(&options, same);
    assert!(matches!(
        login_finish(&f, &attempts, credential, 2_006).await,
        Err(crate::api::Error::Public(
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            _
        ))
    ));
}

#[tokio::test]
async fn adding_needs_a_fresh_proof_a_person_and_a_clean_answer() {
    let f = Fixture::new().await;
    let (id, doc) = person_with_password(&f, "addowner").await;
    let mut authenticator = Authenticator::es256();
    // No fresh proof: refused.
    assert!(matches!(
        options_to_add(&f, &doc, 1_000).await,
        Err(crate::api::Error::Public(
            axum::http::StatusCode::FORBIDDEN,
            _
        ))
    ));
    reauth_by_password(&f, &doc, 1_000).await;
    // Guests, test personas, widgets and agent browsers never add one.
    for (credential, role) in [
        ("person", "guest"),
        ("test_persona", "user"),
        ("widget", "user"),
        ("agent_browser", "user"),
    ] {
        let other = json!({"_user_id": id, "_credential": credential, "_role": role,
            "_auth_key": doc["_auth_key"]});
        assert!(
            options_to_add(&f, &other, 1_001).await.is_err(),
            "{credential}"
        );
        assert!(
            passkeys::list(&f.repo(), &other).await.is_err(),
            "{credential}"
        );
        assert!(
            passkeys::reauth_options(
                &f.repo(),
                &host(),
                &LoginAttempts::default(),
                &other,
                &headers(),
                SECURE,
                1_001
            )
            .await
            .is_err(),
            "{credential}"
        );
    }
    // Answers that are wrong in one way are refused, and the refused try used its challenge.
    // (Client data of the wrong type or origin is refused before its challenge is looked up.)
    let cases: [(&str, fn(&mut Shape), bool); 5] = [
        (
            "get where create is expected",
            |s| s.kind = "webauthn.get",
            false,
        ),
        (
            "wrong origin",
            |s| s.origin = "https://evil.example.com".into(),
            false,
        ),
        (
            "wrong relying party",
            |s| s.rp = "evil.example.com".into(),
            true,
        ),
        ("user not verified", |s| s.flags = 0x41, true),
        ("user not present", |s| s.flags = 0x44, true),
    ];
    for (case, change, uses_challenge) in cases {
        let options = options_to_add(&f, &doc, 1_002).await.unwrap();
        let body = authenticator.create(&options, change);
        assert!(finish_add(&f, &doc, &body, 1_003).await.is_err(), "{case}");
        if uses_challenge {
            let clean = authenticator.create(&options, same);
            assert!(
                finish_add(&f, &doc, &clean, 1_004).await.is_err(),
                "{case}: reused"
            );
        }
    }
    assert_eq!(
        f.repo().second_factor_summary(&id).await.unwrap()["passkeys"],
        0
    );
    // Another sign-in's challenge does not fit this one.
    let options = options_to_add(&f, &doc, 1_010).await.unwrap();
    let mut other = doc.clone();
    other["_auth_key"] = json!("auth:another-sign-in");
    reauth_by_password(&f, &other, 1_010).await;
    let body = authenticator.create(&options, same);
    assert!(finish_add(&f, &other, &body, 1_011).await.is_err());
    // A clean answer is stored: new generation, auth_epoch raised, sign-in re-issued.
    let before = f.repo().account_by_id(&id).await.unwrap().unwrap()["generation"].clone();
    let epoch = f.repo().auth_epoch(&id).await.unwrap().unwrap();
    reauth_by_password(&f, &doc, 1_020).await;
    add(&f, &doc, &mut authenticator, 1_021).await;
    let after = f.repo().account_by_id(&id).await.unwrap().unwrap();
    assert_ne!(after["generation"], before);
    assert!(f.repo().auth_epoch(&id).await.unwrap().unwrap() > epoch);
    // The same passkey twice: refused. Eleven minutes after the proof: refused.
    let options = options_to_add(&f, &doc, 1_030).await.unwrap();
    let body = authenticator.create(&options, same);
    assert!(matches!(
        finish_add(&f, &doc, &body, 1_031).await,
        Err(crate::api::Error::Public(
            axum::http::StatusCode::CONFLICT,
            _
        ))
    ));
    assert!(options_to_add(&f, &doc, 1_020 + 660).await.is_err());
    // The list shows names and dates, never a key.
    let listed = passkeys::list(&f.repo(), &doc).await.unwrap().0;
    assert_eq!(listed["passkeys"][0]["label"], "Laptop");
    let text = listed.to_string();
    assert!(!text.contains("\"key\"") && !text.contains("\"x\""));
}

#[tokio::test]
async fn an_account_holds_at_most_ten_passkeys() {
    let f = Fixture::new().await;
    let (_, doc) = person_with_password(&f, "tenowner").await;
    reauth_by_password(&f, &doc, 1_000).await;
    for n in 0..10 {
        add(&f, &doc, &mut Authenticator::ed25519(), 1_001 + n).await;
    }
    assert!(matches!(
        options_to_add(&f, &doc, 1_020).await,
        Err(crate::api::Error::Public(
            axum::http::StatusCode::CONFLICT,
            _
        ))
    ));
}

async fn reauth_by_passkey(f: &Fixture, doc: &Value, authenticator: &mut Authenticator, now: u64) {
    let options = passkeys::reauth_options(
        &f.repo(),
        &host(),
        &LoginAttempts::default(),
        doc,
        &headers(),
        SECURE,
        now,
    )
    .await
    .unwrap()
    .0;
    let assertion = authenticator.get(&options, same);
    let _ = crate::second_factor::reauth_any(
        &f.repo(),
        &host(),
        &LoginAttempts::default(),
        doc,
        &headers(),
        &json!({"assertion": assertion}),
        SECURE,
        now,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn a_passkey_is_a_fresh_proof_and_the_password_alone_is_not() {
    let f = Fixture::new().await;
    let mut authenticator = Authenticator::es256();
    let (_, doc) = with_passkey(&f, "reauthpasskey", &mut authenticator).await;
    // Once a passkey is on, the password alone is no proof.
    assert!(crate::second_factor::reauth(
        &f.repo(),
        &host(),
        &LoginAttempts::default(),
        &doc,
        &json!({"password": concat!("fixture", "-sign-words")}),
        2_000,
    )
    .await
    .is_err());
    // A sign-in challenge (another purpose) is no proof.
    let options = login_options(&f, &LoginAttempts::default(), 2_010).await;
    let assertion = authenticator.get(&options, same);
    let body = json!({"assertion": assertion});
    let wrong = crate::second_factor::reauth_any(
        &f.repo(),
        &host(),
        &LoginAttempts::default(),
        &doc,
        &headers(),
        &body,
        SECURE,
        2_010,
    )
    .await;
    assert!(wrong.is_err());
    // Removing without a proof: refused; with the passkey's proof: allowed.
    let credential = passkeys::list(&f.repo(), &doc).await.unwrap().0["passkeys"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(passkeys::remove(
        &f.repo(),
        &host(),
        &doc,
        &headers(),
        &credential,
        SECURE,
        2_020
    )
    .await
    .is_err());
    reauth_by_passkey(&f, &doc, &mut authenticator, 2_030).await;
    assert!(passkeys::remove(
        &f.repo(),
        &host(),
        &doc,
        &headers(),
        &credential,
        SECURE,
        2_040
    )
    .await
    .is_ok());
}

async fn step_options(
    f: &Fixture,
    attempts: &LoginAttempts,
    step: &str,
    now: u64,
) -> Result<axum::Json<Value>, crate::api::Error> {
    passkeys::step_options(
        &f.repo(),
        &host(),
        attempts,
        &headers(),
        &json!({"step": step}),
        SECURE,
        at(now),
    )
    .await
}

async fn answer_with(
    f: &Fixture,
    attempts: &LoginAttempts,
    step: &str,
    assertion: Value,
    now: u64,
) -> Result<axum::response::Response, crate::api::Error> {
    crate::second_factor::second_step(
        &f.repo(),
        &host(),
        attempts,
        &headers(),
        &json!({"step": step, "assertion": assertion}),
        SECURE,
        at(now),
    )
    .await
}

#[tokio::test]
async fn a_passkey_is_the_second_step_after_a_password() {
    let f = Fixture::new().await;
    let mut authenticator = Authenticator::ed25519();
    with_passkey(&f, "steppasskey", &mut authenticator).await;
    let answer = json_of(sign_in(&f, "steppasskey", 2_000).await).await;
    assert_eq!(answer["second_factor"], true);
    assert_eq!(answer["methods"], json!(["passkey"]));
    let step = answer["step"].as_str().unwrap().to_owned();
    let attempts = LoginAttempts::default();
    // A challenge issued for a passkey sign-in alone does not fit the step.
    let alone = login_options(&f, &LoginAttempts::default(), 2_001).await;
    assert!(
        answer_with(&f, &attempts, &step, authenticator.get(&alone, same), 2_002)
            .await
            .is_err()
    );
    // A step-bound challenge with an unverified user: refused.
    let options = step_options(&f, &attempts, &step, 2_003).await.unwrap().0;
    assert!(answer_with(
        &f,
        &attempts,
        &step,
        authenticator.get(&options, |s| s.flags = 0x01),
        2_004
    )
    .await
    .is_err());
    // The right answer signs in.
    let options = step_options(&f, &attempts, &step, 2_005).await.unwrap().0;
    let done = answer_with(
        &f,
        &attempts,
        &step,
        authenticator.get(&options, same),
        2_006,
    )
    .await
    .unwrap();
    assert!(done.headers().get("set-cookie").is_some());
    // The used step token gives no further challenge.
    assert!(step_options(&f, &attempts, &step, 2_007).await.is_err());
}

#[tokio::test]
async fn renaming_and_administrator_removal() {
    let f = Fixture::new().await;
    let mut authenticator = Authenticator::es256();
    let (id, doc) = with_passkey(&f, "renameowner", &mut authenticator).await;
    let credential = passkeys::list(&f.repo(), &doc).await.unwrap().0["passkeys"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let _ = passkeys::rename(&f.repo(), &doc, &credential, &json!({"label": "Phone"}))
        .await
        .unwrap();
    assert!(passkeys::rename(
        &f.repo(),
        &doc,
        &credential,
        &json!({"label": "x".repeat(65)})
    )
    .await
    .is_err());
    // Another account cannot rename it.
    let (_, stranger) = person_with_password(&f, "renamestranger").await;
    assert!(
        passkeys::rename(&f.repo(), &stranger, &credential, &json!({"label": "Mine"}))
            .await
            .is_err()
    );
    let listed = passkeys::list(&f.repo(), &doc).await.unwrap().0;
    assert_eq!(listed["passkeys"][0]["label"], "Phone");
    // The administrator's removal takes the passkeys too.
    let h = host();
    let identity = json!({"_user_id": "admin"});
    assert!(
        crate::second_factor::admin_remove(&f.repo(), &h, &identity, &id)
            .await
            .is_err()
    );
    h.admin.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = crate::second_factor::admin_remove(&f.repo(), &h, &identity, &id)
        .await
        .unwrap();
    assert_eq!(
        f.repo().second_factor_summary(&id).await.unwrap()["passkeys"],
        0
    );
    assert!(refused_login(
        passkey_login(&f, &mut authenticator, 2_000, same).await
    ));
}

#[tokio::test]
async fn passkey_routes_need_a_domain_name() {
    let f = Fixture::new().await;
    let mut ip = axum::http::HeaderMap::new();
    ip.insert("host", "100.87.9.65:8081".parse().unwrap());
    ip.insert("origin", "https://100.87.9.65:8081".parse().unwrap());
    let refused = passkeys::login_options(
        &f.repo(),
        &host(),
        &LoginAttempts::default(),
        &ip,
        SECURE,
        at(1_000),
    )
    .await;
    assert!(matches!(
        refused,
        Err(crate::api::Error::Public(
            axum::http::StatusCode::CONFLICT,
            _
        ))
    ));
    assert!(passkeys::login_options(
        &f.repo(),
        &host(),
        &LoginAttempts::default(),
        &headers(),
        SECURE,
        at(1_000)
    )
    .await
    .is_ok());
}

async fn reauth_with_code(f: &Fixture, doc: &Value, secret: &[u8], now: u64) {
    let _ = crate::second_factor::reauth(
        &f.repo(),
        &host(),
        &LoginAttempts::default(),
        doc,
        &json!({"password": concat!("fixture", "-sign-words"),
            "code": code(secret, i64::try_from(now).unwrap())}),
        now,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn the_second_step_follows_the_authenticator_and_the_passkeys_left() {
    let f = Fixture::new().await;
    let (id, doc) = person_with_password(&f, "flagowner").await;
    // Authenticator on: the password asks for the second step.
    enable(&f, &id, &doc, 1_000).await;
    let answer = json_of(sign_in(&f, "flagowner", 1_010).await).await;
    assert_eq!(answer["methods"], json!(["totp", "recovery"]));
    // A passkey as well (proof: password and a code).
    let secret = secret_of(&f, &id).await;
    reauth_with_code(&f, &doc, &secret, 1_100).await;
    let mut authenticator = Authenticator::es256();
    add(&f, &doc, &mut authenticator, 1_101).await;
    let answer = json_of(sign_in(&f, "flagowner", 1_110).await).await;
    assert_eq!(answer["methods"], json!(["passkey", "totp", "recovery"]));
    // Authenticator off while a passkey is left: still a second step, the passkey only.
    crate::second_factor::totp_disable(
        &f.repo(),
        &host(),
        &doc,
        &axum::http::HeaderMap::new(),
        false,
        1_120,
    )
    .await
    .unwrap();
    assert!(crate::account_rows::has_second_factor(&f.pool, &id)
        .await
        .unwrap());
    let stepped = sign_in(&f, "flagowner", 1_130).await;
    assert!(stepped.headers().get("set-cookie").is_none());
    assert_eq!(json_of(stepped).await["methods"], json!(["passkey"]));
    // The last passkey removed: the password signs in with a cookie again.
    reauth_by_passkey(&f, &doc, &mut authenticator, 1_140).await;
    let credential = passkeys::list(&f.repo(), &doc).await.unwrap().0["passkeys"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    passkeys::remove(
        &f.repo(),
        &host(),
        &doc,
        &headers(),
        &credential,
        SECURE,
        1_150,
    )
    .await
    .unwrap();
    assert!(sign_in(&f, "flagowner", 1_160)
        .await
        .headers()
        .get("set-cookie")
        .is_some());
    // Authenticator off with no passkey: no second step.
    let (plain, plain_doc) = person_with_password(&f, "flagplain").await;
    enable(&f, &plain, &plain_doc, 1_000).await;
    let secret = secret_of(&f, &plain).await;
    reauth_with_code(&f, &plain_doc, &secret, 1_100).await;
    crate::second_factor::totp_disable(
        &f.repo(),
        &host(),
        &plain_doc,
        &axum::http::HeaderMap::new(),
        false,
        1_110,
    )
    .await
    .unwrap();
    assert!(sign_in(&f, "flagplain", 1_120)
        .await
        .headers()
        .get("set-cookie")
        .is_some());
}

async fn step_tries(f: &Fixture, id: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT tries FROM account_tokens WHERE purpose='login_step' AND user_id=? \
         AND used_at IS NULL",
    )
    .bind(id)
    .fetch_one(&f.pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_wrong_code_writes_nothing_but_its_counted_try() {
    let f = Fixture::new().await;
    let (id, doc) = person_with_password(&f, "wrongcodeowner").await;
    enable(&f, &id, &doc, 1_000).await;
    let before = factors_of(&f, &id).await;
    let secret = secret_of(&f, &id).await;
    let step = json_of(sign_in(&f, "wrongcodeowner", 1_010).await).await["step"]
        .as_str()
        .unwrap()
        .to_owned();
    let wrong = (0..1_000_000)
        .map(|n| format!("{n:06}"))
        .find(|candidate| (-2..=2).all(|offset| *candidate != code(&secret, 1_011 + offset * 30)))
        .unwrap();
    let attempts = LoginAttempts::default();
    assert!(
        second(&f, &attempts, json!({"step": step, "code": wrong}), 1_011)
            .await
            .is_err()
    );
    assert_eq!(factors_of(&f, &id).await, before);
    assert_eq!(step_tries(&f, &id).await, 1);
    assert!(second(
        &f,
        &attempts,
        json!({"step": step, "recovery_code": "AAAAA-AAAAA"}),
        1_012
    )
    .await
    .is_err());
    assert_eq!(factors_of(&f, &id).await, before);
    assert_eq!(step_tries(&f, &id).await, 2);
}

/// Adding a passkey queues one warning mail to the confirmed address and writes one entry on
/// the Notifications page.
#[tokio::test]
async fn adding_a_passkey_sends_one_mail_and_one_entry() {
    let f = Fixture::new().await;
    let (id, doc) = person_with_password(&f, "addwarned").await;
    let token = link(&f, &id, "added@example.com", 10).await;
    assert!(f
        .repo()
        .verify_email(&settings(), &token, 11)
        .await
        .unwrap());
    let r = f.repo().with_mail_settings(settings());
    let h = host();
    let now = u64::try_from(wall()).unwrap();
    reauth_by_password(&f, &doc, now).await;
    let options = passkeys::register_options(
        &r,
        &h,
        &LoginAttempts::default(),
        &doc,
        &headers(),
        SECURE,
        now,
    )
    .await
    .unwrap()
    .0;
    let mut authenticator = Authenticator::es256();
    let body = authenticator.create(&options, same);
    passkeys::register_finish(&r, &h, &doc, &headers(), &body, SECURE, now)
        .await
        .unwrap();
    assert_eq!(mails_of(&f, "sign_in_changed").await.len(), 1);
    assert_eq!(
        h.notices.lock().unwrap().as_slice(),
        [(
            id.clone(),
            crate::sign_in_changes::Change::PasskeyAdded
                .notice()
                .to_owned()
        )]
    );
}
