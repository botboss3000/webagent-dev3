//! Authenticator-app codes, recovery codes, the second sign-in step and the re-authentication
//! window.
//!
//! A correct password for an account with a second factor gets a one-time step token (5
//! minutes, 5 tries) and no cookie; the sign-in is issued only after a current TOTP code or an
//! unused recovery code. Every change to how an account signs in (turning the authenticator on
//! or off, new recovery codes) needs a fresh proof from the last 10 minutes and gives the
//! account a new generation: every other sign-in ends and the current one is re-issued in the
//! answer. Wrong codes count toward the same blocks and slowdowns as wrong passwords. A passkey
//! (see `passkeys`) also serves as the second step and as a fresh proof.
use axum::{
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use sqlx::Row;
use webagent_notifications::mail::{self, outbox, Settings};

use crate::account_factors as factors;
use crate::account_tokens::{self, LOGIN_STEP};
use crate::api::{Api, Error, Host};
use crate::{LoginAttempts, RecordCodec, Repository};

const STEP_LIFE_SECONDS: i64 = 5 * 60;
const PENDING_SECONDS: i64 = 10 * 60;
/// Answer when a sign-in-method change has no fresh proof.
pub const REAUTH_REQUIRED: &str = "Confirm it is you first (password, and a code if you use one)";

pub(crate) fn public(status: StatusCode, message: &str) -> Error {
    Error::Public(status, message.into())
}

pub(crate) fn unauthorized() -> Error {
    public(StatusCode::UNAUTHORIZED, "Invalid login")
}

pub(crate) fn seconds(now: u64) -> i64 {
    i64::try_from(now).unwrap_or(i64::MAX)
}

/// A second-step proof: a 6-digit code, a recovery code or a passkey assertion.
pub(crate) enum Proof<'a> {
    Code(&'a str),
    Recovery(&'a str),
    Passkey(Box<crate::passkeys::Assertion>),
}

impl<'a> Proof<'a> {
    fn from_body(body: &'a Value) -> Option<Self> {
        match (body["code"].as_str(), body["recovery_code"].as_str()) {
            (Some(code), None) => Some(Self::Code(code.trim())),
            (None, Some(code)) if code.len() <= 32 => Some(Self::Recovery(code)),
            _ => None,
        }
    }
}

impl<C: RecordCodec> Repository<'_, C> {
    async fn factors_in(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        user_id: &str,
    ) -> anyhow::Result<Value> {
        Ok(match factors::read(tx, user_id).await? {
            Some(sealed) => self.unseal(&sealed)?,
            None => json!({}),
        })
    }

    pub(crate) async fn account_in(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        user_id: &str,
    ) -> anyhow::Result<Value> {
        let row = sqlx::query("SELECT value FROM user_accounts WHERE user_id=?")
            .bind(user_id)
            .fetch_one(&mut **tx)
            .await?;
        self.unseal(&row.get::<Vec<u8>, _>("value"))
    }

    /// Check `proof` against the account's factors inside `tx`, recording what it used (the
    /// TOTP step, or deleting the recovery code). Returns the recovery codes left when one was
    /// used; `Err` with `None` inside for a wrong proof.
    async fn check_proof(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        user_id: &str,
        proof: &Proof<'_>,
        now: i64,
    ) -> anyhow::Result<Option<Option<usize>>> {
        let mut value = self.factors_in(tx, user_id).await?;
        if !factors::enabled(&value) {
            return Ok(None);
        }
        let used = match proof {
            // Passkeys are checked by `check_step_passkey`, never here.
            Proof::Passkey(_) => return Ok(None),
            Proof::Code(code) => {
                let secret = value["totp"]["secret"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let Some(step) = factors::accepted_step(
                    &secret,
                    code,
                    now,
                    value["totp"]["last_step"].as_i64(),
                )?
                else {
                    return Ok(None);
                };
                value["totp"]["last_step"] = json!(step);
                None
            }
            Proof::Recovery(typed) => {
                let digest = factors::recovery_digest(typed);
                let codes = value["recovery"].as_array_mut();
                let Some(codes) = codes else {
                    return Ok(None);
                };
                let Some(at) = codes.iter().position(|kept| kept == &json!(digest)) else {
                    return Ok(None);
                };
                codes.remove(at);
                Some(codes.len())
            }
        };
        factors::write(tx, user_id, &self.seal(&value)?).await?;
        Ok(Some(used))
    }

    /// Write the account record with a new generation and the second-factor flag (on while the
    /// authenticator is on or a passkey is left); returns the new generation (every other
    /// sign-in ends).
    pub(crate) async fn new_generation_in(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        user_id: &str,
        event: &str,
    ) -> anyhow::Result<String> {
        let enabled = factors::enabled(&self.factors_in(tx, user_id).await?)
            || crate::account_passkeys::count(tx, user_id).await? > 0;
        let mut account = self.account_in(tx, user_id).await?;
        let generation = uuid::Uuid::new_v4().to_string();
        account["generation"] = json!(generation);
        crate::account_rows::set_second_factor(tx, user_id, &self.seal(&account)?, enabled).await?;
        crate::repository::audit(tx, self, event, &json!({"user_id": user_id})).await?;
        Ok(generation)
    }

    /// Remove every second factor of `user_id` (administrator help, host recovery command):
    /// new generation, flag cleared.
    pub async fn remove_second_factors(&self, user_id: &str) -> anyhow::Result<()> {
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        factors::remove(&mut tx, user_id).await?;
        crate::account_passkeys::remove_all(&mut tx, user_id).await?;
        self.new_generation_in(&mut tx, user_id, "second_factors_removed")
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// What the Account page shows: whether the authenticator is on, how many recovery codes
    /// are left and how many passkeys the account has. Nothing secret.
    pub async fn second_factor_summary(&self, user_id: &str) -> anyhow::Result<Value> {
        let mut conn = self.app_pool.acquire().await?;
        let value = match factors::read(&mut conn, user_id).await? {
            Some(sealed) => self.unseal(&sealed)?,
            None => json!({}),
        };
        let passkeys = crate::account_passkeys::count(&mut conn, user_id).await?;
        Ok(json!({
            "totp": factors::enabled(&value),
            "recovery_codes_left": value["recovery"].as_array().map_or(0, Vec::len),
            "passkeys": passkeys,
        }))
    }

    /// Issue the second-step token after a correct password (bound to the generation).
    pub(crate) async fn issue_login_step(
        &self,
        user_id: &str,
        generation: &str,
        now: i64,
    ) -> anyhow::Result<String> {
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        let bound = self.seal(&json!({"generation": generation}))?;
        let token = account_tokens::issue(
            &mut tx,
            user_id,
            LOGIN_STEP,
            None,
            &bound,
            now,
            STEP_LIFE_SECONDS,
        )
        .await?;
        tx.commit().await?;
        Ok(token)
    }

    /// Mail the owner how many recovery codes are left after one was used.
    async fn queue_code_used(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        account: &Value,
        left: usize,
        now: i64,
    ) -> anyhow::Result<bool> {
        let (Some(settings), Some(address)) = (
            Settings::live().ok().filter(Settings::configured),
            account["email"]
                .as_str()
                .filter(|_| account["email_verified_at"].is_i64()),
        ) else {
            return Ok(false);
        };
        let lookup = crate::address_lookup::lookup_with(&self.address_lookup_key().await?, address);
        let queued = outbox::queue(
            tx,
            &settings.limits,
            outbox::NewMail {
                user_id: account["user_id"].as_str().unwrap_or_default(),
                kind: "recovery_code_used",
                to_lookup: &lookup,
                expires_at: now + 24 * 60 * 60,
                content: self.seal(&mail::recovery_code_used_message(address, left).to_value())?,
            },
            now,
        )
        .await?;
        Ok(queued == outbox::Queued::Queued)
    }
}

/// The sign-in cookie answer for a freshly issued sign-in.
pub(crate) fn signed_in(
    session: crate::IssuedSession,
    body: Value,
    now: u64,
    secure: bool,
) -> Result<Response, Error> {
    let mut body = body;
    body["csrf_token"] = json!(session.csrf);
    let mut response = Json(body).into_response();
    response.headers_mut().insert(
        "set-cookie",
        HeaderValue::from_str(&crate::session_cookie(
            &session.token,
            session.expires.saturating_sub(now),
            secure,
        ))
        .map_err(|_| public(StatusCode::BAD_REQUEST, "Sign in unavailable"))?,
    );
    Ok(response)
}

/// Issue a person sign-in for `account` at `generation` (second step done, a passkey sign-in,
/// or a re-issue after a factor change); `extra` adds record fields such as the sign-in
/// `methods`.
pub(crate) async fn issue_sign_in<C: RecordCodec>(
    repo: &Repository<'_, C>,
    account: &Value,
    generation: &str,
    now: u64,
    user_agent: &str,
    extra: Value,
) -> Result<crate::IssuedSession, Error> {
    let identity = crate::identity(account)?;
    let duration = repo
        .session_days(&identity.user_id)
        .await?
        .checked_mul(86_400)
        .ok_or_else(|| anyhow::anyhow!("Session duration overflow"))?;
    Ok(repo
        .issue_record(&identity, generation, now, user_agent, duration, extra)
        .await?)
}

pub(crate) fn user_agent(headers: &HeaderMap) -> &str {
    headers
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("Unknown browser")
}

/// `POST /auth/login/second-factor` `{"step", "code"|"recovery_code"|"assertion"}` (public):
/// the second sign-in step. A wrong proof counts toward the same blocks as a wrong password and
/// answers "Invalid login"; a step token dies after 5 minutes or 5 tries.
pub async fn second_step<C: RecordCodec, H: Host>(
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
    let limits = crate::RequestLimits::from_policy(&host.registration_policy()?)?;
    if !attempts
        .admit_with(&limits, crate::Admission::SecondFactor, client, "", now)
        .await
    {
        return Err(public(
            StatusCode::TOO_MANY_REQUESTS,
            "Try again in one minute",
        ));
    }
    let token = body["step"].as_str().unwrap_or_default();
    let rp = match body.get("assertion") {
        Some(_) => Some(crate::passkeys::Rp::of(headers, secure)?),
        None => None,
    };
    let proof = match &rp {
        Some(rp) => Proof::Passkey(Box::new(
            crate::passkeys::Assertion::read(&body["assertion"], rp).ok_or_else(unauthorized)?,
        )),
        None => Proof::from_body(body).ok_or_else(unauthorized)?,
    };
    let protection = crate::LoginProtection::from_policy(&host.registration_policy()?)?;
    let at = seconds(now);
    let _guard = host.gate().lock().await;
    let mut tx = repo
        .app_pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(anyhow::Error::from)?;
    let Some((user_id, bound)) = account_tokens::try_step(&mut tx, token, at).await? else {
        return Err(unauthorized());
    };
    // The counted try is kept whatever happens next.
    tx.commit().await.map_err(anyhow::Error::from)?;
    let account = repo
        .account_by_id(&user_id)
        .await?
        .ok_or_else(unauthorized)?;
    let username = account["username"].as_str().unwrap_or_default().to_owned();
    if let crate::LoginGate::Blocked { retry_after } = attempts
        .login_gate(&protection, client, &username, now)
        .await
    {
        return Err(public(
            StatusCode::TOO_MANY_REQUESTS,
            &format!("Too many failed sign-ins. Try again in {retry_after} seconds."),
        ));
    }
    let bound = repo.unseal(&bound)?;
    let mut tx = repo
        .app_pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(anyhow::Error::from)?;
    let current = repo.account_in(&mut tx, &user_id).await?;
    let usable = current["status"] == "active"
        && current["is_approved"] == true
        && current["generation"] == bound["generation"];
    let checked = match (&proof, &rp) {
        _ if !usable => None,
        (Proof::Passkey(assertion), Some(rp)) => repo
            .check_step_passkey(&mut tx, assertion, rp, &user_id, token, at)
            .await?
            .then_some(None),
        _ => repo.check_proof(&mut tx, &user_id, &proof, at).await?,
    };
    let Some(left) = checked else {
        // Kept: a passkey challenge stays used and a "possibly copied" mark stays.
        tx.commit().await.map_err(anyhow::Error::from)?;
        attempts
            .failed_login(&protection, client, &username, now)
            .await;
        return Err(unauthorized());
    };
    if account_tokens::consume(&mut tx, token, LOGIN_STEP, at)
        .await?
        .is_none()
    {
        return Err(unauthorized());
    }
    let mut queued = false;
    if let Some(left) = left {
        queued = repo.queue_code_used(&mut tx, &current, left, at).await?;
    }
    tx.commit().await.map_err(anyhow::Error::from)?;
    if queued {
        mail::wake();
    }
    attempts.successful_login(client, &username).await;
    repo.record_user_login(&user_id, now).await?;
    let generation = current["generation"].as_str().unwrap_or_default();
    let method = match proof {
        Proof::Code(_) => "totp",
        Proof::Recovery(_) => "recovery",
        Proof::Passkey(_) => "passkey",
    };
    let methods = json!({"methods": ["password", method], "authenticated_at": now});
    let session = issue_sign_in(
        repo,
        &current,
        generation,
        now,
        user_agent(headers),
        methods,
    )
    .await?;
    signed_in(session, json!({"user": username}), now, secure)
}

/// `POST /auth/reauth` `{"password", "code"?|"recovery_code"?}`: a fresh proof for this
/// sign-in, valid 10 minutes. An account with a second factor must give a code too.
pub async fn reauth<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    doc: &Value,
    body: &Value,
    now: u64,
) -> Api {
    let id = crate::email::person(doc)?;
    let limits = crate::RequestLimits::from_policy(&host.registration_policy()?)?;
    if !attempts
        .admit_with(
            &limits,
            crate::Admission::PasswordChange,
            std::net::Ipv4Addr::UNSPECIFIED.into(),
            id,
            now,
        )
        .await
    {
        return Err(public(
            StatusCode::TOO_MANY_REQUESTS,
            "Try again in one minute",
        ));
    }
    let account = repo.account_by_id(id).await?.ok_or_else(unauthorized)?;
    let typed = body["password"].as_str().unwrap_or_default();
    let valid = !typed.is_empty()
        && typed.len() <= 1024
        && crate::verify_password(
            account["password_hash"].as_str().unwrap_or("").into(),
            typed.to_owned(),
        )
        .await
        .map_err(|error| crate::api::password_error(error, "Password verification unavailable"))?;
    let refused = || public(StatusCode::FORBIDDEN, "Password or code is incorrect");
    if !valid {
        return Err(refused());
    }
    let at = seconds(now);
    let has_factor = crate::account_rows::has_second_factor(repo.app_pool, id).await?;
    let _guard = host.gate().lock().await;
    let mut tx = repo
        .app_pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(anyhow::Error::from)?;
    if has_factor {
        let proof = Proof::from_body(body).ok_or_else(refused)?;
        if repo.check_proof(&mut tx, id, &proof, at).await?.is_none() {
            return Err(refused());
        }
    }
    let key = doc["_auth_key"].as_str().unwrap_or_default();
    account_tokens::record_reauth(&mut tx, id, key, &repo.seal(&json!({}))?, at).await?;
    tx.commit().await.map_err(anyhow::Error::from)?;
    Ok(Json(json!({"ok": true, "minutes": 10})))
}

/// `POST /auth/reauth`: a fresh proof with a passkey assertion when the body carries one,
/// otherwise with the password (and a code when the account has a second factor).
#[allow(clippy::too_many_arguments)]
pub async fn reauth_any<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    doc: &Value,
    headers: &HeaderMap,
    body: &Value,
    secure: bool,
    now: u64,
) -> Api {
    if body.get("assertion").is_some() {
        crate::passkeys::reauth(repo, host, attempts, doc, headers, body, secure, now).await
    } else {
        reauth(repo, host, attempts, doc, body, now).await
    }
}

/// Refuse a sign-in-method change without a proof from the last 10 minutes for this sign-in.
pub(crate) async fn fresh<C: RecordCodec>(
    repo: &Repository<'_, C>,
    doc: &Value,
    id: &str,
    now: u64,
) -> Result<(), Error> {
    let key = doc["_auth_key"].as_str().unwrap_or_default();
    if account_tokens::reauth_fresh(repo.app_pool, id, key, seconds(now)).await? {
        Ok(())
    } else {
        Err(public(StatusCode::FORBIDDEN, REAUTH_REQUIRED))
    }
}

/// `GET /auth/second-factors`: authenticator on or off and recovery codes left.
pub async fn summary<C: RecordCodec>(repo: &Repository<'_, C>, doc: &Value) -> Api {
    let id = crate::email::person(doc)?;
    Ok(Json(repo.second_factor_summary(id).await?))
}

/// `POST /auth/totp/setup` (re-authenticated): a new pending secret, returned once as text and
/// as an `otpauth://` link; it becomes active only with a correct code within 10 minutes.
pub async fn totp_setup<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    doc: &Value,
    now: u64,
) -> Api {
    let id = crate::email::person(doc)?;
    fresh(repo, doc, id, now).await?;
    let secret = factors::new_secret();
    let (text, link) = factors::presentation(&secret)?;
    let _guard = host.gate().lock().await;
    let mut tx = repo
        .app_pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(anyhow::Error::from)?;
    let mut value = repo.factors_in(&mut tx, id).await?;
    if factors::enabled(&value) {
        return Err(public(
            StatusCode::CONFLICT,
            "The authenticator is already on",
        ));
    }
    value["pending"] = json!({"secret": secret, "until": seconds(now) + PENDING_SECONDS});
    factors::write(&mut tx, id, &repo.seal(&value)?).await?;
    tx.commit().await.map_err(anyhow::Error::from)?;
    Ok(Json(json!({"key": text, "link": link, "minutes": 10})))
}

/// `POST /auth/totp/enable` `{"code"}`: turn the pending authenticator on with one current
/// code; makes the 10 recovery codes (shown once), ends every other sign-in and re-issues this
/// one.
pub async fn totp_enable<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    doc: &Value,
    headers: &HeaderMap,
    body: &Value,
    secure: bool,
    now: u64,
) -> Result<Response, Error> {
    let id = crate::email::person(doc)?;
    let code = body["code"].as_str().unwrap_or_default().trim();
    let at = seconds(now);
    let _guard = host.gate().lock().await;
    let mut tx = repo
        .app_pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(anyhow::Error::from)?;
    let mut value = repo.factors_in(&mut tx, id).await?;
    let pending = value["pending"]["secret"].as_str().map(str::to_owned);
    let live = value["pending"]["until"]
        .as_i64()
        .is_some_and(|until| until > at);
    let step = match (&pending, live) {
        (Some(secret), true) => factors::accepted_step(secret, code, at, None)?,
        _ => None,
    };
    let (Some(secret), Some(step)) = (pending, step) else {
        return Err(public(
            StatusCode::FORBIDDEN,
            "That code is not right; try the newest one",
        ));
    };
    let (shown, kept) = factors::new_recovery_codes();
    value = json!({"totp": {"secret": secret, "enabled_at": at, "last_step": step},
        "recovery": kept});
    factors::write(&mut tx, id, &repo.seal(&value)?).await?;
    let generation = repo
        .new_generation_in(&mut tx, id, "authenticator_enabled")
        .await?;
    let account = repo.account_in(&mut tx, id).await?;
    tx.commit().await.map_err(anyhow::Error::from)?;
    let session = issue_sign_in(
        repo,
        &account,
        &generation,
        now,
        user_agent(headers),
        json!({}),
    )
    .await?;
    signed_in(
        session,
        json!({"ok": true, "recovery_codes": shown}),
        now,
        secure,
    )
}

/// `DELETE /auth/totp` (re-authenticated): turn the authenticator off and drop its recovery
/// codes; ends every other sign-in and re-issues this one.
pub async fn totp_disable<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    doc: &Value,
    headers: &HeaderMap,
    secure: bool,
    now: u64,
) -> Result<Response, Error> {
    let id = crate::email::person(doc)?;
    fresh(repo, doc, id, now).await?;
    let _guard = host.gate().lock().await;
    let mut tx = repo
        .app_pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(anyhow::Error::from)?;
    factors::remove(&mut tx, id).await?;
    let generation = repo
        .new_generation_in(&mut tx, id, "authenticator_disabled")
        .await?;
    let account = repo.account_in(&mut tx, id).await?;
    tx.commit().await.map_err(anyhow::Error::from)?;
    let session = issue_sign_in(
        repo,
        &account,
        &generation,
        now,
        user_agent(headers),
        json!({}),
    )
    .await?;
    signed_in(session, json!({"ok": true}), now, secure)
}

/// `POST /auth/recovery-codes` (re-authenticated): replace every recovery code (shown once);
/// ends every other sign-in and re-issues this one.
pub async fn new_recovery_codes<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    doc: &Value,
    headers: &HeaderMap,
    secure: bool,
    now: u64,
) -> Result<Response, Error> {
    let id = crate::email::person(doc)?;
    fresh(repo, doc, id, now).await?;
    let _guard = host.gate().lock().await;
    let mut tx = repo
        .app_pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(anyhow::Error::from)?;
    let mut value = repo.factors_in(&mut tx, id).await?;
    if !factors::enabled(&value) {
        return Err(public(
            StatusCode::CONFLICT,
            "Turn on the authenticator first",
        ));
    }
    let (shown, kept) = factors::new_recovery_codes();
    value["recovery"] = json!(kept);
    factors::write(&mut tx, id, &repo.seal(&value)?).await?;
    let generation = repo
        .new_generation_in(&mut tx, id, "recovery_codes_replaced")
        .await?;
    let account = repo.account_in(&mut tx, id).await?;
    tx.commit().await.map_err(anyhow::Error::from)?;
    let session = issue_sign_in(
        repo,
        &account,
        &generation,
        now,
        user_agent(headers),
        json!({}),
    )
    .await?;
    signed_in(
        session,
        json!({"ok": true, "recovery_codes": shown}),
        now,
        secure,
    )
}

/// `GET /admin/access/accounts/{id}/second-factors`: on or off and codes left (no secret).
pub async fn admin_summary<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    identity: &Value,
    id: &str,
) -> Api {
    host.administrator(identity).await?;
    Ok(Json(repo.second_factor_summary(id).await?))
}

/// `DELETE /admin/access/accounts/{id}/second-factors`: remove a user's second factors after
/// the administrator confirmed who they are outside the app; every sign-in of that account ends.
pub async fn admin_remove<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    identity: &Value,
    id: &str,
) -> Api {
    host.administrator(identity).await?;
    repo.account_by_id(id)
        .await?
        .ok_or_else(|| public(StatusCode::NOT_FOUND, "Account not found"))?;
    let _guard = host.gate().lock().await;
    repo.remove_second_factors(id).await?;
    Ok(Json(json!({"ok": true})))
}
