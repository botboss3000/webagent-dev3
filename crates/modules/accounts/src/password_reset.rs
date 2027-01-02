//! Password reset by a mailed link, the "your password was changed" mail, and the
//! administrator's "send password reset".
//!
//! Asking for a link always gets the same 202 answer after the same single write: one entry
//! in a bounded request queue, holding only the address's lookup value (one entry per address,
//! so repeats collapse). So neither the answer nor its timing shows whether an account uses the
//! address. The mail sender's pass turns each entry into a link in the background. Only an
//! active, approved person account with a verified address gets one (30 minutes, bound to the
//! account generation and the address). An entry leaves the queue when it is handled, or after
//! an hour. Using the link sets the new password with a new generation, so every sign-in ends;
//! it never signs the person in. Mail is only queued.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::{http::StatusCode, Json};
use serde_json::{json, Value};
use sqlx::Row;
use webagent_notifications::mail::{self, outbox, ResetAccount, Settings};

use crate::account_tokens::{self, PASSWORD_RESET};
use crate::api::{Api, Error, Host};
use crate::email::LINK_REFUSED;
use crate::groups::Due;
use crate::sign_in_changes::{announce, Change};
use crate::{LoginAttempts, RecordCodec, Repository};

/// The one answer to every reset request, whatever the facts.
pub const REQUESTED: &str =
    "If an account uses this address, we sent a link. It works for 30 minutes.";
const RESET_LIFE_SECONDS: i64 = 30 * 60;
/// Most addresses waiting at once; a request beyond it is dropped, with the same answer.
pub(crate) const REQUEST_QUEUE_LIMIT: i64 = 1_000;
/// A reset request not handled within an hour is dropped.
const REQUEST_LIFE_SECONDS: i64 = 60 * 60;
/// Requests dropped at a full queue since the mail sender last took the count.
static DROPPED: AtomicU64 = AtomicU64::new(0);

/// The reset request queue: one entry per address lookup value (a keyed hash, like the other
/// plain lookup columns), oldest first. `agent` is the client's agent somebody asked at, whose
/// name the mail then carries.
pub(crate) async fn schema(pool: &sqlx::SqlitePool) -> anyhow::Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS password_reset_requests(id INTEGER PRIMARY KEY,
            lookup BLOB NOT NULL UNIQUE,created_at INTEGER NOT NULL,agent TEXT);",
    )
    .execute(pool)
    .await?;
    let there: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('password_reset_requests')
        WHERE name='agent')",
    )
    .fetch_one(pool)
    .await?;
    if !there {
        let added = sqlx::query("ALTER TABLE password_reset_requests ADD COLUMN agent TEXT")
            .execute(pool)
            .await;
        // Another program may have added it since.
        if let Err(error) = added {
            if !error.to_string().contains("duplicate column name") {
                return Err(error.into());
            }
        }
    }
    Ok(())
}

/// How many reset requests were dropped at a full queue since the last call; the mail sender
/// logs it, so a flood is seen instead of silently losing real requests.
pub fn take_dropped_requests() -> u64 {
    DROPPED.swap(0, Ordering::Relaxed)
}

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
        self.queue_warning(
            tx,
            account,
            "password_changed",
            mail::password_changed_message,
            now,
        )
        .await?;
        Ok(())
    }

    /// Inside `tx`: issue a reset link for the account whose verified address has lookup value
    /// `lookup`, if it may be reset, and queue its mail. Returns whether the mail was queued
    /// (never shown to the asker).
    async fn queue_reset_link(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        settings: &Settings,
        lookup: &[u8],
        agent: Option<&str>,
        now: i64,
    ) -> anyhow::Result<bool> {
        let Some(user_id) = crate::account_rows::user_for_email(tx, lookup).await? else {
            return Ok(false);
        };
        let row = sqlx::query("SELECT value FROM user_accounts WHERE user_id=?")
            .bind(&user_id)
            .fetch_one(&mut **tx)
            .await?;
        let account = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        if !resettable(&account) {
            return Ok(false);
        }
        let address = account["email"].as_str().unwrap_or_default();
        // Issuing retires the older link, so a mail a cap would hold back issues nothing: the
        // held count is recorded and the link already mailed keeps working.
        if !crate::mail_stage::admits(tx, &settings.limits, "password_reset", lookup, now).await? {
            self.store_mail(
                tx,
                &settings.limits,
                outbox::NewMail {
                    user_id: &user_id,
                    kind: "password_reset",
                    to_lookup: lookup,
                    expires_at: now + RESET_LIFE_SECONDS,
                    content: Vec::new(),
                },
                now,
            )
            .await?;
            return Ok(false);
        }
        let bound = self.seal(&json!({"address": address, "generation": account["generation"]}))?;
        let token = account_tokens::issue(
            tx,
            &user_id,
            PASSWORD_RESET,
            Some(lookup),
            &bound,
            now,
            RESET_LIFE_SECONDS,
        )
        .await?;
        let link = format!("{}/app#reset={}", settings.app_url, self.with_group(&token));
        let whose = if self.group.is_app() {
            ResetAccount::App
        } else {
            ResetAccount::Agent(agent)
        };
        let queued = self
            .store_mail(
                tx,
                &settings.limits,
                outbox::NewMail {
                    user_id: &user_id,
                    kind: "password_reset",
                    to_lookup: lookup,
                    expires_at: now + RESET_LIFE_SECONDS,
                    content: self.seal(&mail::reset_message(address, &link, whose).to_value())?,
                },
                now,
            )
            .await?;
        Ok(queued == outbox::Queued::Queued)
    }

    /// [`Self::queue_reset_link`] in its own transaction, waking the mail sender when a mail
    /// was queued (the administrator's "send password reset").
    async fn send_reset_link(
        &self,
        settings: &Settings,
        lookup: &[u8],
        now: i64,
    ) -> anyhow::Result<bool> {
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let queued = self
            .queue_reset_link(&mut tx, settings, lookup, None, now)
            .await?;
        tx.commit().await?;
        if queued {
            mail::wake();
        }
        Ok(queued)
    }

    /// Ask for a reset link for `address`. Every address costs the same single write: its
    /// entry in the request queue (none when the address is already waiting, or while the
    /// queue is full). Then the mail sender is woken to handle it
    /// ([`Self::send_requested_resets`]). A repeat for an address still waiting skips the
    /// write, so it can show that someone asked for that address moments ago (entries usually
    /// leave within milliseconds), never whether an account uses it.
    ///
    /// `agent` is where somebody asked, for an account of a client's group.
    pub async fn request_password_reset(
        &self,
        address: &str,
        agent: Option<&str>,
        now: i64,
    ) -> anyhow::Result<()> {
        let lookup = crate::address_lookup::lookup_with(&self.address_lookup_key().await?, address);
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let added = sqlx::query(
            "INSERT OR IGNORE INTO password_reset_requests(lookup,created_at,agent) SELECT ?,?,? \
             WHERE (SELECT COUNT(*) FROM password_reset_requests)<?",
        )
        .bind(lookup.as_slice())
        .bind(now)
        .bind(agent)
        .bind(REQUEST_QUEUE_LIMIT)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        self.expect_work(Due::Mail, now).await?;
        tx.commit().await?;
        if added == 0 {
            let waiting: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM password_reset_requests")
                .fetch_one(self.accounts)
                .await?;
            if waiting >= REQUEST_QUEUE_LIMIT {
                DROPPED.fetch_add(1, Ordering::Relaxed);
            }
        }
        mail::wake();
        Ok(())
    }

    /// The agents that waiting reset requests name.
    pub async fn reset_agents(&self) -> anyhow::Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT DISTINCT agent FROM password_reset_requests WHERE agent IS NOT NULL",
        )
        .fetch_all(self.accounts)
        .await?)
    }

    /// The mail sender's part of a reset request. First drop requests over an hour old (also
    /// while mail is not set up). Then, with `settings`, turn each waiting request into a link,
    /// oldest first. The caller sends the queued mails. A request that fails is dropped, not
    /// retried, so one bad entry cannot hold up the rest; the first failure is returned after
    /// the others are handled. Returns how many mails were queued.
    ///
    /// `names` has the names of the agents in [`Self::reset_agents`]; a mail about an agent that
    /// is not in it names none.
    pub async fn send_requested_resets(
        &self,
        settings: Option<&Settings>,
        names: &HashMap<String, String>,
        now: i64,
    ) -> anyhow::Result<usize> {
        sqlx::query("DELETE FROM password_reset_requests WHERE created_at<=?")
            .bind(now.saturating_sub(REQUEST_LIFE_SECONDS))
            .execute(self.accounts)
            .await?;
        let Some(settings) = settings else {
            return Ok(0);
        };
        let (mut queued, mut failed) = (0, None);
        for _ in 0..REQUEST_QUEUE_LIMIT {
            let Some((id, lookup, agent)) = sqlx::query_as::<_, (i64, Vec<u8>, Option<String>)>(
                "SELECT id,lookup,agent FROM password_reset_requests ORDER BY id LIMIT 1",
            )
            .fetch_optional(self.accounts)
            .await?
            else {
                break;
            };
            let name = agent
                .and_then(|agent| names.get(&agent))
                .map(String::as_str);
            let sent = self
                .send_requested_reset(settings, id, &lookup, name, now)
                .await;
            match sent {
                Ok(sent) => queued += usize::from(sent),
                Err(error) => {
                    sqlx::query("DELETE FROM password_reset_requests WHERE id=?")
                        .bind(id)
                        .execute(self.accounts)
                        .await?;
                    failed.get_or_insert(error);
                }
            }
        }
        failed.map_or(Ok(queued), Err)
    }

    /// One queued request, in one transaction: take the entry out of the queue, then issue the
    /// link and queue its mail when an account may be reset. An entry that was already taken
    /// queues nothing.
    async fn send_requested_reset(
        &self,
        settings: &Settings,
        id: i64,
        lookup: &[u8],
        agent: Option<&str>,
        now: i64,
    ) -> anyhow::Result<bool> {
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let taken = sqlx::query("DELETE FROM password_reset_requests WHERE id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?
            .rows_affected()
            == 1;
        let queued = taken
            && self
                .queue_reset_link(&mut tx, settings, lookup, agent, now)
                .await?;
        tx.commit().await?;
        Ok(queued)
    }

    /// Inside `tx`: the account a reset link (`user_id`, sealed `bound`) may still reset: it
    /// may be reset, and its generation and verified address are the ones the link was sent
    /// for (a password, address or account change since then makes the link useless).
    async fn reset_account(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        user_id: &str,
        bound: &[u8],
        key: &ring::hmac::Key,
    ) -> anyhow::Result<Option<Value>> {
        let bound = self.unseal(bound)?;
        let row = sqlx::query("SELECT value,email_lookup FROM user_accounts WHERE user_id=?")
            .bind(user_id)
            .fetch_optional(&mut **tx)
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let account = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        let current: Option<Vec<u8>> = row.get("email_lookup");
        let address = bound["address"].as_str().unwrap_or_default();
        let usable = resettable(&account)
            && account["generation"] == bound["generation"]
            && current.as_deref() == Some(&crate::address_lookup::lookup_with(key, address)[..]);
        Ok(usable.then_some(account))
    }

    /// What the reset page shows for a usable link: the account's username, its passkeys
    /// (an opaque row id, the name, when added and last used) and its authenticator app (when
    /// it was turned on), each marked `removable` when added in the last
    /// [`REMOVABLE_SECONDS`]. The link is only looked at, not used. `None` for every link that
    /// could not be used.
    pub async fn reset_link_view(&self, token: &str, now: i64) -> anyhow::Result<Option<Value>> {
        let key = self.address_lookup_key().await?;
        let mut tx = self.accounts.begin().await?;
        let Some((user_id, bound)) =
            account_tokens::peek(&mut tx, self.own_secret(token), PASSWORD_RESET, now).await?
        else {
            return Ok(None);
        };
        let Some(account) = self.reset_account(&mut tx, &user_id, &bound, &key).await? else {
            return Ok(None);
        };
        let recent = |added: i64| added > now - REMOVABLE_SECONDS;
        let mut passkeys = Vec::new();
        for stored in crate::account_passkeys::of_user(&mut tx, &user_id).await? {
            let value = self.unseal(&stored.value)?;
            passkeys.push(json!({"id": reset_row_id(&stored.credential_id),
                "label": value["label"], "created_at": stored.created_at,
                "last_used_at": stored.last_used_at,
                "removable": recent(stored.created_at)}));
        }
        let factors = self.factors_in(&mut tx, &user_id).await?;
        let authenticator = crate::account_factors::enabled(&factors).then(|| {
            let on_since = factors["totp"]["enabled_at"].as_i64().unwrap_or(0);
            json!({"enabled_at": on_since, "removable": recent(on_since)})
        });
        Ok(Some(
            json!({"username": account["username"], "passkeys": passkeys,
            "authenticator": authenticator}),
        ))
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
        Ok(self
            .confirm_password_reset_removing(token, password_hash, &[], now)
            .await?
            .map(|done| done.user_id))
    }

    /// [`Self::confirm_password_reset`], also removing, in the same transaction, the account's
    /// passkeys whose reset-page row ids are in `remove` and its authenticator when `remove`
    /// holds [`AUTHENTICATOR_ID`], each only when added in the last [`REMOVABLE_SECONDS`]
    /// (older ones and other accounts' ids match nothing). A removal is warned by mail in the
    /// same transaction. Someone who added a passkey or turned on an authenticator with a
    /// stolen password cannot keep the account after a reset; an older one stays (only the
    /// administrator removes it), so the mailbox alone never opens an account an older passkey
    /// protects.
    pub async fn confirm_password_reset_removing(
        &self,
        token: &str,
        password_hash: &str,
        remove: &[String],
        now: i64,
    ) -> anyhow::Result<Option<ResetDone>> {
        let key = self.address_lookup_key().await?;
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let Some((user_id, bound)) =
            account_tokens::consume(&mut tx, self.own_secret(token), PASSWORD_RESET, now).await?
        else {
            return Ok(None);
        };
        let Some(account) = self.reset_account(&mut tx, &user_id, &bound, &key).await? else {
            return Ok(None);
        };
        let mut generation = account["generation"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let recent = |added: i64| added > now - REMOVABLE_SECONDS;
        let mut removed = false;
        for stored in crate::account_passkeys::of_user(&mut tx, &user_id).await? {
            if recent(stored.created_at) && remove.contains(&reset_row_id(&stored.credential_id)) {
                removed |=
                    crate::account_passkeys::remove(&mut tx, &stored.credential_id, &user_id)
                        .await?;
            }
        }
        let factors = self.factors_in(&mut tx, &user_id).await?;
        if crate::account_factors::enabled(&factors)
            && recent(factors["totp"]["enabled_at"].as_i64().unwrap_or(0))
            && remove.iter().any(|id| id == AUTHENTICATOR_ID)
        {
            crate::account_factors::remove(&mut tx, &user_id).await?;
            removed = true;
        }
        if removed {
            // Recompute the second-factor flag before the password change, which then moves
            // the generation (and the administrator's legacy record) on from this one.
            generation = self
                .new_generation_in(&mut tx, &user_id, "second_factors_removed_by_reset")
                .await?;
            self.queue_sign_in_changed(&mut tx, &account, Change::RemovedByReset, now)
                .await?;
        }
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
            &json!({"user_id": user_id, "second_factors_removed": removed}),
        )
        .await?;
        let passkeys_left = crate::account_passkeys::count(&mut tx, &user_id).await?;
        let authenticator_on =
            crate::account_factors::enabled(&self.factors_in(&mut tx, &user_id).await?);
        tx.commit().await?;
        mail::wake();
        Ok(Some(ResetDone {
            user_id,
            username: account["username"].as_str().unwrap_or_default().to_owned(),
            removed,
            passkeys_left,
            authenticator_on,
        }))
    }
}

/// How long after it was added a passkey or authenticator may be removed with a reset link
/// (an intruder's is recent; the owner's older ones stay).
pub const REMOVABLE_SECONDS: i64 = 30 * 24 * 60 * 60;
/// The reset page's id for the authenticator app in `remove_passkeys`.
pub const AUTHENTICATOR_ID: &str = "authenticator";

/// What a used reset link did.
#[derive(Debug)]
pub struct ResetDone {
    pub user_id: String,
    pub username: String,
    /// Whether passkeys or the authenticator were removed.
    pub removed: bool,
    pub passkeys_left: i64,
    pub authenticator_on: bool,
}

/// The reset page's id for a passkey: the first 16 hex characters of its credential id's
/// SHA-256, so the page never carries the credential id itself.
pub(crate) fn reset_row_id(credential_id: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    crate::address_lookup::hex(&Sha256::digest(credential_id)[..8])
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
    // Without mail settings every address gets the same refusal.
    settings()?;
    let address = body["email"]
        .as_str()
        .map(str::trim)
        .filter(|address| mail::valid_address(address))
        .ok_or_else(|| public(StatusCode::BAD_REQUEST, "Enter one email address"))?;
    // Storage trouble is logged by the caller's error mapping; the answer stays the same.
    // Set by the host, which opened this agent's group; the app's own accounts have none.
    let agent = body["agent"].as_str().filter(|_| !repo.group.is_app());
    repo.request_password_reset(address, agent, now_seconds(request.now))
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

/// `POST /auth/password-reset/confirm` `{"token", "new_password", "remove_passkeys"?}`
/// (public). The new password is hashed before the link is used; `remove_passkeys` lists
/// reset-page row ids of passkeys (and [`AUTHENTICATOR_ID`]) to remove with it, honoured only
/// for those added in the last 30 days; the answer names the username and what still guards
/// sign-in. `{"token", "inspect": true}` only looks at the link and answers what the reset page
/// shows (`Repository::reset_link_view`), with its own admission. Every refusal gives [`LINK_REFUSED`]. The person is not signed in.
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
    let token = body["token"]
        .as_str()
        .filter(|token| account_tokens::well_formed(repo.own_secret(token)));
    if body["inspect"] == true {
        // A usable link has its own small allowance, so other visitors' requests cannot hide
        // the list; anything else counts against the shared one.
        let view = match token {
            Some(token) => {
                repo.reset_link_view(token, now_seconds(request.now))
                    .await?
            }
            None => None,
        };
        let Some(view) = view else {
            admit(attempts, host, request).await?;
            return Err(public(StatusCode::BAD_REQUEST, LINK_REFUSED));
        };
        let secret = repo.own_secret(token.unwrap_or_default());
        if !attempts
            .hit(format!("reset-view:{}", &secret[..16]), 10, 60, request.now)
            .await
        {
            return Err(public(
                StatusCode::TOO_MANY_REQUESTS,
                "Try again in one minute",
            ));
        }
        return Ok(Json(view));
    }
    admit(attempts, host, request).await?;
    let token = token.ok_or_else(|| public(StatusCode::BAD_REQUEST, LINK_REFUSED))?;
    let remove: Vec<String> = match &body["remove_passkeys"] {
        Value::Null => Vec::new(),
        Value::Array(ids) if ids.len() <= 11 => ids
            .iter()
            .map(|id| {
                id.as_str()
                    .filter(|id| id.len() == 16 || *id == AUTHENTICATOR_ID)
                    .map(str::to_owned)
            })
            .collect::<Option<_>>()
            .ok_or_else(|| public(StatusCode::BAD_REQUEST, "Invalid passkey list"))?,
        _ => return Err(public(StatusCode::BAD_REQUEST, "Invalid passkey list")),
    };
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
        .confirm_password_reset_removing(token, &hash, &remove, now_seconds(request.now))
        .await
    {
        Ok(Some(done)) => {
            // The reset clears the account's failed-sign-in slowdown (not address blocks).
            attempts
                .successful_login(
                    std::net::Ipv4Addr::UNSPECIFIED.into(),
                    &repo.attempt_name(&done.username),
                )
                .await;
            if done.removed {
                announce(host, &done.user_id, Change::RemovedByReset).await;
            }
            Ok(Json(
                json!({"ok": true, "message": "Password changed. Sign in.",
                "username": done.username, "passkeys_left": done.passkeys_left,
                "authenticator_on": done.authenticator_on}),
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
