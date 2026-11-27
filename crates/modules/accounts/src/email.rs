//! A person's email address and its verification by a mailed link.
//!
//! The address is stored in the sealed account record (`email`, `email_verified_at`) only once
//! a link sent to it is opened; its keyed lookup value is the plain, unique `email_lookup`
//! column, so one verified address belongs to one account. Every answer is the same whatever
//! the facts (whether the address is taken, whether a cap held the mail back), and mail is
//! only queued, never sent inside a request. Mails carry fixed text and the link, nothing an
//! account typed. Only people may use these routes: guests, test accounts, widgets and agent
//! browsers are refused.
use axum::{http::StatusCode, Json};
use serde_json::{json, Value};
use sqlx::Row;
use webagent_notifications::mail::{self, outbox, Settings};

use crate::account_tokens::{self, VERIFY_EMAIL};
use crate::api::{Api, Error, Host};
use crate::{LoginAttempts, RecordCodec, Repository};

/// The one answer to every link that cannot be used.
pub const LINK_REFUSED: &str = "This link is no longer valid. Ask for a new one.";
const VERIFY_LIFE_SECONDS: i64 = 24 * 60 * 60;

fn public(status: StatusCode, message: &str) -> Error {
    Error::Public(status, message.into())
}

/// The signed-in person's account id; guests, test personas, widgets and agent browsers are
/// refused (the route table already keeps widgets and agent browsers out).
pub(crate) fn person(doc: &Value) -> Result<&str, Error> {
    if doc["_role"] == "guest" {
        return Err(public(StatusCode::FORBIDDEN, "Register an account first"));
    }
    if doc["_credential"] != "person" {
        return Err(public(
            StatusCode::FORBIDDEN,
            "This sign-in cannot change the account's email address",
        ));
    }
    doc["_user_id"]
        .as_str()
        .ok_or_else(|| public(StatusCode::UNAUTHORIZED, "Sign in required"))
}

/// The live mail settings when mail is set up; otherwise the one "not set up" refusal.
fn mail_settings() -> Result<Settings, Error> {
    Settings::live()
        .ok()
        .filter(Settings::configured)
        .ok_or_else(|| public(StatusCode::CONFLICT, mail::NOT_SET_UP))
}

/// `a…@example.com`: the first character of the local part and the whole domain.
#[must_use]
pub fn mask(address: &str) -> String {
    match address.split_once('@') {
        Some((local, domain)) => {
            format!("{}…@{domain}", local.chars().next().unwrap_or('?'))
        }
        None => "…".into(),
    }
}

fn now_seconds(now: u64) -> i64 {
    i64::try_from(now).unwrap_or(i64::MAX)
}

async fn admit(
    attempts: &LoginAttempts,
    host: &impl Host,
    request: crate::AdmissionContext,
    user: &str,
) -> Result<(), Error> {
    let limits = crate::RequestLimits::from_policy(&host.registration_policy()?)?;
    if attempts
        .admit_with(
            &limits,
            crate::Admission::Email,
            request.client,
            user,
            request.now,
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

/// What a person asked for, with no way to tell which case happened.
fn sent(address: &str) -> Value {
    json!({"ok": true, "message": format!("We sent a link to {address}. It works for 24 hours.")})
}

impl<C: RecordCodec> Repository<'_, C> {
    /// Ask to use `address` for `user_id`: queue a verification link to it, or, when another
    /// account already holds it, a mail saying so (no link). Held back silently once the
    /// account's or the address's cap is reached. One write transaction; the answer is the same
    /// in every case.
    pub async fn request_email_verification(
        &self,
        settings: &Settings,
        user_id: &str,
        address: &str,
        now: i64,
    ) -> anyhow::Result<()> {
        let key = self.address_lookup_key().await?;
        let lookup = crate::address_lookup::lookup_with(&key, address);
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT value FROM user_accounts WHERE user_id=?")
            .bind(user_id)
            .fetch_one(&mut *tx)
            .await?;
        let account = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        let owner = crate::account_rows::user_for_email(&mut tx, &lookup).await?;
        let limits = settings.limits;
        let hour =
            account_tokens::issued_since(&mut tx, user_id, VERIFY_EMAIL, now - 3_600).await?;
        let day =
            account_tokens::issued_since(&mut tx, user_id, VERIFY_EMAIL, now - 86_400).await?;
        if hour >= limits.verification_per_account_per_hour
            || day >= limits.verification_per_account_per_day
        {
            return Ok(());
        }
        let (kind, message) = if owner.as_deref().is_some_and(|owner| owner != user_id) {
            ("address_in_use", mail::address_in_use_message(address))
        } else {
            let bound = self.seal(&json!({"address": address,
                "generation": account["generation"]}))?;
            let token = account_tokens::issue(
                &mut tx,
                user_id,
                VERIFY_EMAIL,
                Some(&lookup),
                &bound,
                now,
                VERIFY_LIFE_SECONDS,
            )
            .await?;
            let link = format!("{}/app#verify={token}", settings.app_url);
            ("verify_email", mail::verify_message(address, &link))
        };
        let queued = outbox::queue(
            &mut tx,
            &limits,
            outbox::NewMail {
                user_id,
                kind,
                to_lookup: &lookup,
                expires_at: now + VERIFY_LIFE_SECONDS,
                content: self.seal(&message.to_value())?,
            },
            now,
        )
        .await?;
        tx.commit().await?;
        if queued == outbox::Queued::Queued {
            mail::wake();
        }
        Ok(())
    }

    /// Use a verification link: on success the account's verified address is the one the
    /// link was sent to (`auth_epoch` +1, generation unchanged, sign-ins continue) and the old
    /// address, if any, is told. `false` for every refusal; nothing changes then.
    pub async fn verify_email(
        &self,
        settings: &Settings,
        token: &str,
        now: i64,
    ) -> anyhow::Result<bool> {
        let key = self.address_lookup_key().await?;
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        let Some((user_id, bound)) =
            account_tokens::consume(&mut tx, token, VERIFY_EMAIL, now).await?
        else {
            return Ok(false);
        };
        let bound = self.unseal(&bound)?;
        let Some(address) = bound["address"]
            .as_str()
            .filter(|address| mail::valid_address(address))
        else {
            return Ok(false);
        };
        let row = sqlx::query("SELECT value FROM user_accounts WHERE user_id=?")
            .bind(&user_id)
            .fetch_optional(&mut *tx)
            .await?;
        let Some(row) = row else {
            return Ok(false);
        };
        let mut account = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        let usable = account["status"] == "active"
            && account["is_approved"] == true
            && account["role"] != "guest"
            && !crate::is_test_account(&account)
            && account["generation"] == bound["generation"];
        let lookup = crate::address_lookup::lookup_with(&key, address);
        let owner = crate::account_rows::user_for_email(&mut tx, &lookup).await?;
        if !usable || owner.as_deref().is_some_and(|owner| owner != user_id) {
            return Ok(false);
        }
        let old = account["email"]
            .as_str()
            .filter(|old| {
                account["email_verified_at"].is_i64() && !old.eq_ignore_ascii_case(address)
            })
            .map(str::to_owned);
        account["email"] = json!(address);
        account["email_verified_at"] = json!(now);
        crate::account_rows::set_email(&mut tx, &user_id, &self.seal(&account)?, Some(&lookup))
            .await?;
        account_tokens::retire(&mut tx, &user_id, VERIFY_EMAIL, now).await?;
        let mut queued = false;
        if let Some(old) = old {
            let message = mail::address_changed_message(&old);
            queued = outbox::queue(
                &mut tx,
                &settings.limits,
                outbox::NewMail {
                    user_id: &user_id,
                    kind: "address_changed",
                    to_lookup: &crate::address_lookup::lookup_with(&key, &old),
                    expires_at: now + VERIFY_LIFE_SECONDS,
                    content: self.seal(&message.to_value())?,
                },
                now,
            )
            .await?
                == outbox::Queued::Queued;
        }
        crate::repository::audit(
            &mut tx,
            self,
            "email_verified",
            &json!({"user_id": user_id}),
        )
        .await?;
        tx.commit().await?;
        if queued {
            mail::wake();
        }
        Ok(true)
    }

    /// Remove the verified address and any waiting link (`auth_epoch` +1).
    pub async fn remove_email(&self, user_id: &str, now: i64) -> anyhow::Result<()> {
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT value FROM user_accounts WHERE user_id=?")
            .bind(user_id)
            .fetch_one(&mut *tx)
            .await?;
        let mut account = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        if let Some(record) = account.as_object_mut() {
            record.remove("email");
            record.remove("email_verified_at");
        }
        crate::account_rows::set_email(&mut tx, user_id, &self.seal(&account)?, None).await?;
        account_tokens::retire(&mut tx, user_id, VERIFY_EMAIL, now).await?;
        crate::repository::audit(&mut tx, self, "email_removed", &json!({"user_id": user_id}))
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The address a link is waiting on, if any.
    async fn pending_email(&self, user_id: &str, now: i64) -> anyhow::Result<Option<String>> {
        let Some(bound) =
            account_tokens::pending(self.app_pool, user_id, VERIFY_EMAIL, now).await?
        else {
            return Ok(None);
        };
        Ok(self.unseal(&bound)?["address"].as_str().map(str::to_owned))
    }
}

/// `GET /auth/email`: the verified address, when it was verified, and the address a link is
/// waiting on (masked).
pub async fn view<C: RecordCodec>(repo: &Repository<'_, C>, doc: &Value, now: u64) -> Api {
    let id = person(doc)?;
    let account = repo
        .account_by_id(id)
        .await?
        .ok_or_else(|| public(StatusCode::UNAUTHORIZED, "Sign in required"))?;
    let verified = account["email_verified_at"].is_i64();
    let pending = repo.pending_email(id, now_seconds(now)).await?;
    Ok(Json(json!({
        "mail_set_up": Settings::live().ok().is_some_and(|s| s.configured()),
        "email": if verified { account["email"].clone() } else { Value::Null },
        "verified_at": account["email_verified_at"],
        "pending": pending.as_deref().map(mask),
    })))
}

/// The current password check for a change to an account that has a verified address.
async fn current_password<H: Host>(
    host: &H,
    attempts: &LoginAttempts,
    account: &Value,
    body: &Value,
    user: &str,
    now: u64,
) -> Result<(), Error> {
    let limits = crate::RequestLimits::from_policy(&host.registration_policy()?)?;
    if !attempts
        .admit_with(
            &limits,
            crate::Admission::PasswordChange,
            std::net::Ipv4Addr::UNSPECIFIED.into(),
            user,
            now,
        )
        .await
    {
        return Err(public(
            StatusCode::TOO_MANY_REQUESTS,
            "Try again in one minute",
        ));
    }
    let typed = body["current_password"]
        .as_str()
        .filter(|typed| !typed.is_empty() && typed.len() <= 1024)
        .ok_or_else(|| {
            public(
                StatusCode::FORBIDDEN,
                "Enter your current password to change a confirmed address",
            )
        })?;
    let valid = crate::verify_password(
        account["password_hash"].as_str().unwrap_or("").into(),
        typed.to_owned(),
    )
    .await
    .map_err(|error| crate::api::password_error(error, "Password verification unavailable"))?;
    if valid {
        Ok(())
    } else {
        Err(public(
            StatusCode::FORBIDDEN,
            "Current password is incorrect",
        ))
    }
}

/// `PUT /auth/email` `{"email", "current_password"?}`: send a verification link to a new
/// address. An account with a confirmed address must give its current password.
pub async fn request<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    doc: &Value,
    body: &Value,
    request: crate::AdmissionContext,
) -> Api {
    request_in(repo, host, attempts, doc, body, request, mail_settings).await
}

/// [`request`] with the mail settings supplied (tests pass set-up settings).
pub(crate) async fn request_in<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    doc: &Value,
    body: &Value,
    request: crate::AdmissionContext,
    settings: fn() -> Result<Settings, Error>,
) -> Api {
    let id = person(doc)?;
    let settings = settings()?;
    admit(attempts, host, request, id).await?;
    let address = body["email"]
        .as_str()
        .map(str::trim)
        .filter(|address| mail::valid_address(address))
        .ok_or_else(|| public(StatusCode::BAD_REQUEST, "Enter one email address"))?;
    let account = repo
        .account_by_id(id)
        .await?
        .ok_or_else(|| public(StatusCode::UNAUTHORIZED, "Sign in required"))?;
    if crate::is_test_account(&account) {
        return Err(public(
            StatusCode::FORBIDDEN,
            crate::TEST_ACCOUNT_NO_PASSWORD,
        ));
    }
    if account["email_verified_at"].is_i64() {
        if account["email"]
            .as_str()
            .is_some_and(|current| current.eq_ignore_ascii_case(address))
        {
            return Err(public(
                StatusCode::BAD_REQUEST,
                "This is already your address",
            ));
        }
        current_password(host, attempts, &account, body, id, request.now).await?;
    }
    repo.request_email_verification(&settings, id, address, now_seconds(request.now))
        .await?;
    Ok(Json(sent(address)))
}

/// `POST /auth/email/resend`: a new link to the address a link is waiting on.
pub async fn resend<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    doc: &Value,
    request: crate::AdmissionContext,
) -> Api {
    let id = person(doc)?;
    let settings = mail_settings()?;
    admit(attempts, host, request, id).await?;
    let now = now_seconds(request.now);
    let address = repo.pending_email(id, now).await?.ok_or_else(|| {
        public(
            StatusCode::CONFLICT,
            "No address is waiting for confirmation",
        )
    })?;
    repo.request_email_verification(&settings, id, &address, now)
        .await?;
    Ok(Json(sent(&address)))
}

/// `DELETE /auth/email` `{"current_password"}`: remove the address. Refused while the account
/// has a paid plan or billing record (receipts and disputes need it).
pub async fn remove<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    doc: &Value,
    body: &Value,
    now: u64,
) -> Api {
    let id = person(doc)?;
    let account = repo
        .account_by_id(id)
        .await?
        .ok_or_else(|| public(StatusCode::UNAUTHORIZED, "Sign in required"))?;
    if !account["paid"].is_null() {
        return Err(public(
            StatusCode::CONFLICT,
            "An account with a paid plan keeps its email address",
        ));
    }
    current_password(host, attempts, &account, body, id, now).await?;
    let _guard = host.gate().lock().await;
    repo.remove_email(id, now_seconds(now)).await?;
    Ok(Json(json!({"ok": true})))
}

/// `POST /auth/email/verify` `{"token"}` (public: the link may open in another browser).
/// Every refusal gives [`LINK_REFUSED`].
pub async fn verify<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    headers: &axum::http::HeaderMap,
    body: &Value,
    secure: bool,
    request: crate::AdmissionContext,
) -> Api {
    crate::authentication_api::origin(headers, secure)?;
    admit(attempts, host, request, "").await?;
    let refused = || public(StatusCode::BAD_REQUEST, LINK_REFUSED);
    let settings = mail_settings().map_err(|_| refused())?;
    let token = body["token"].as_str().ok_or_else(refused)?;
    let _guard = host.gate().lock().await;
    if repo
        .verify_email(&settings, token, now_seconds(request.now))
        .await
        .unwrap_or(false)
    {
        Ok(Json(
            json!({"ok": true, "message": "Your email address is confirmed."}),
        ))
    } else {
        Err(refused())
    }
}

/// `GET /admin/access/accounts/{id}/email`: the full address for an administrator, recorded
/// as an event (the Users page shows it masked until then).
pub async fn admin_show<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    identity: &Value,
    id: &str,
) -> Api {
    host.administrator(identity).await?;
    let account = repo
        .account_by_id(id)
        .await?
        .ok_or_else(|| public(StatusCode::NOT_FOUND, "Account not found"))?;
    let email = account["email_verified_at"]
        .is_i64()
        .then(|| account["email"].clone())
        .unwrap_or(Value::Null);
    let mut tx = repo.app_pool.begin().await.map_err(anyhow::Error::from)?;
    crate::repository::audit(
        &mut tx,
        repo,
        "email_shown",
        &json!({"user_id": id, "by": identity["_user_id"]}),
    )
    .await?;
    tx.commit().await.map_err(anyhow::Error::from)?;
    Ok(Json(json!({"email": email})))
}

/// The administrator's view of an account's address: verified or not, and masked.
#[must_use]
pub fn admin_summary(account: &Value) -> Value {
    let verified = account["email_verified_at"].is_i64();
    json!({
        "verified": verified,
        "masked": if verified { account["email"].as_str().map(mask) } else { None },
    })
}
