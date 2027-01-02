//! Existing account/profile SQL over a borrowed application pool.
use crate::{RecordCodec, Repository};
use anyhow::{anyhow, bail, ensure, Result};
use serde_json::{json, Value};
use sqlx::Row;
const ADMIN_ID: &str = "admin";
/// The refusal `upgrade_guest` gives when the guest no longer matches the presented generation.
/// The name of a guest who typed none.
pub(crate) const GUEST_NAME: &str = "Guest";
pub(crate) const GUEST_CHANGED: &str = "Account changed; sign in again";
pub(crate) async fn audit(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    store: &Repository<'_, impl RecordCodec>,
    kind: &str,
    payload: &Value,
) -> Result<()> {
    // One kind that the list lacks would stay behind when the accounts move or come back.
    ensure!(
        crate::account_database::EVENT_KINDS.contains(&kind),
        "{kind} is not in the list of account events"
    );
    sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES('',?,?)")
        .bind(kind)
        .bind(store.seal(payload)?)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
/// How a new guest arrived.
#[derive(Clone, Copy, PartialEq, Eq)]
enum GuestKind {
    /// In the app or a website widget.
    App,
    Outside,
    Test,
}
/// What [`Repository::delete_guest`] did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuestDeletion {
    Deleted,
    /// Gone already, or no longer a plain guest (upgraded, a test account): left as it is.
    NotGuest,
}
/// The account record of `id` when it is a plain guest: role guest, not a test account and
/// never upgraded (its username is still its id); read inside the caller's write transaction.
pub(crate) async fn plain_guest(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    store: &Repository<'_, impl RecordCodec>,
    id: &str,
) -> Result<Option<Value>> {
    if id == ADMIN_ID {
        return Ok(None);
    }
    let Some(row) =
        sqlx::query("SELECT username,value,is_test_account FROM user_accounts WHERE user_id=?")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?
    else {
        return Ok(None);
    };
    let account = store.unseal(&row.get::<Vec<u8>, _>("value"))?;
    let plain = row.get::<String, _>("username") == id
        && row.get::<i64, _>("is_test_account") == 0
        && account["role"] == "guest"
        && !crate::is_test_account(&account);
    Ok(plain.then_some(account))
}
impl<C: RecordCodec> Repository<'_, C> {
    pub async fn has_admin_account(&self) -> Result<bool> {
        let found: Option<i64> = sqlx::query_scalar("SELECT 1 FROM user_accounts WHERE user_id=?")
            .bind(ADMIN_ID)
            .fetch_optional(self.accounts)
            .await?;
        Ok(found.is_some())
    }

    pub(crate) async fn account_by_id(&self, id: &str) -> Result<Option<Value>> {
        let row = sqlx::query("SELECT value FROM user_accounts WHERE user_id=?")
            .bind(id)
            .fetch_optional(self.accounts)
            .await?;
        row.map(|r| {
            let account = self.unseal(&r.get::<Vec<u8>, _>("value"))?;
            self.names(&account, id)?;
            Ok(account)
        })
        .transpose()
    }

    pub(crate) async fn account_by_username(&self, username: &str) -> Result<Option<Value>> {
        let row = sqlx::query("SELECT value FROM user_accounts WHERE username=?")
            .bind(username)
            .fetch_optional(self.accounts)
            .await?;
        row.map(|r| self.unseal(&r.get::<Vec<u8>, _>("value")))
            .transpose()
    }

    pub async fn user_profile(&self, id: &str) -> Result<Option<Value>> {
        let row = sqlx::query("SELECT value FROM user_profiles WHERE user_id=?")
            .bind(id)
            .fetch_optional(self.accounts)
            .await?;
        row.map(|r| self.unseal(&r.get::<Vec<u8>, _>("value")))
            .transpose()
    }

    /// The profile for lists of several people, which one damaged profile must not stop (#999):
    /// it is then `{"unreadable":true}`. A database that does not answer stays an error.
    pub async fn listed_profile(&self, id: &str) -> Result<Option<Value>> {
        let blob: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT value FROM user_profiles WHERE user_id=?")
                .bind(id)
                .fetch_optional(self.accounts)
                .await?;
        Ok(blob.map(|blob| {
            self.unseal(&blob).unwrap_or_else(|error| {
                tracing::warn!(account = id, %error, "Listed an account without its damaged profile");
                json!({"unreadable":true})
            })
        }))
    }

    pub async fn record_user_login(&self, id: &str, timestamp: u64) -> Result<()> {
        // Read-then-write: take the write lock first, so a concurrent writer makes this wait
        // (busy_timeout) instead of failing with 'database is locked'.
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT value FROM user_profiles WHERE user_id=?")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        let mut profile = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        profile["last_login_at"] = json!(timestamp);
        sqlx::query("UPDATE user_profiles SET value=? WHERE user_id=?")
            .bind(self.seal(&profile)?)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn update_user_profile(
        &self,
        user_id: &str,
        username: &str,
        display_name: &str,
    ) -> Result<Value> {
        if !crate::valid_id(user_id)
            || username.is_empty()
            || username.len() > 128
            || username.trim() != username
            || username.chars().any(char::is_control)
            || display_name.is_empty()
            || display_name.len() > 128
            || display_name.trim() != display_name
            || display_name.chars().any(char::is_control)
        {
            bail!("Invalid profile input");
        }
        // Read-then-write: take the write lock first, so a concurrent writer makes this wait
        // (busy_timeout) instead of failing with 'database is locked'.
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT value FROM user_accounts WHERE user_id=?")
            .bind(user_id)
            .fetch_one(&mut *tx)
            .await?;
        let mut account = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        // A test account keeps its reserved name; nobody else may take one.
        if crate::is_test_account(&account) {
            if account["username"] != username {
                bail!("A test account keeps its username");
            }
        } else if crate::reserved_username(username) && account["username"] != username {
            bail!("Usernames starting with test- are reserved");
        }
        let renamed = account["username"] != username;
        account["username"] = json!(username);
        crate::account_rows::update(&mut tx, user_id, Some(username), &self.seal(&account)?)
            .await?;
        if renamed {
            // The owner is warned by mail in the same transaction (the new name is not in it).
            let now = i64::try_from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_secs(),
            )?;
            self.queue_sign_in_changed(
                &mut tx,
                &account,
                crate::sign_in_changes::Change::UsernameChanged,
                now,
            )
            .await?;
        }
        let row = sqlx::query("SELECT value FROM user_profiles WHERE user_id=?")
            .bind(user_id)
            .fetch_one(&mut *tx)
            .await?;
        let mut profile = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        profile["display_name"] = json!(display_name);
        sqlx::query("UPDATE user_profiles SET value=? WHERE user_id=?")
            .bind(self.seal(&profile)?)
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        audit(
            &mut tx,
            self,
            "profile_updated",
            &json!({"user_id":user_id}),
        )
        .await?;
        tx.commit().await?;
        Ok(
            json!({"user":username,"user_id":user_id,"display_name":display_name,
            "is_admin":account["status"] == "active" && account["role"] == "administrator"}),
        )
    }

    /// Saves the profile's time zone; a `browser` value never replaces a manual choice.
    /// Returns `{time_zone, time_zone_source}` as stored after the call.
    pub async fn set_time_zone(&self, user_id: &str, zone: &str, manual: bool) -> Result<Value> {
        if !crate::valid_id(user_id) || !crate::valid_time_zone(zone) {
            bail!("Invalid time zone input");
        }
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT value FROM user_profiles WHERE user_id=?")
            .bind(user_id)
            .fetch_one(&mut *tx)
            .await?;
        let mut profile = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        let chosen = profile["time_zone_source"] == "manual";
        if manual || (!chosen && profile["time_zone"] != zone) {
            profile["time_zone"] = json!(zone);
            profile["time_zone_source"] = json!(if manual { "manual" } else { "browser" });
            sqlx::query("UPDATE user_profiles SET value=? WHERE user_id=?")
                .bind(self.seal(&profile)?)
                .bind(user_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(json!({"time_zone":profile["time_zone"],"time_zone_source":profile["time_zone_source"]}))
    }

    pub async fn session_days(&self, id: &str) -> Result<u64> {
        let profile = self.user_profile(id).await?;
        Ok(profile
            .as_ref()
            .and_then(|v| v["session_days"].as_u64())
            .unwrap_or(1))
    }

    pub async fn set_session_days(&self, id: &str, days: u64) -> Result<()> {
        anyhow::ensure!([1, 7, 30, 90].contains(&days), "Invalid sign-in duration");
        let account = self
            .account_by_id(id)
            .await?
            .ok_or_else(|| anyhow!("Account not found"))?;
        anyhow::ensure!(
            account["role"] != "guest",
            "Guest sign-in duration is fixed"
        );
        // Read-then-write: take the write lock first, so a concurrent writer makes this wait
        // (busy_timeout) instead of failing with 'database is locked'.
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT value FROM user_profiles WHERE user_id=?")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        let mut profile = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        profile["session_days"] = json!(days);
        sqlx::query("UPDATE user_profiles SET value=? WHERE user_id=?")
            .bind(self.seal(&profile)?)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn auth_sessions(
        &self,
        user_id: &str,
        generation: &str,
        current_time: u64,
    ) -> Result<Vec<Value>> {
        let rows = sqlx::query("SELECT key,value FROM docs WHERE key LIKE 'auth:%' ORDER BY key")
            .fetch_all(self.accounts)
            .await?;
        let mut sessions = Vec::new();
        for row in rows {
            let key: String = row.get("key");
            let value = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
            if value["expires"].as_u64().unwrap_or(0) <= current_time
                || value["generation"] != generation
                || value["user_id"].as_str().unwrap_or("admin") != user_id
            {
                continue;
            }
            sessions.push(json!({"id":value["id"].as_str().unwrap_or(&key[5..]),
                "key":key,"user_agent":value["user_agent"],"created_at":value["created_at"],
                "expires_at":value["expires"]}));
        }
        Ok(sessions)
    }

    pub async fn replace_user_password(
        &self,
        user_id: &str,
        expected_generation: &str,
        password_hash: &str,
        generation: &str,
    ) -> Result<()> {
        if !crate::valid_id(user_id)
            || expected_generation.is_empty()
            || password_hash.len() < 20
            || generation.is_empty()
        {
            bail!("Invalid password update");
        }
        // Read-then-write: take the write lock first, so a concurrent writer makes this wait
        // (busy_timeout) instead of failing with 'database is locked'.
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        self.replace_password_in(
            &mut tx,
            user_id,
            expected_generation,
            password_hash,
            generation,
        )
        .await?;
        tx.commit().await?;
        webagent_notifications::mail::wake();
        Ok(())
    }

    /// The password change inside the caller's write transaction: new hash and generation
    /// (every sign-in ends, `auth_epoch` +1), every waiting link of the account retired, and a
    /// "your password was changed" mail queued to a verified address when mail is set up.
    pub(crate) async fn replace_password_in(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        user_id: &str,
        expected_generation: &str,
        password_hash: &str,
        generation: &str,
    ) -> Result<()> {
        let row = sqlx::query("SELECT value FROM user_accounts WHERE user_id=?")
            .bind(user_id)
            .fetch_one(&mut **tx)
            .await?;
        let mut account = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        if account["generation"] != expected_generation {
            bail!("Account changed; sign in again");
        }
        if crate::is_test_account(&account) {
            bail!("{}", crate::TEST_ACCOUNT_NO_PASSWORD);
        }
        account["password_hash"] = json!(password_hash);
        account["generation"] = json!(generation);
        crate::account_rows::update(tx, user_id, None, &self.seal(&account)?).await?;
        audit(tx, self, "password_changed", &json!({"user_id":user_id})).await?;
        let now = i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs(),
        )?;
        crate::account_tokens::retire_all(tx, user_id, now).await?;
        self.queue_password_changed(tx, &account, now).await
    }

    /// Guests are durable independent identities, never password accounts.
    pub async fn create_guest_account(&self, initial: crate::InitialAccess<'_>) -> Result<Value> {
        self.create_guest(initial, GuestKind::App, None).await
    }

    /// [`Self::create_guest_account`] for a visitor who typed how others see them (checked by
    /// [`crate::registration_api::guest_name`]).
    pub async fn create_named_guest_account(
        &self,
        initial: crate::InitialAccess<'_>,
        name: Option<&str>,
    ) -> Result<Value> {
        self.create_guest(initial, GuestKind::App, name).await
    }

    /// A visitor of an outside agent: a guest nobody is signed in as, marked because it takes
    /// none of the agent's places for people (docs/outside-agents/access.md, section 7).
    pub async fn create_outside_guest_account(
        &self,
        initial: crate::InitialAccess<'_>,
    ) -> Result<Value> {
        self.create_guest(initial, GuestKind::Outside, None).await
    }

    /// A guest exactly like a visitor's (same tier and path), flagged as a test account.
    pub async fn create_test_guest_account(
        &self,
        initial: crate::InitialAccess<'_>,
    ) -> Result<Value> {
        self.create_guest(initial, GuestKind::Test, None).await
    }

    async fn create_guest(
        &self,
        initial: crate::InitialAccess<'_>,
        kind: GuestKind,
        name: Option<&str>,
    ) -> Result<Value> {
        initial.validate()?;
        let test = kind == GuestKind::Test;
        if test {
            self.app_accounts_only()?;
        }
        let id = if test {
            format!("guest_{}", uuid::Uuid::new_v4().simple())
        } else {
            uuid::Uuid::new_v4().simple().to_string()
        };
        // `created_at` starts a chatless guest's retention (`crate::guest_retention`).
        let created_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let mut account = json!({"user_id":id,"username":id,"password_hash":null,
            "generation":uuid::Uuid::new_v4().to_string(),"is_approved":true,
            "status":"active","role":initial.role,"tier_id":initial.tier_id,
            "access_revision":1,"created_at":created_at});
        let mut profile = json!({"user_id":id,"display_name":name.unwrap_or(GUEST_NAME),"is_admin":initial.profile_is_admin,
            "default_agent_id":null,"last_login_at":null,"source_channel":"web_public"});
        if test {
            account["is_test_account"] = json!(true);
            profile["display_name"] = json!("Test visitor");
            profile["source_channel"] = json!("test_account");
        }
        if kind == GuestKind::Outside {
            account["outside_visitor"] = json!(true);
            profile["source_channel"] = json!("outside_agent");
        }
        let mut tx = self.accounts.begin().await?;
        if test {
            crate::account_rows::insert_test(&mut tx, &id, &id, &self.seal(&account)?).await?;
        } else {
            crate::account_rows::insert(&mut tx, &id, &id, &self.seal(&account)?, false).await?;
        }
        sqlx::query("INSERT INTO user_profiles(user_id,value) VALUES(?,?)")
            .bind(&id)
            .bind(self.seal(&profile)?)
            .execute(&mut *tx)
            .await?;
        audit(
            &mut tx,
            self,
            "account_created",
            &json!({"user_id":id,"role":initial.role}),
        )
        .await?;
        self.expect_account(&id).await?;
        tx.commit().await?;
        self.index_account(&id).await;
        Ok(crate::access_records::state(&account))
    }
    /// When a plain guest was created (`created_at`), for its retention visit; `None` when `id` is
    /// not a plain guest: gone, a test account, upgraded (its username is no longer its id) or
    /// any other role. A guest from before `created_at` was recorded gets `now` stored, so its
    /// clock starts at its first visit.
    pub async fn guest_created_at(&self, id: &str, now: u64) -> Result<Option<u64>> {
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let Some(mut account) = plain_guest(&mut tx, self, id).await? else {
            return Ok(None);
        };
        if let Some(at) = account["created_at"].as_u64() {
            return Ok(Some(at));
        }
        account["created_at"] = json!(now);
        crate::account_rows::update(&mut tx, id, None, &self.seal(&account)?).await?;
        tx.commit().await?;
        Ok(Some(now))
    }

    /// Permanently removes an expired guest in one write transaction that re-checks it is still
    /// a plain guest ([`Self::guest_created_at`]): its profile, sign-in tokens, second factors,
    /// passkeys, passkey challenges and account row, audited as `guest_expired` with `details`
    /// (counts and ids). Its sign-in records, widget tokens, memberships, chats and database
    /// are the caller's, removed before (memberships, chats) or after (the rest).
    pub async fn delete_guest(&self, id: &str, details: &Value) -> Result<GuestDeletion> {
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        if plain_guest(&mut tx, self, id).await?.is_none() {
            return Ok(GuestDeletion::NotGuest);
        }
        sqlx::query("DELETE FROM user_profiles WHERE user_id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        crate::account_tokens::remove_all(&mut tx, id).await?;
        crate::account_factors::remove(&mut tx, id).await?;
        crate::account_passkeys::remove_all(&mut tx, id).await?;
        crate::auth_ceremonies::remove_user(&mut tx, id).await?;
        if !crate::account_rows::delete(&mut tx, id).await? {
            return Ok(GuestDeletion::NotGuest);
        }
        let mut payload = details.clone();
        payload["user_id"] = json!(id);
        audit(&mut tx, self, "guest_expired", &payload).await?;
        self.expect_deletion(id).await?;
        tx.commit().await?;
        self.forget_account(id).await;
        Ok(GuestDeletion::Deleted)
    }

    /// Records a guest retention event (`guest_chats_expired`, `guest_expiry_dry_run`) in the
    /// account audit log; `payload` holds only counts and ids.
    pub async fn audit_guest_retention(&self, kind: &str, payload: &Value) -> Result<()> {
        let mut tx = self.accounts.begin().await?;
        audit(&mut tx, self, kind, payload).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Turns an active, approved, non-test guest into a password account in one write transaction.
    /// The guest must still hold `expected_generation`; the row takes the initial user role and tier,
    /// a new generation and one more access revision, and the upgrade is audited.
    pub async fn upgrade_guest(
        &self,
        guest_id: &str,
        expected_generation: &str,
        username: &str,
        password_hash: &str,
        display_name: &str,
        initial: crate::InitialAccess<'_>,
    ) -> Result<Value> {
        initial.validate()?;
        if !crate::username_ok(username)
            || crate::reserved_username(username)
            || password_hash.len() < 20
            || password_hash.len() > 1024
        {
            bail!("Invalid account input");
        }
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT value FROM user_accounts WHERE user_id=?")
            .bind(guest_id)
            .fetch_one(&mut *tx)
            .await?;
        let mut account = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        if account["role"] != "guest"
            || crate::is_test_account(&account)
            || account["status"] != "active"
            || account["is_approved"] != true
            || account["generation"] != expected_generation
        {
            bail!(GUEST_CHANGED);
        }
        let revision = account["access_revision"].as_u64().unwrap_or(0) + 1;
        account["username"] = json!(username);
        account["password_hash"] = json!(password_hash);
        account["generation"] = json!(uuid::Uuid::new_v4().to_string());
        account["role"] = json!(initial.role);
        account["tier_id"] = json!(initial.tier_id);
        account["access_revision"] = json!(revision);
        crate::account_rows::update(&mut tx, guest_id, Some(username), &self.seal(&account)?)
            .await?;
        let row = sqlx::query("SELECT value FROM user_profiles WHERE user_id=?")
            .bind(guest_id)
            .fetch_one(&mut *tx)
            .await?;
        let mut profile = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
        profile["display_name"] = json!(display_name);
        sqlx::query("UPDATE user_profiles SET value=? WHERE user_id=?")
            .bind(self.seal(&profile)?)
            .bind(guest_id)
            .execute(&mut *tx)
            .await?;
        audit(
            &mut tx,
            self,
            "account_upgraded",
            &json!({"user_id":guest_id}),
        )
        .await?;
        tx.commit().await?;
        Ok(crate::access_records::state(&account))
    }

    pub async fn create_user_account(
        &self,
        username: &str,
        password_hash: &str,
        initial: crate::InitialAccess<'_>,
    ) -> Result<Value> {
        initial.validate()?;
        if !crate::username_ok(username) || password_hash.len() < 20 || password_hash.len() > 1024 {
            bail!("Invalid account input");
        }
        if crate::reserved_username(username) {
            bail!("Usernames starting with test- are reserved");
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        let account = json!({"user_id":id,"username":username,"password_hash":password_hash,
            "generation":uuid::Uuid::new_v4().to_string(),"is_approved":false,
            "status":"pending","role":initial.role,"tier_id":initial.tier_id,
            "access_revision":1});
        let profile = json!({"user_id":id,"display_name":username,"is_admin":initial.profile_is_admin,
            "default_agent_id":null,"last_login_at":null});
        let mut tx = self.accounts.begin().await?;
        crate::account_rows::insert(&mut tx, &id, username, &self.seal(&account)?, false).await?;
        sqlx::query("INSERT INTO user_profiles(user_id,value) VALUES(?,?)")
            .bind(&id)
            .bind(self.seal(&profile)?)
            .execute(&mut *tx)
            .await?;
        audit(
            &mut tx,
            self,
            "account_created",
            &json!({"user_id":id,"status":"pending"}),
        )
        .await?;
        self.expect_account(&id).await?;
        tx.commit().await?;
        self.index_account(&id).await;
        Ok(
            json!({"user_id":account["user_id"],"username":account["username"],"status":account["status"],"role":account["role"],"tier_id":account["tier_id"],"access_revision":account["access_revision"]}),
        )
    }
}
