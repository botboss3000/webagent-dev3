//! Account identity, encrypted persistence and authentication lifecycle.
//! The host supplies its existing application pool and Storage codec.
mod account_factors;
mod account_passkeys;
mod account_rows;
mod account_tiers;
mod account_tokens;
mod address_lookup;
mod auth_ceremonies;
mod authentication;
mod cbor;
pub mod client_connections;
pub mod client_people;
pub mod group_making;
pub mod groups;
pub mod guest_archive;
pub mod guest_log;
pub mod guest_retention;
mod repository;
mod sessions;
mod sign_in_changes;
pub mod suspension;
#[cfg(test)]
mod tests;
mod webauthn;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::SqlitePool;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountStatus {
    Pending,
    Active,
    Suspended,
    Disabled,
}

/// Public identity contains no password hash, session token or authorization grants.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    pub user_id: String,
    pub username: String,
    pub status: AccountStatus,
}

/// Computes HMAC-SHA256 using the account crate's already-declared ring dependency.
pub fn hmac_sha256(secret: &[u8], message: &[u8]) -> [u8; 32] {
    use ring::hmac;

    let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
    let tag = hmac::sign(&key, message);
    let mut digest = [0; 32];
    digest.copy_from_slice(tag.as_ref());
    digest
}

pub trait RecordCodec: Sync {
    /// Account records, wherever they are stored.
    fn seal(&self, value: &Value) -> Result<Vec<u8>>;
    fn unseal(&self, value: &[u8]) -> Result<Value>;
    /// What stays in the application database although accounts write it. No default: with the
    /// accounts' own key the record would be unreadable to everything else that uses it.
    fn seal_app(&self, value: &Value) -> Result<Vec<u8>>;
    fn unseal_app(&self, value: &[u8]) -> Result<Value>;
}
// Repositories hold their codec by value so a host crate can pass a borrowed
// handle wrapper (the orphan rule keeps it from implementing this trait on a
// foreign storage type); plain references keep working through this impl.
impl<T: RecordCodec + ?Sized> RecordCodec for &T {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        (**self).seal(value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        (**self).unseal(value)
    }
    fn seal_app(&self, value: &Value) -> Result<Vec<u8>> {
        (**self).seal_app(value)
    }
    fn unseal_app(&self, value: &[u8]) -> Result<Value> {
        (**self).unseal_app(value)
    }
}
pub struct Repository<'a, C: RecordCodec> {
    /// The account records (`account_rows.rs` lists their tables).
    accounts: &'a SqlitePool,
    /// The application database: what stays there although accounts use it (the mail outbox,
    /// notification devices, the counted guest log, the key for address lookups).
    app_pool: &'a SqlitePool,
    codec: C,
    /// Whose accounts these are.
    group: groups::AccountsId,
    /// Mail settings used instead of the live file (tests); `None` reads the live settings.
    mail: Option<webagent_notifications::mail::Settings>,
}
impl<'a, C: RecordCodec> Repository<'a, C> {
    /// Until the accounts have a file of their own, `accounts` and `app_pool` are the same pool.
    pub fn new(accounts: &'a SqlitePool, app_pool: &'a SqlitePool, codec: C) -> Self {
        Self {
            accounts,
            app_pool,
            codec,
            group: groups::AccountsId::app(),
            mail: None,
        }
    }
    /// The same over a client group's file: `accounts` and the codec have to be that group's.
    #[must_use]
    pub fn in_group(mut self, group: groups::AccountsId) -> Self {
        self.group = group;
        self
    }
    /// Use `settings` instead of the live mail settings for the warnings this repository
    /// queues (tests).
    #[must_use]
    pub fn with_mail_settings(mut self, settings: webagent_notifications::mail::Settings) -> Self {
        self.mail = Some(settings);
        self
    }
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.fits_group(value)?;
        self.codec.seal(value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        let value = self.codec.unseal(value)?;
        self.fits_group(&value)?;
        Ok(value)
    }
    fn seal_app(&self, value: &Value) -> Result<Vec<u8>> {
        self.codec.seal_app(value)
    }
    fn unseal_app(&self, value: &[u8]) -> Result<Value> {
        self.codec.unseal_app(value)
    }
    pub async fn identity(&self, id: &str) -> Result<Option<Identity>> {
        self.account_by_id(id)
            .await?
            .map(|v| identity(&v))
            .transpose()
    }
    /// Only Accounts tables, plus the mail outbox and the notification devices, which are the
    /// application database's own; Access and Storage retain their own schema initialization.
    pub async fn initialize(&self) -> Result<()> {
        account_database::app_schema(self.app_pool).await?;
        webagent_notifications::mail::outbox::schema(self.app_pool).await?;
        // Notification devices end with the sign-in they were opened under (sessions.rs).
        webagent_notifications::push::schema(self.app_pool).await?;
        guest_log::schema(self.app_pool).await?;
        self.initialize_file().await
    }
    /// The tables of the accounts' file alone, as this version has them.
    pub async fn initialize_file(&self) -> Result<()> {
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS user_accounts(user_id TEXT PRIMARY KEY,username TEXT NOT NULL UNIQUE,value BLOB NOT NULL);
   CREATE TABLE IF NOT EXISTS user_profiles(user_id TEXT PRIMARY KEY REFERENCES user_accounts(user_id),value BLOB NOT NULL);")
   .execute(self.accounts).await?;
        account_tokens::schema(self.accounts).await?;
        account_factors::schema(self.accounts).await?;
        account_passkeys::schema(self.accounts).await?;
        auth_ceremonies::schema(self.accounts).await?;
        guest_log::detail_schema(self.accounts).await?;
        password_reset::schema(self.accounts).await?;
        mail_stage::schema(self.accounts).await?;
        if !self.group.is_app() {
            client_connections::schema(self.accounts).await?;
        }
        account_rows::ensure_auth_epoch_column(self.accounts).await
    }
    /// The account's plain `auth_epoch`, raised by every change to its row. `None` (no row, or
    /// no value) means the caller must treat any remembered identity as changed.
    pub async fn auth_epoch(&self, id: &str) -> Result<Option<i64>> {
        account_rows::auth_epoch(self.accounts, id).await
    }
}
fn identity(v: &Value) -> Result<Identity> {
    let id = v["user_id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("Account has no stable identity"))?;
    anyhow::ensure!(valid_id(id), "Invalid account identity");
    let status = account_status(v)?;
    Ok(Identity {
        user_id: id.into(),
        username: v["username"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Account has no username"))?
            .into(),
        status,
    })
}
pub fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
/// An IANA time zone name such as `Europe/Berlin`, at most 64 characters (checked before
/// the parse).
pub fn valid_time_zone(value: &str) -> bool {
    !value.is_empty() && value.len() <= 64 && value.parse::<chrono_tz::Tz>().is_ok()
}
/// The minute of the day (0 to 1439) at `now` in the time zone `name`; in UTC when that is none.
#[must_use]
pub fn minute_of_day(name: &str, now: i64) -> u16 {
    use chrono::{DateTime, Timelike};
    let zone = Some(name).filter(|name| valid_time_zone(name));
    let zone = zone
        .and_then(|name| name.parse().ok())
        .unwrap_or(chrono_tz::Tz::UTC);
    let time = DateTime::from_timestamp(now, 0)
        .unwrap_or_default()
        .with_timezone(&zone);
    u16::try_from(time.hour() * 60 + time.minute()).unwrap_or(0)
}
/// Usernames of test accounts start with this; people cannot register or take one.
pub const TEST_USERNAME_PREFIX: &str = "test-";
/// Refusal when a change would alter a test account's role or tier.
pub const TEST_ACCOUNT_FIXED: &str =
    "A test account keeps the tier of its definition and is never an administrator";
/// Refusal for any password or password sign-in on a test account.
pub const TEST_ACCOUNT_NO_PASSWORD: &str =
    "Test accounts have no password; only the Diagnostics test_login tool signs in as one";
/// Whether `username` is reserved for test accounts (case-insensitive `test-` prefix).
#[must_use]
pub fn reserved_username(value: &str) -> bool {
    value
        .get(..TEST_USERNAME_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(TEST_USERNAME_PREFIX))
}
/// Whether an account record (or its projected state) is a test account.
#[must_use]
pub fn is_test_account(account: &Value) -> bool {
    account["is_test_account"] == true
}
mod test_accounts;
mod widget_trial;
pub use test_accounts::{
    test_account_id, test_username, TestAccountLimits, TestLoginArguments, TestPersonaBinding,
    LIVE_TEST_ACCOUNTS, TEST_PERSONA_KIND,
};
fn username_ok(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.trim() == value
        && !value.chars().any(char::is_control)
}
pub use authentication::{
    hash_password, message_api_authorized, message_api_token_hash, start_message_api_token_hash,
    take_message_api_token, verify_password,
};
pub use sessions::{session_key, AgentBrowserBinding, IssuedSession};
pub use sessions::{AuthenticatedSession, RegistrationMode};
mod protection;
pub use protection::{
    browser_cookie, browser_id, session_cookie, session_token, valid_browser_id, valid_csrf,
    valid_origin,
};

mod bootstrap;

mod access_records;
pub mod account_database;
mod mail_stage;
pub mod old_rows;
pub use access_records::{
    AccessMutation, AccountTransaction, InitialAccess, ListedAccount, PaidGrant, StoredAccounts,
    TierSources,
};
pub use account_tiers::{
    ensure_tier_tables, forget_tier_change, keep_tier_changes, newest_tier_change,
    next_tier_change, waiting_tier_changes, TierChange, TierRow, WaitingChange,
};

pub mod api;
pub mod email;
pub mod passkeys;
pub mod password_reset;
pub mod push_device_mail;
pub mod second_factor;

pub fn account_status(account: &Value) -> Result<AccountStatus> {
    let id = account["user_id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("Account has no stable identity"))?;
    anyhow::ensure!(valid_id(id), "Invalid account identity");
    match account["status"].as_str() {
        Some(value) => Ok(serde_json::from_value(Value::String(value.into()))?),
        None if id == "admin" => Ok(AccountStatus::Active),
        _ => anyhow::bail!("Account has no status"),
    }
}

/// The level in an account's record; `None` only for the first administrator's old record, which
/// names none.
pub fn account_tier(account: &Value) -> Result<Option<&str>> {
    match account["tier_id"].as_str() {
        Some(tier) if valid_id(tier) => Ok(Some(tier)),
        None if account["user_id"] == "admin" => Ok(None),
        _ => anyhow::bail!("Account has no valid tier"),
    }
}

pub fn account_revision(account: &Value) -> Result<u64> {
    match account["access_revision"].as_u64() {
        Some(revision) if revision > 0 => Ok(revision),
        None if account["user_id"] == "admin" => Ok(1),
        _ => anyhow::bail!("Account has no access revision"),
    }
}

/// Refuses a record that opens but says nothing an access decision can use (#999).
pub(crate) fn usable(account: &Value) -> Result<()> {
    account_status(account)?;
    account_tier(account)?;
    account_revision(account)?;
    Ok(())
}

pub use authentication::VerifiedCredentials;

pub mod authentication_api;
/// The `user_agent` of sign-ins the retired diagnostics browser-login bridge issued (route removed
/// 2026-11-23). Kept so administrator-only pages keep refusing any such record.
pub const DIAGNOSTICS_BROWSER_AGENT: &str = "Diagnostics v3 development browser";
/// Sign-in record `kind` of a sign-in issued to an agent's own browser (Browser Control).
pub const AGENT_BROWSER_KIND: &str = "agent_browser";
pub mod registration_api;
pub mod self_service;
pub use repository::GuestDeletion;
pub use sessions::SessionCandidate;

mod proxy_trust;
pub use proxy_trust::{trust_settings, LIVE_AUTHENTICATION, PROOF_HASH};
mod throttling;
pub use throttling::{
    client_group, client_ip, client_source, AccountSlowdown, AddressBackoff, AddressLimits,
    Admission, AdmissionContext, GuestRefusal, GuestTarget, LoginAttempts, LoginGate,
    LoginProtection, Recent, RequestLimits, UserLimits,
};

/// Apply one minimum to every password-creation path; the byte cap bounds hashing input.
pub fn password_length_ok(value: &str) -> bool {
    value.chars().count() >= 8 && value.len() <= 1024
}
