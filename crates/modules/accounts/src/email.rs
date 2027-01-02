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
use crate::sign_in_changes::{announce, Change};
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

/// The key of the sign-in record a request came with, which a verification link is bound to.
pub(crate) fn sign_in(doc: &Value) -> Option<&str> {
    doc["_auth_key"]
        .as_str()
        .filter(|key| key.starts_with("auth:"))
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
    json!({"ok": true, "message": format!("We sent a link to {address}. It works for 24 hours, as long as you stay signed in where you asked for it.")})
}

impl<C: RecordCodec> Repository<'_, C> {
    /// Ask to use `address` for `user_id`: queue a verification link to it, or, when another
    /// account already holds it, a mail saying so (no link). Either way a link is issued and
    /// waits on the address, so the account page, "Send the link again" and the per-account
    /// counts are the same whether or not the address is taken; the one issued for a taken
    /// address is never mailed, and [`Self::verify_email`] would refuse it anyway. `sign_in`,
    /// the asking sign-in record's key, binds the link: it stops working when that sign-in
    /// ends. Held back silently once the account's or the address's cap is reached. One write
    /// transaction; the answer is the same in every case.
    pub async fn request_email_verification(
        &self,
        settings: &Settings,
        user_id: &str,
        sign_in: Option<&str>,
        address: &str,
        now: i64,
    ) -> anyhow::Result<()> {
        let key = self.address_lookup_key().await?;
        let lookup = crate::address_lookup::lookup_with(&key, address);
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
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
        let in_use = owner.as_deref().is_some_and(|owner| owner != user_id);
        let kind = if in_use {
            "address_in_use"
        } else {
            "verify_email"
        };
        // A mail that would be held must not retire a link that still works for this address.
        if !crate::mail_stage::admits(&mut tx, &limits, kind, &lookup, now).await? {
            let waiting = self.waiting_link(&mut tx, user_id, now).await?;
            if waiting.is_some_and(|link| link.alive && link.address.eq_ignore_ascii_case(address))
            {
                return Ok(());
            }
        }
        let bound = self.seal(&json!({"address": address,
            "generation": account["generation"], "sign_in": sign_in}))?;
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
        let message = if in_use {
            mail::address_in_use_message(address)
        } else {
            let link = format!(
                "{}/app#verify={}",
                settings.app_url,
                self.with_group(&token)
            );
            mail::verify_message(address, &link)
        };
        let queued = self
            .store_mail(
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
        Ok(self
            .verify_email_change(settings, token, now)
            .await?
            .is_some())
    }

    /// [`Self::verify_email`], answering the account and whether its address was added or
    /// changed (for the Notifications page entry).
    pub(crate) async fn verify_email_change(
        &self,
        settings: &Settings,
        token: &str,
        now: i64,
    ) -> anyhow::Result<Option<(String, Change)>> {
        let key = self.address_lookup_key().await?;
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let Some((user_id, bound)) =
            account_tokens::consume(&mut tx, self.own_secret(token), VERIFY_EMAIL, now).await?
        else {
            return Ok(None);
        };
        let bound = self.unseal(&bound)?;
        let Some(address) = bound["address"]
            .as_str()
            .filter(|address| mail::valid_address(address))
        else {
            return Ok(None);
        };
        let row = sqlx::query("SELECT value FROM user_accounts WHERE user_id=?")
            .bind(&user_id)
            .fetch_optional(&mut *tx)
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let mut account = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        // The sign-in that asked must still be valid (links without one are refused).
        let asked_by = self
            .sign_in_alive(&mut tx, bound["sign_in"].as_str(), now)
            .await?;
        let usable = account["status"] == "active"
            && account["is_approved"] == true
            && account["role"] != "guest"
            && !crate::is_test_account(&account)
            && account["generation"] == bound["generation"]
            && asked_by;
        let lookup = crate::address_lookup::lookup_with(&key, address);
        let owner = crate::account_rows::user_for_email(&mut tx, &lookup).await?;
        if !usable || owner.as_deref().is_some_and(|owner| owner != user_id) {
            return Ok(None);
        }
        let change = if account["email_verified_at"].is_i64() {
            Change::AddressChanged
        } else {
            Change::AddressAdded
        };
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
            queued = self
                .store_mail(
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
        Ok(Some((user_id, change)))
    }

    /// The account's verified address, lower case, when it has one and is active; `None` for
    /// guests, unverified and inactive accounts. Read by the Shop's order look-up, which compares
    /// it with an order's address on the server and never shows it (docs/shop.md).
    pub async fn verified_email(&self, user_id: &str) -> anyhow::Result<Option<String>> {
        let Some(account) = self.account_by_id(user_id).await? else {
            return Ok(None);
        };
        let usable = account["email_verified_at"].is_i64()
            && account["status"].as_str().unwrap_or("active") == "active";
        Ok(account["email"]
            .as_str()
            .filter(|_| usable)
            .map(|email| email.trim().to_lowercase()))
    }

    /// Remove the verified address and any waiting link (`auth_epoch` +1). The removed
    /// address is warned first, in the same transaction. True when there was one.
    pub async fn remove_email(&self, user_id: &str, now: i64) -> anyhow::Result<bool> {
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT value FROM user_accounts WHERE user_id=?")
            .bind(user_id)
            .fetch_one(&mut *tx)
            .await?;
        let mut account = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        let had = account["email_verified_at"].is_i64();
        self.queue_warning(
            &mut tx,
            &account,
            "address_changed",
            mail::address_removed_message,
            now,
        )
        .await?;
        if let Some(record) = account.as_object_mut() {
            record.remove("email");
            record.remove("email_verified_at");
        }
        crate::account_rows::set_email(&mut tx, user_id, &self.seal(&account)?, None).await?;
        account_tokens::retire(&mut tx, user_id, VERIFY_EMAIL, now).await?;
        crate::repository::audit(&mut tx, self, "email_removed", &json!({"user_id": user_id}))
            .await?;
        tx.commit().await?;
        Ok(had)
    }

    /// Whether the sign-in record `key` still exists and has not run out at `now`.
    async fn sign_in_alive(
        &self,
        conn: &mut sqlx::SqliteConnection,
        key: Option<&str>,
        now: i64,
    ) -> anyhow::Result<bool> {
        let Some(key) = key.filter(|key| key.starts_with("auth:")) else {
            return Ok(false);
        };
        let blob: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(key)
            .fetch_optional(conn)
            .await?;
        let Some(blob) = blob else {
            return Ok(false);
        };
        let ends = self.unseal(&blob)?["expires"].as_i64().unwrap_or(0);
        Ok(ends > now)
    }

    /// The newest link waiting for confirmation, if any: its address, the sign-in that asked
    /// for it and whether that sign-in still lasts (the link works only then).
    async fn waiting_link(
        &self,
        conn: &mut sqlx::SqliteConnection,
        user_id: &str,
        now: i64,
    ) -> anyhow::Result<Option<Waiting>> {
        let bound: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT value FROM account_tokens WHERE user_id=? AND purpose=? AND used_at IS NULL \
             AND expires_at>? ORDER BY created_at DESC LIMIT 1",
        )
        .bind(user_id)
        .bind(VERIFY_EMAIL)
        .bind(now)
        .fetch_optional(&mut *conn)
        .await?;
        let Some(bound) = bound else {
            return Ok(None);
        };
        let bound = self.unseal(&bound)?;
        let Some(address) = bound["address"].as_str().map(str::to_owned) else {
            return Ok(None);
        };
        let sign_in = bound["sign_in"].as_str().map(str::to_owned);
        // Opening the link also needs the account's generation unchanged (a new passkey or
        // authenticator changes it), so a link from an older generation has ended too.
        let current: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT value FROM user_accounts WHERE user_id=?")
                .bind(user_id)
                .fetch_optional(&mut *conn)
                .await?;
        let same_generation = match current {
            Some(sealed) => self.unseal(&sealed)?["generation"] == bound["generation"],
            None => false,
        };
        let alive = same_generation && self.sign_in_alive(conn, sign_in.as_deref(), now).await?;
        Ok(Some(Waiting {
            address,
            sign_in,
            alive,
        }))
    }

    async fn waiting(&self, user_id: &str, now: i64) -> anyhow::Result<Option<Waiting>> {
        let mut conn = self.accounts.acquire().await?;
        self.waiting_link(&mut conn, user_id, now).await
    }
}

/// A verification link waiting on an address.
struct Waiting {
    address: String,
    sign_in: Option<String>,
    alive: bool,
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
    let waiting = repo.waiting(id, now_seconds(now)).await?;
    // A link whose sign-in ended no longer works: the page offers to send it again. `here`:
    // this sign-in asked for the waiting link (it ends with this sign-in, not another).
    let here = waiting
        .as_ref()
        .is_some_and(|link| link.alive && link.sign_in.as_deref() == sign_in(doc));
    let (pending, ended) = match &waiting {
        Some(link) if link.alive => (Some(mask(&link.address)), None),
        Some(link) => (None, Some(mask(&link.address))),
        None => (None, None),
    };
    Ok(Json(json!({
        "mail_set_up": Settings::live().ok().is_some_and(|s| s.configured()),
        "email": if verified { account["email"].clone() } else { Value::Null },
        "verified_at": account["email_verified_at"],
        "pending": pending,
        "ended": ended,
        "here": here,
    })))
}

/// The current password check for a change to the account's address.
#[allow(clippy::too_many_arguments)]
async fn current_password<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    doc: &Value,
    account: &Value,
    body: &Value,
    user: &str,
    now: u64,
) -> Result<(), Error> {
    // A paused sign-in is refused before it uses the allowance all the account's sign-ins share.
    crate::second_factor::recheck_open(repo, doc, user, now).await?;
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
        .ok_or_else(|| public(StatusCode::FORBIDDEN, "Enter your current password"))?;
    crate::second_factor::recheck_password(
        repo,
        host,
        attempts,
        doc,
        account,
        typed,
        "Current password is incorrect",
        now,
    )
    .await
}

/// The refusal of a change made without the current password or a fresh proof.
pub const CONFIRM_FIRST: &str = "Enter your current password, or confirm with a passkey";

/// A change only the person may make (an address, a new username): the current password in
/// `body` (`current_password`), or, without one, a proof of this sign-in from the last 10
/// minutes (`POST /auth/reauth`, which takes a passkey). Every person account has a password
/// (sign-up and guest upgrade set one), so the password path is always open.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn confirmed<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    doc: &Value,
    account: &Value,
    body: &Value,
    user: &str,
    now: u64,
) -> Result<(), Error> {
    if body.get("current_password").is_some() {
        return current_password(repo, host, attempts, doc, account, body, user, now).await;
    }
    match crate::second_factor::fresh(repo, doc, user, now).await {
        Err(Error::Public(status, _)) if status == StatusCode::FORBIDDEN => {
            Err(public(StatusCode::FORBIDDEN, CONFIRM_FIRST))
        }
        other => other,
    }
}

/// The refusal of a change to a confirmed address on an account with a passkey or an
/// authenticator, without a fresh proof.
pub const CONFIRM_BOTH: &str =
    "Confirm it is you with your passkey or code, then enter your current password";

/// A change to a confirmed address, or its removal: the current password in this request and,
/// when the account has a passkey or an authenticator, also a proof of this sign-in from the
/// last 10 minutes.
#[allow(clippy::too_many_arguments)]
async fn confirmed_strictly<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    doc: &Value,
    account: &Value,
    body: &Value,
    user: &str,
    now: u64,
) -> Result<(), Error> {
    if crate::account_rows::has_second_factor(repo.accounts, user).await? {
        match crate::second_factor::fresh(repo, doc, user, now).await {
            Err(Error::Public(status, _)) if status == StatusCode::FORBIDDEN => {
                return Err(public(StatusCode::FORBIDDEN, CONFIRM_BOTH));
            }
            other => other?,
        }
    }
    current_password(repo, host, attempts, doc, account, body, user, now).await
}

/// The check a change of address needs: [`confirmed_strictly`] while the account has a
/// confirmed address, otherwise [`confirmed`].
#[allow(clippy::too_many_arguments)]
async fn confirmed_for_address<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    doc: &Value,
    account: &Value,
    body: &Value,
    user: &str,
    now: u64,
) -> Result<(), Error> {
    if account["email_verified_at"].is_i64() {
        confirmed_strictly(repo, host, attempts, doc, account, body, user, now).await
    } else {
        confirmed(repo, host, attempts, doc, account, body, user, now).await
    }
}

/// `PUT /auth/email` `{"email", "current_password"?}`: send a verification link to an
/// address. The first address needs the current password or a fresh proof ([`confirmed`]); a
/// confirmed address changes only as [`confirmed_strictly`] allows. The link works only while
/// the sign-in that asked for it lasts.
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
    }
    confirmed_for_address(repo, host, attempts, doc, &account, body, id, request.now).await?;
    repo.request_email_verification(
        &settings,
        id,
        sign_in(doc),
        address,
        now_seconds(request.now),
    )
    .await?;
    Ok(Json(sent(address)))
}

/// `POST /auth/email/resend` `{"current_password"?}`: a new link to the address a link is
/// waiting on. Without a proof only when this sign-in asked for the waiting link; otherwise the
/// same check as a new address. A mail that would be held leaves a working link as it is.
pub async fn resend<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    doc: &Value,
    body: &Value,
    request: crate::AdmissionContext,
) -> Api {
    resend_in(repo, host, attempts, doc, body, request, mail_settings).await
}

/// [`resend`] with the mail settings supplied (tests pass set-up settings).
pub(crate) async fn resend_in<C: RecordCodec, H: Host>(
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
    let now = now_seconds(request.now);
    let link = repo.waiting(id, now).await?.ok_or_else(|| {
        public(
            StatusCode::CONFLICT,
            "No address is waiting for confirmation",
        )
    })?;
    if !link.alive || link.sign_in.as_deref() != sign_in(doc) {
        let account = repo
            .account_by_id(id)
            .await?
            .ok_or_else(|| public(StatusCode::UNAUTHORIZED, "Sign in required"))?;
        confirmed_for_address(repo, host, attempts, doc, &account, body, id, request.now).await?;
    }
    repo.request_email_verification(&settings, id, sign_in(doc), &link.address, now)
        .await?;
    Ok(Json(sent(&link.address)))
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
    confirmed_strictly(repo, host, attempts, doc, &account, body, id, now).await?;
    let _guard = host.gate().lock().await;
    if repo.remove_email(id, now_seconds(now)).await? {
        announce(host, id, Change::AddressRemoved).await;
    }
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
    let settings = repo.warning_settings().ok_or_else(refused)?;
    let token = body["token"].as_str().ok_or_else(refused)?;
    let _guard = host.gate().lock().await;
    if let Some((user, change)) = repo
        .verify_email_change(&settings, token, now_seconds(request.now))
        .await
        .unwrap_or(None)
    {
        announce(host, &user, change).await;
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
    let mut tx = repo.accounts.begin().await.map_err(anyhow::Error::from)?;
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
