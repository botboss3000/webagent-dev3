//! Passkeys (WebAuthn): adding one, signing in with one alone, using one as the second step
//! after a password or as a fresh proof, and listing, renaming and removing them.
//!
//! A passkey is discoverable and always user-verified, so it is two factors on the device and
//! signs in alone. The relying-party id is the host name of the configured public origin
//! (`V3_PUBLIC_ORIGIN`), or, where none is configured (local development), the host name the
//! request came to (the same Host the sign-in form's Origin check uses); a passkey works only
//! on a domain name, never on a bare IP address. Adding needs a fresh proof from the last 10
//! minutes, like every other sign-in-method change; adding or removing one gives the account a
//! new generation (every other sign-in ends) and re-issues the current sign-in. A failed
//! passkey sign-in answers "Invalid login" and counts toward the same blocks as a wrong
//! password for the account the passkey names.
use axum::{
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::account_passkeys::{self as passkeys, MAX_PER_ACCOUNT};
use crate::api::{Api, Error, Host};
use crate::auth_ceremonies::{self as ceremonies, Binding};
use crate::second_factor::{
    fresh, issue_sign_in, public, seconds, signed_in, unauthorized, user_agent,
};
use crate::sign_in_changes::{announce, Change};
use crate::webauthn::{self, base64url, from_base64url, Party, PublicKey};
use crate::{LoginAttempts, RecordCodec, Repository};

/// Answer on a server reached without a domain name.
pub const NO_PASSKEYS_HERE: &str =
    "Passkeys need the app's web address (a domain name), not an IP address";
const ADD_REFUSED: &str = "The passkey could not be added. Try again.";
const LABEL_CHARS: usize = 64;
const TRANSPORTS: usize = 8;

/// The relying party of one request: its id (the host name) and the host and scheme rule the
/// client data's origin must match.
pub(crate) struct Rp {
    id: String,
    host: String,
    secure: bool,
}

impl Rp {
    /// The relying party for a request. When the deployment names its public origin
    /// (`V3_PUBLIC_ORIGIN`), passkeys belong to that origin's host whatever Host header the
    /// request carries; without one (local development) the request's host is used.
    pub(crate) fn of(headers: &HeaderMap, secure: bool) -> Result<Self, Error> {
        let configured = std::env::var("V3_PUBLIC_ORIGIN").ok();
        let host = headers
            .get("host")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        Self::resolve(host, secure, configured.as_deref())
    }

    fn resolve(host: &str, secure: bool, configured: Option<&str>) -> Result<Self, Error> {
        let (host, secure) = match configured.map(str::trim).filter(|v| !v.is_empty()) {
            // A configured origin that is not a plain http(s) origin offers no passkeys,
            // rather than falling back to the request's Host header.
            Some(origin) => {
                let origin = origin.trim_end_matches('/').to_ascii_lowercase();
                let (https, rest) = match (
                    origin.strip_prefix("https://"),
                    origin.strip_prefix("http://"),
                ) {
                    (Some(rest), _) => (true, rest),
                    (None, Some(rest)) => (false, rest),
                    _ => return Err(public(StatusCode::CONFLICT, NO_PASSKEYS_HERE)),
                };
                if rest.is_empty() || rest.contains(['/', '?', '#', '@']) {
                    return Err(public(StatusCode::CONFLICT, NO_PASSKEYS_HERE));
                }
                (rest.to_owned(), secure || https)
            }
            None => (host.trim().to_ascii_lowercase(), secure),
        };
        let id = match host.rsplit_once(':') {
            Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => {
                name
            }
            _ => host.as_str(),
        }
        .to_owned();
        let domain = !id.is_empty()
            && id.parse::<std::net::IpAddr>().is_err()
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
            && id.bytes().any(|b| b.is_ascii_alphabetic());
        if !domain {
            return Err(public(StatusCode::CONFLICT, NO_PASSKEYS_HERE));
        }
        Ok(Self { id, host, secure })
    }

    pub(crate) fn party(&self) -> Party<'_> {
        Party {
            id: &self.id,
            host: &self.host,
            secure: self.secure,
        }
    }
}

/// An assertion as the browser sends it (`PublicKeyCredential` JSON, base64url fields), with
/// the challenge read from its client data.
pub(crate) struct Assertion {
    id: Vec<u8>,
    client: Vec<u8>,
    authenticator: Vec<u8>,
    signature: Vec<u8>,
    user_handle: Option<Vec<u8>>,
    challenge: Vec<u8>,
}

impl Assertion {
    /// Read `value` and check its client data's type and origin; `None` for anything else.
    pub(crate) fn read(value: &Value, rp: &Rp) -> Option<Self> {
        let field = |v: &Value, max: usize| {
            v.as_str()
                .and_then(from_base64url)
                .filter(|bytes| !bytes.is_empty() && bytes.len() <= max)
        };
        let response = &value["response"];
        let id = field(&value["rawId"], webauthn::MAX_CREDENTIAL_ID)
            .or_else(|| field(&value["id"], webauthn::MAX_CREDENTIAL_ID))?;
        let client = field(&response["clientDataJSON"], 4096)?;
        let challenge = webauthn::client_data(&client, "webauthn.get", &rp.party())
            .ok()?
            .challenge;
        let user_handle = match &response["userHandle"] {
            Value::Null => None,
            other => Some(field(other, 64)?),
        };
        Some(Self {
            id,
            authenticator: field(&response["authenticatorData"], 4096)?,
            signature: field(&response["signature"], 1024)?,
            user_handle,
            client,
            challenge,
        })
    }
}

fn sign_in_digest(doc: &Value) -> Vec<u8> {
    Sha256::digest(doc["_auth_key"].as_str().unwrap_or_default().as_bytes()).to_vec()
}

fn step_digest(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// The options `navigator.credentials.get` needs for `challenge`.
fn request_options(challenge: &[u8], rp: &Rp) -> Value {
    json!({"publicKey": {"challenge": base64url(challenge), "rpId": rp.id,
        "timeout": ceremonies::LIFE_SECONDS * 1000, "userVerification": "required",
        "allowCredentials": []}})
}

impl<C: RecordCodec> Repository<'_, C> {
    /// Check `assertion` (its challenge already used) against the passkey it names, which must
    /// belong to `owner` when given; a passkey sign-in alone (`need_handle`) must also name its
    /// user handle. On success the sign count and last use are recorded and the owner is
    /// returned. A sign count that went backwards marks the passkey "possibly copied" for its
    /// owner and refuses.
    async fn check_assertion(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        assertion: &Assertion,
        rp: &Rp,
        owner: Option<&str>,
        need_handle: bool,
        now: i64,
    ) -> anyhow::Result<Option<String>> {
        let Some(stored) = passkeys::by_credential(tx, &assertion.id).await? else {
            return Ok(None);
        };
        let handle_ok = match &assertion.user_handle {
            Some(handle) => *handle == stored.user_handle,
            None => !need_handle,
        };
        if owner.is_some_and(|owner| owner != stored.user_id) || !handle_ok {
            return Ok(None);
        }
        let mut value = self.unseal(&stored.value)?;
        let key = PublicKey::from_value(&value["key"])?;
        let Ok(data) = webauthn::assertion(
            &assertion.authenticator,
            &assertion.client,
            &assertion.signature,
            &key,
            &rp.party(),
        ) else {
            return Ok(None);
        };
        if webauthn::count_regressed(stored.sign_count, data.sign_count) {
            value["possibly_copied"] = json!(true);
            passkeys::write_value(
                tx,
                &stored.credential_id,
                &stored.user_id,
                &self.seal(&value)?,
            )
            .await?;
            return Ok(None);
        }
        passkeys::record_use(tx, &stored.credential_id, data.sign_count, now).await?;
        Ok(Some(stored.user_id))
    }

    /// The second sign-in step with a passkey: the challenge must be the one issued for this
    /// step token and account. Returns whether the passkey proved it.
    pub(crate) async fn check_step_passkey(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        assertion: &Assertion,
        rp: &Rp,
        user_id: &str,
        step: &str,
        now: i64,
    ) -> anyhow::Result<bool> {
        let digest = step_digest(step);
        let binding = Binding {
            purpose: ceremonies::STEP,
            user_id: Some(user_id),
            bound: Some(digest.as_slice()),
        };
        if ceremonies::consume(tx, &assertion.challenge, &binding, now)
            .await?
            .is_none()
        {
            return Ok(false);
        }
        Ok(self
            .check_assertion(tx, assertion, rp, Some(user_id), false, now)
            .await?
            .is_some())
    }

    /// How many passkeys `user_id` holds.
    pub(crate) async fn passkey_count(&self, user_id: &str) -> anyhow::Result<i64> {
        let mut conn = self.accounts.acquire().await?;
        passkeys::count(&mut conn, user_id).await
    }
}

fn label_of(value: &Value) -> Result<String, Error> {
    let label = value.as_str().unwrap_or_default().trim();
    let label = if label.is_empty() { "Passkey" } else { label };
    if label.chars().count() > LABEL_CHARS || label.chars().any(char::is_control) {
        return Err(public(
            StatusCode::BAD_REQUEST,
            "Use a name of at most 64 characters",
        ));
    }
    Ok(label.to_owned())
}

async fn begin<C: RecordCodec>(
    repo: &Repository<'_, C>,
) -> Result<sqlx::Transaction<'static, sqlx::Sqlite>, Error> {
    Ok(repo
        .accounts
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(anyhow::Error::from)?)
}

async fn commit(tx: sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), Error> {
    tx.commit().await.map_err(anyhow::Error::from)?;
    Ok(())
}

async fn admit<H: Host>(
    host: &H,
    attempts: &LoginAttempts,
    kind: crate::Admission,
    client: std::net::IpAddr,
    now: u64,
) -> Result<(), Error> {
    let limits = crate::RequestLimits::from_policy(&host.registration_policy()?)?;
    if attempts.admit_with(&limits, kind, client, "", now).await {
        Ok(())
    } else {
        Err(public(
            StatusCode::TOO_MANY_REQUESTS,
            "Try again in one minute",
        ))
    }
}

/// The per-account lane re-authentication uses (5 a minute by default): every challenge a
/// signed-in person asks for counts here, so one sign-in cannot fill the challenge table.
async fn admit_account<H: Host>(
    host: &H,
    attempts: &LoginAttempts,
    user_id: &str,
    now: u64,
) -> Result<(), Error> {
    let limits = crate::RequestLimits::from_policy(&host.registration_policy()?)?;
    let unknown = std::net::Ipv4Addr::UNSPECIFIED.into();
    if attempts
        .admit_with(
            &limits,
            crate::Admission::PasswordChange,
            unknown,
            user_id,
            now,
        )
        .await
    {
        Ok(())
    } else {
        Err(public(
            StatusCode::TOO_MANY_REQUESTS,
            "Try again in one minute",
        ))
    }
}

/// `POST /auth/passkeys/register/options` (re-authenticated): creation options for a new
/// passkey. The challenge is bound to this sign-in.
#[allow(clippy::too_many_arguments)]
pub async fn register_options<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    doc: &Value,
    headers: &HeaderMap,
    secure: bool,
    now: u64,
) -> Api {
    let id = crate::email::person(doc)?;
    admit_account(host, attempts, id, now).await?;
    fresh(repo, doc, id, now).await?;
    let rp = Rp::of(headers, secure)?;
    let account = repo.account_by_id(id).await?.ok_or_else(unauthorized)?;
    let _guard = host.gate().lock().await;
    let mut tx = begin(repo).await?;
    let own = passkeys::of_user(&mut tx, id).await?;
    if i64::try_from(own.len()).unwrap_or(i64::MAX) >= MAX_PER_ACCOUNT {
        return Err(public(
            StatusCode::CONFLICT,
            "An account can hold 10 passkeys. Remove one first.",
        ));
    }
    // A random handle, never the account id; reused from the account's first passkey. Two
    // first registrations at once may get different handles: harmless, because each passkey
    // row keeps the handle its authenticator was given and sign-in compares per row.
    let handle = own.first().map_or_else(
        || {
            let mut handle = vec![0u8; 16];
            rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut handle);
            handle
        },
        |first| first.user_handle.clone(),
    );
    let digest = sign_in_digest(doc);
    let binding = Binding {
        purpose: ceremonies::REGISTER,
        user_id: Some(id),
        bound: Some(digest.as_slice()),
    };
    let challenge =
        ceremonies::issue(&mut tx, &binding, Some(handle.as_slice()), seconds(now)).await?;
    commit(tx).await?;
    let name = account["username"].as_str().unwrap_or_default();
    let exclude: Vec<Value> = own
        .iter()
        .map(|p| json!({"type": "public-key", "id": base64url(&p.credential_id)}))
        .collect();
    let params: Vec<Value> = webauthn::ALGORITHMS
        .iter()
        .map(|alg| json!({"type": "public-key", "alg": alg}))
        .collect();
    Ok(Json(json!({"publicKey": {
        "challenge": base64url(&challenge),
        "rp": {"id": rp.id, "name": webagent_configuration::brand::name()},
        "user": {"id": base64url(&handle), "name": name, "displayName": name},
        "pubKeyCredParams": params,
        "timeout": ceremonies::LIFE_SECONDS * 1000,
        "attestation": "none",
        "authenticatorSelection": {"residentKey": "required", "requireResidentKey": true,
            "userVerification": "required"},
        "excludeCredentials": exclude,
    }})))
}

/// `POST /auth/passkeys/register/finish` (re-authenticated) `{"credential", "label"}`: check
/// and store the new passkey; ends every other sign-in and re-issues this one.
pub async fn register_finish<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    doc: &Value,
    headers: &HeaderMap,
    body: &Value,
    secure: bool,
    now: u64,
) -> Result<Response, Error> {
    let id = crate::email::person(doc)?;
    fresh(repo, doc, id, now).await?;
    let rp = Rp::of(headers, secure)?;
    let label = label_of(&body["label"])?;
    let refused = || public(StatusCode::BAD_REQUEST, ADD_REFUSED);
    let response = &body["credential"]["response"];
    let read = |name: &str| {
        response[name]
            .as_str()
            .and_then(from_base64url)
            .filter(|bytes| bytes.len() <= crate::cbor::MAX_INPUT)
    };
    let (Some(client), Some(attestation)) = (read("clientDataJSON"), read("attestationObject"))
    else {
        return Err(refused());
    };
    let challenge = webauthn::client_data(&client, "webauthn.create", &rp.party())
        .map_err(|_| refused())?
        .challenge;
    let transports: Vec<&str> = response["transports"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .filter(|t| {
                    t.len() <= 16 && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
                .take(TRANSPORTS)
                .collect()
        })
        .unwrap_or_default();
    let at = seconds(now);
    let digest = sign_in_digest(doc);
    let binding = Binding {
        purpose: ceremonies::REGISTER,
        user_id: Some(id),
        bound: Some(digest.as_slice()),
    };
    let _guard = host.gate().lock().await;
    let mut tx = begin(repo).await?;
    // The challenge is used whatever the checks below decide.
    let handle = ceremonies::consume(&mut tx, &challenge, &binding, at).await?;
    let checked = webauthn::registration(&attestation, &rp.party());
    let (Some(handle), Ok(new)) = (handle.filter(|h| h.len() == 16), checked) else {
        commit(tx).await?;
        return Err(refused());
    };
    if passkeys::count(&mut tx, id).await? >= MAX_PER_ACCOUNT {
        commit(tx).await?;
        return Err(public(
            StatusCode::CONFLICT,
            "An account can hold 10 passkeys. Remove one first.",
        ));
    }
    let value = json!({"key": new.key.to_value(), "label": label, "transports": transports,
        "backup_eligible": new.data.backup_eligible(), "backed_up": new.data.backed_up(),
        "possibly_copied": false});
    let sealed = repo.seal(&value)?;
    let stored = passkeys::New {
        credential_id: &new.id,
        user_id: id,
        user_handle: &handle,
        sign_count: new.data.sign_count,
        value: &sealed,
    };
    if !passkeys::insert(&mut tx, &stored, at).await? {
        commit(tx).await?;
        return Err(public(
            StatusCode::CONFLICT,
            "This passkey is already added",
        ));
    }
    let generation = repo.new_generation_in(&mut tx, id, "passkey_added").await?;
    let account = repo.account_in(&mut tx, id).await?;
    repo.queue_sign_in_changed(&mut tx, &account, Change::PasskeyAdded, at)
        .await?;
    commit(tx).await?;
    announce(host, id, Change::PasskeyAdded).await;
    let session = issue_sign_in(
        repo,
        &account,
        &generation,
        now,
        user_agent(headers),
        repo.home(doc["home_agent"].as_str()),
    )
    .await?;
    signed_in(session, json!({"ok": true}), now, secure)
}

/// `POST /auth/passkeys/login/options` (public): a challenge for signing in with a passkey
/// alone. No credential list, so no username is typed or revealed.
pub async fn login_options<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    headers: &HeaderMap,
    secure: bool,
    request: crate::AdmissionContext,
) -> Api {
    let crate::AdmissionContext { now, client } = request;
    crate::authentication_api::origin(headers, secure)?;
    admit(host, attempts, crate::Admission::Passkey, client, now).await?;
    let rp = Rp::of(headers, secure)?;
    let binding = Binding {
        purpose: ceremonies::LOGIN,
        user_id: None,
        bound: None,
    };
    let mut tx = begin(repo).await?;
    let challenge = ceremonies::issue(&mut tx, &binding, None, seconds(now)).await?;
    commit(tx).await?;
    Ok(Json(request_options(&challenge, &rp)))
}

/// `POST /auth/passkeys/login/finish` (public) `{credential}`: sign in with a passkey alone.
pub async fn login_finish<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    headers: &HeaderMap,
    body: &Value,
    secure: bool,
    request: crate::AdmissionContext,
) -> Result<Response, Error> {
    let crate::AdmissionContext { now, client } = request;
    crate::authentication_api::origin(headers, secure)?;
    admit(host, attempts, crate::Admission::Passkey, client, now).await?;
    let rp = Rp::of(headers, secure)?;
    let assertion = Assertion::read(&body["credential"], &rp).ok_or_else(unauthorized)?;
    let owner = {
        let mut conn = repo.accounts.acquire().await.map_err(anyhow::Error::from)?;
        passkeys::by_credential(&mut conn, &assertion.id).await?
    };
    let Some(owner) = owner.map(|stored| stored.user_id) else {
        return Err(unauthorized());
    };
    let account = repo.account_by_id(&owner).await?.ok_or_else(unauthorized)?;
    let username = account["username"].as_str().unwrap_or_default().to_owned();
    let counted = repo.attempt_name(&username);
    let protection = crate::LoginProtection::from_policy(&host.registration_policy()?)?;
    // The same block and slowdown as a password for this account.
    match attempts
        .login_gate(&protection, client, &counted, now)
        .await
    {
        crate::LoginGate::Blocked { retry_after } => {
            return Err(public(
                StatusCode::TOO_MANY_REQUESTS,
                &format!("Too many failed sign-ins. Try again in {retry_after} seconds."),
            ));
        }
        crate::LoginGate::Proceed { delay } if delay > 0 => {
            tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
        }
        crate::LoginGate::Proceed { .. } => {}
    }
    let at = seconds(now);
    let binding = Binding {
        purpose: ceremonies::LOGIN,
        user_id: None,
        bound: None,
    };
    let mut tx = begin(repo).await?;
    // The challenge is used whatever the checks decide.
    let proved = if ceremonies::consume(&mut tx, &assertion.challenge, &binding, at)
        .await?
        .is_some()
    {
        repo.check_assertion(&mut tx, &assertion, &rp, Some(owner.as_str()), true, at)
            .await?
            .is_some()
    } else {
        false
    };
    let current = repo.account_in(&mut tx, &owner).await?;
    commit(tx).await?;
    // The same account rules as a password: an active, approved person (not a guest or test
    // account) whose access record Access accepts.
    // The password route's account rules (`Repository::verify_credentials` and
    // `login_admitted`): no guest or test account, a readable identity that is active, with a
    // generation, and an access record Access accepts. Approval must be present and true
    // (stricter than the password route, which refuses only an explicit false).
    let allowed = proved
        && current["role"] != "guest"
        && !crate::is_test_account(&current)
        && crate::identity(&current)
            .is_ok_and(|identity| identity.status == crate::AccountStatus::Active)
        && current["is_approved"] == true
        && current["generation"]
            .as_str()
            .is_some_and(|g| !g.is_empty())
        && host
            .account_view(&crate::access_records::state(&current))
            .is_ok();
    if !allowed {
        attempts
            .failed_login(&protection, client, &counted, now)
            .await;
        return Err(unauthorized());
    }
    attempts.successful_login(client, &counted).await;
    repo.record_user_login(&owner, now).await?;
    let mut extra = repo.home(body["agent"].as_str());
    extra["methods"] = json!(["passkey"]);
    extra["authenticated_at"] = json!(now);
    let generation = current["generation"].as_str().unwrap_or_default();
    let session =
        issue_sign_in(repo, &current, generation, now, user_agent(headers), extra).await?;
    signed_in(session, json!({"user": username}), now, secure)
}

/// `POST /auth/login/second-factor/passkey-options` (public) `{step}`: a challenge for using a
/// passkey as the second step; bound to that step token and its account. Counts no try.
pub async fn step_options<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    headers: &HeaderMap,
    body: &Value,
    secure: bool,
    request: crate::AdmissionContext,
) -> Api {
    let crate::AdmissionContext { now, client } = request;
    crate::authentication_api::origin(headers, secure)?;
    admit(host, attempts, crate::Admission::SecondFactor, client, now).await?;
    let rp = Rp::of(headers, secure)?;
    let step = repo.own_secret(body["step"].as_str().unwrap_or_default());
    let at = seconds(now);
    let Some(user_id) = crate::account_tokens::step_owner(repo.accounts, step, at).await? else {
        return Err(unauthorized());
    };
    if repo.passkey_count(&user_id).await? == 0 {
        return Err(unauthorized());
    }
    let digest = step_digest(step);
    let binding = Binding {
        purpose: ceremonies::STEP,
        user_id: Some(user_id.as_str()),
        bound: Some(digest.as_slice()),
    };
    let mut tx = begin(repo).await?;
    let challenge = ceremonies::issue(&mut tx, &binding, None, at).await?;
    commit(tx).await?;
    Ok(Json(request_options(&challenge, &rp)))
}

/// `POST /auth/reauth/passkey-options`: a challenge for a fresh proof with a passkey, bound to
/// this sign-in.
pub async fn reauth_options<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    doc: &Value,
    headers: &HeaderMap,
    secure: bool,
    now: u64,
) -> Api {
    let id = crate::email::person(doc)?;
    admit_account(host, attempts, id, now).await?;
    let rp = Rp::of(headers, secure)?;
    if repo.passkey_count(id).await? == 0 {
        return Err(public(StatusCode::CONFLICT, "Add a passkey first"));
    }
    let digest = sign_in_digest(doc);
    let binding = Binding {
        purpose: ceremonies::REAUTH,
        user_id: Some(id),
        bound: Some(digest.as_slice()),
    };
    let mut tx = begin(repo).await?;
    let challenge = ceremonies::issue(&mut tx, &binding, None, seconds(now)).await?;
    commit(tx).await?;
    Ok(Json(request_options(&challenge, &rp)))
}

/// `POST /auth/reauth` `{assertion}`: a fresh proof for this sign-in with one of the account's
/// passkeys (two factors on its own), valid 10 minutes.
#[allow(clippy::too_many_arguments)]
pub async fn reauth<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    doc: &Value,
    headers: &HeaderMap,
    body: &Value,
    secure: bool,
    now: u64,
) -> Api {
    let id = crate::email::person(doc)?;
    admit_account(host, attempts, id, now).await?;
    let rp = Rp::of(headers, secure)?;
    let refused = || {
        public(
            StatusCode::FORBIDDEN,
            "That passkey could not confirm it is you",
        )
    };
    let assertion = Assertion::read(&body["assertion"], &rp).ok_or_else(refused)?;
    let at = seconds(now);
    let digest = sign_in_digest(doc);
    let binding = Binding {
        purpose: ceremonies::REAUTH,
        user_id: Some(id),
        bound: Some(digest.as_slice()),
    };
    // No API gate: nothing here changes the account row or its generation; the transaction
    // alone serializes the challenge, counter and proof rows.
    let mut tx = begin(repo).await?;
    let proved = ceremonies::consume(&mut tx, &assertion.challenge, &binding, at)
        .await?
        .is_some()
        && repo
            .check_assertion(&mut tx, &assertion, &rp, Some(id), false, at)
            .await?
            .is_some();
    if !proved {
        commit(tx).await?;
        return Err(refused());
    }
    let key = doc["_auth_key"].as_str().unwrap_or_default();
    crate::account_tokens::record_reauth(&mut tx, id, key, &repo.seal(&json!({}))?, at).await?;
    commit(tx).await?;
    Ok(Json(json!({"ok": true, "minutes": 10})))
}

/// `GET /auth/passkeys`: the account's passkeys (name, added, last used, flags); no key.
pub async fn list<C: RecordCodec>(repo: &Repository<'_, C>, doc: &Value) -> Api {
    let id = crate::email::person(doc)?;
    let mut conn = repo.accounts.acquire().await.map_err(anyhow::Error::from)?;
    let mut out = Vec::new();
    for stored in passkeys::of_user(&mut conn, id).await? {
        let value = repo.unseal(&stored.value)?;
        out.push(
            json!({"id": base64url(&stored.credential_id), "label": value["label"],
            "created_at": stored.created_at, "last_used_at": stored.last_used_at,
            "backed_up": value["backed_up"], "possibly_copied": value["possibly_copied"]}),
        );
    }
    Ok(Json(json!({"passkeys": out})))
}

fn credential_id(id: &str) -> Result<Vec<u8>, Error> {
    from_base64url(id)
        .filter(|bytes| !bytes.is_empty() && bytes.len() <= webauthn::MAX_CREDENTIAL_ID)
        .ok_or_else(|| public(StatusCode::NOT_FOUND, "Passkey not found"))
}

/// `PATCH /auth/passkeys/{id}` `{label}`: rename one of the account's passkeys.
pub async fn rename<C: RecordCodec>(
    repo: &Repository<'_, C>,
    doc: &Value,
    id: &str,
    body: &Value,
) -> Api {
    let user = crate::email::person(doc)?;
    let credential = credential_id(id)?;
    let label = label_of(&body["label"])?;
    let mut tx = begin(repo).await?;
    let stored = passkeys::by_credential(&mut tx, &credential)
        .await?
        .filter(|stored| stored.user_id == user)
        .ok_or_else(|| public(StatusCode::NOT_FOUND, "Passkey not found"))?;
    let mut value = repo.unseal(&stored.value)?;
    value["label"] = json!(label);
    passkeys::write_value(&mut tx, &credential, user, &repo.seal(&value)?).await?;
    commit(tx).await?;
    Ok(Json(json!({"ok": true})))
}

/// `DELETE /auth/passkeys/{id}` (re-authenticated): remove one of the account's passkeys; ends
/// every other sign-in and re-issues this one.
pub async fn remove<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    doc: &Value,
    headers: &HeaderMap,
    id: &str,
    secure: bool,
    now: u64,
) -> Result<Response, Error> {
    let user = crate::email::person(doc)?;
    fresh(repo, doc, user, now).await?;
    let credential = credential_id(id)?;
    let _guard = host.gate().lock().await;
    let mut tx = begin(repo).await?;
    if !passkeys::remove(&mut tx, &credential, user).await? {
        return Err(public(StatusCode::NOT_FOUND, "Passkey not found"));
    }
    let generation = repo
        .new_generation_in(&mut tx, user, "passkey_removed")
        .await?;
    let account = repo.account_in(&mut tx, user).await?;
    repo.queue_sign_in_changed(&mut tx, &account, Change::PasskeyRemoved, seconds(now))
        .await?;
    commit(tx).await?;
    announce(host, user, Change::PasskeyRemoved).await;
    let session = issue_sign_in(
        repo,
        &account,
        &generation,
        now,
        user_agent(headers),
        repo.home(doc["home_agent"].as_str()),
    )
    .await?;
    signed_in(session, json!({"ok": true}), now, secure)
}

#[cfg(test)]
mod tests {
    use super::Rp;

    #[test]
    fn configured_origin_pins_the_relying_party_over_the_host_header() {
        let rp = Rp::resolve("evil.example", false, Some("https://App.Example.com/")).unwrap();
        assert_eq!(
            (rp.id.as_str(), rp.host.as_str(), rp.secure),
            ("app.example.com", "app.example.com", true)
        );
        let rp = Rp::resolve("evil.example", false, Some("http://localhost:8081")).unwrap();
        assert_eq!(
            (rp.id.as_str(), rp.host.as_str(), rp.secure),
            ("localhost", "localhost:8081", false)
        );
        // A configured origin that is not a plain origin offers no passkeys at all.
        for bad in [
            "app.example.com",
            "https://",
            "https://app.example.com/app",
            "ftp://app.example.com",
            "https://10.0.0.1",
        ] {
            assert!(
                Rp::resolve("app.example.com", true, Some(bad)).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn without_a_configured_origin_the_request_host_is_used() {
        let rp = Rp::resolve(" LocalHost:5000 ", false, None).unwrap();
        assert_eq!(
            (rp.id.as_str(), rp.host.as_str(), rp.secure),
            ("localhost", "localhost:5000", false)
        );
        let rp = Rp::resolve("app.test", true, Some("  ")).unwrap();
        assert_eq!(rp.id, "app.test");
        assert!(Rp::resolve("127.0.0.1:8081", false, None).is_err());
    }
}
