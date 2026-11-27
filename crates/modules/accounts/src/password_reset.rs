//! Password reset by a mailed link, the "your password was changed" mail, and the
//! administrator's "send password reset".
//!
//! Asking for a link always gets the same 202 answer and does the same lookup work; only an
//! active, approved person account with a verified address gets a link (30 minutes, bound to
//! the account generation and the address). Using the link sets the new password with a new
//! generation, so every sign-in ends; it never signs the person in. Mail is only queued.
use axum::{http::StatusCode, Json};
use serde_json::{json, Value};
use sqlx::Row;
use webagent_notifications::mail::{self, outbox, Settings};

use crate::account_tokens::{self, PASSWORD_RESET};
use crate::api::{Api, Error, Host};
use crate::email::LINK_REFUSED;
use crate::{LoginAttempts, RecordCodec, Repository};

/// The one answer to every reset request, whatever the facts.
pub const REQUESTED: &str =
    "If an account uses this address, we sent a link. It works for 30 minutes.";
const RESET_LIFE_SECONDS: i64 = 30 * 60;

fn public(status: StatusCode, message: &str) -> Error {
    Error::Public(status, message.into())
}

fn now_seconds(now: u64) -> i64 {
    i64::try_from(now).unwrap_or(i64::MAX)
}

/// Whether a reset link may be sent to this account: an active, approved person account (not a
/// guest or test account) with a verified address.
fn resettable(account: &Value) -> bool {
    account["status"] == "active"
        && account["is_approved"] == true
        && account["role"] != "guest"
        && !crate::is_test_account(account)
        && account["email_verified_at"].is_i64()
        && account["email"].as_str().is_some_and(mail::valid_address)
}

impl<C: RecordCodec> Repository<'_, C> {
    /// Queue "your password was changed" to the account's verified address, when mail is set
    /// up, inside the transaction that changed the password.
    pub(crate) async fn queue_password_changed(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        account: &Value,
        now: i64,
    ) -> anyhow::Result<()> {
        let (Some(settings), Some(address)) = (
            Settings::live().ok().filter(Settings::configured),
            account["email"]
                .as_str()
                .filter(|_| account["email_verified_at"].is_i64()),
        ) else {
            return Ok(());
        };
        let to_lookup =
            crate::address_lookup::lookup_with(&self.address_lookup_key().await?, address);
        let user_id = account["user_id"].as_str().unwrap_or_default();
        outbox::queue(
            tx,
            &settings.limits,
            outbox::NewMail {
                user_id,
                kind: "password_changed",
                to_lookup: &to_lookup,
                expires_at: now + 24 * 60 * 60,
                content: self.seal(&mail::password_changed_message(address).to_value())?,
            },
            now,
        )
        .await?;
        Ok(())
    }

    /// Queue a reset link for the account whose verified address has lookup value `lookup`,
    /// if it may be reset. Returns whether a link was queued (never shown to the asker).
    async fn send_reset_link(
        &self,
        settings: &Settings,
        lookup: &[u8],
        now: i64,
    ) -> anyhow::Result<bool> {
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        let Some(user_id) = crate::account_rows::user_for_email(&mut tx, lookup).await? else {
            return Ok(false);
        };
        let row = sqlx::query("SELECT value FROM user_accounts WHERE user_id=?")
            .bind(&user_id)
            .fetch_one(&mut *tx)
            .await?;
        let account = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        if !resettable(&account) {
            return Ok(false);
        }
        let address = account["email"].as_str().unwrap_or_default();
        let bound = self.seal(&json!({"address": address, "generation": account["generation"]}))?;
        let token = account_tokens::issue(
            &mut tx,
            &user_id,
            PASSWORD_RESET,
            Some(lookup),
            &bound,
            now,
            RESET_LIFE_SECONDS,
        )
        .await?;
        let link = format!("{}/app#reset={token}", settings.app_url);
        let queued = outbox::queue(
            &mut tx,
            &settings.limits,
            outbox::NewMail {
                user_id: &user_id,
                kind: "password_reset",
                to_lookup: lookup,
                expires_at: now + RESET_LIFE_SECONDS,
                content: self.seal(&mail::reset_message(address, &link).to_value())?,
            },
            now,
        )
        .await?;
        tx.commit().await?;
        if queued == outbox::Queued::Queued {
            mail::wake();
        }
        Ok(queued == outbox::Queued::Queued)
    }

    /// Ask for a reset link for `address`; every outcome looks the same to the asker.
    pub async fn request_password_reset(
        &self,
        settings: &Settings,
        address: &str,
        now: i64,
    ) -> anyhow::Result<()> {
        let lookup = crate::address_lookup::lookup_with(&self.address_lookup_key().await?, address);
        self.send_reset_link(settings, &lookup, now).await?;
        Ok(())
    }

    /// Use a reset link: on success the account's password is `password_hash` with a new
    /// generation (every sign-in ends) and the account's id is returned; `None` for every
    /// refusal, with nothing changed.
    pub async fn confirm_password_reset(
        &self,
        token: &str,
        password_hash: &str,
        now: i64,
    ) -> anyhow::Result<Option<String>> {
        let key = self.address_lookup_key().await?;
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        let Some((user_id, bound)) =
            account_tokens::consume(&mut tx, token, PASSWORD_RESET, now).await?
        else {
            return Ok(None);
        };
        let bound = self.unseal(&bound)?;
        let row = sqlx::query("SELECT value,email_lookup FROM user_accounts WHERE user_id=?")
            .bind(&user_id)
            .fetch_optional(&mut *tx)
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let account = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        let current: Option<Vec<u8>> = row.get("email_lookup");
        let address = bound["address"].as_str().unwrap_or_default();
        // Bound to the generation and the address it was sent to: a password, address or
        // account change since then makes the link useless.
        if !resettable(&account)
            || account["generation"] != bound["generation"]
            || current.as_deref() != Some(&crate::address_lookup::lookup_with(&key, address)[..])
        {
            return Ok(None);
        }
        let generation = account["generation"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        self.replace_password_in(
            &mut tx,
            &user_id,
            &generation,
            password_hash,
            &uuid::Uuid::new_v4().to_string(),
        )
        .await?;
        crate::repository::audit(
            &mut tx,
            self,
            "password_reset",
            &json!({"user_id": user_id}),
        )
        .await?;
        tx.commit().await?;
        mail::wake();
        Ok(Some(user_id))
    }
}

/// `POST /auth/password-reset` `{"email"}` (public): always 202 with [`REQUESTED`].
pub async fn request<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    headers: &axum::http::HeaderMap,
    body: &Value,
    secure: bool,
    request: crate::AdmissionContext,
) -> Result<(StatusCode, Json<Value>), Error> {
    request_in(repo, host, attempts, headers, body, secure, request, || {
        Settings::live()
            .ok()
            .filter(Settings::configured)
            .ok_or_else(|| public(StatusCode::CONFLICT, mail::NOT_SET_UP))
    })
    .await
}

/// [`request`] with the mail settings supplied (tests pass set-up settings).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn request_in<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    headers: &axum::http::HeaderMap,
    body: &Value,
    secure: bool,
    request: crate::AdmissionContext,
    settings: fn() -> Result<Settings, Error>,
) -> Result<(StatusCode, Json<Value>), Error> {
    crate::authentication_api::origin(headers, secure)?;
    admit(attempts, host, request).await?;
    let settings = settings()?;
    let address = body["email"]
        .as_str()
        .map(str::trim)
        .filter(|address| mail::valid_address(address))
        .ok_or_else(|| public(StatusCode::BAD_REQUEST, "Enter one email address"))?;
    // Storage trouble is logged by the caller's error mapping; the answer stays the same.
    repo.request_password_reset(&settings, address, now_seconds(request.now))
        .await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"ok": true, "message": REQUESTED})),
    ))
}

async fn admit(
    attempts: &LoginAttempts,
    host: &impl Host,
    request: crate::AdmissionContext,
) -> Result<(), Error> {
    let limits = crate::RequestLimits::from_policy(&host.registration_policy()?)?;
    if attempts
        .admit_with(
            &limits,
            crate::Admission::PasswordReset,
            request.client,
            "",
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

/// `POST /auth/password-reset/confirm` `{"token", "new_password"}` (public). The new password
/// is hashed before the link is used; every refusal gives [`LINK_REFUSED`]. The person is not
/// signed in.
pub async fn confirm<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    headers: &axum::http::HeaderMap,
    body: &Value,
    secure: bool,
    request: crate::AdmissionContext,
) -> Api {
    crate::authentication_api::origin(headers, secure)?;
    admit(attempts, host, request).await?;
    let token = body["token"]
        .as_str()
        .filter(|token| account_tokens::well_formed(token))
        .ok_or_else(|| public(StatusCode::BAD_REQUEST, LINK_REFUSED))?;
    let password = body["new_password"]
        .as_str()
        .filter(|password| crate::password_length_ok(password))
        .ok_or_else(|| {
            public(
                StatusCode::BAD_REQUEST,
                "New password must be at least 8 characters",
            )
        })?;
    let hash = crate::hash_password(password.to_owned())
        .await
        .map_err(|error| crate::api::password_error(error, "Password hashing failed"))?;
    let _guard = host.gate().lock().await;
    match repo
        .confirm_password_reset(token, &hash, now_seconds(request.now))
        .await
    {
        Ok(Some(user_id)) => {
            // The reset clears the account's failed-sign-in slowdown (not address blocks).
            if let Some(account) = repo.account_by_id(&user_id).await? {
                if let Some(username) = account["username"].as_str() {
                    attempts
                        .successful_login(std::net::Ipv4Addr::UNSPECIFIED.into(), username)
                        .await;
                }
            }
            Ok(Json(
                json!({"ok": true, "message": "Password changed. Sign in."}),
            ))
        }
        _ => Err(public(StatusCode::BAD_REQUEST, LINK_REFUSED)),
    }
}

/// `POST /admin/access/accounts/{id}/password-reset`: send the account's own reset mail to its
/// verified address. The administrator never sees the link.
pub async fn admin_send<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    identity: &Value,
    id: &str,
    now: u64,
) -> Api {
    admin_send_in(repo, host, identity, id, now, || {
        Settings::live()
            .ok()
            .filter(Settings::configured)
            .ok_or_else(|| public(StatusCode::CONFLICT, mail::NOT_SET_UP))
    })
    .await
}

/// [`admin_send`] with the mail settings supplied (tests pass set-up settings).
pub(crate) async fn admin_send_in<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    identity: &Value,
    id: &str,
    now: u64,
    settings: fn() -> Result<Settings, Error>,
) -> Api {
    host.administrator(identity).await?;
    let settings = settings()?;
    let account = repo
        .account_by_id(id)
        .await?
        .ok_or_else(|| public(StatusCode::NOT_FOUND, "Account not found"))?;
    if !resettable(&account) {
        return Ok(Json(
            json!({"sent": false, "message": "This account has no verified address"}),
        ));
    }
    let address = account["email"].as_str().unwrap_or_default();
    let sent = repo
        .send_reset_link(
            &settings,
            &crate::address_lookup::lookup_with(&repo.address_lookup_key().await?, address),
            now_seconds(now),
        )
        .await?;
    Ok(Json(json!({"sent": sent,
        "message": if sent { "Sent" } else { "Held back: a mail limit was reached" }})))
}
