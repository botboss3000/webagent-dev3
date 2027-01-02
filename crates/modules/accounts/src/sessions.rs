use crate::groups::{cookie_group, Due};
use crate::{AccountStatus, Identity, RecordCodec, Repository};
use anyhow::Result;
use serde_json::{json, Value};
use webagent_notifications::push::{end_sign_in, End};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistrationMode {
    Restricted,
    Open,
}
impl RegistrationMode {
    /// Interpret the existing shared access-policy document; no alternate file or cache.
    pub fn from_policy(policy: &Value) -> Result<Self> {
        match policy["registration"].as_str() {
            Some("restricted") => Ok(Self::Restricted),
            Some("open") => Ok(Self::Open),
            _ => anyhow::bail!("Invalid registration policy"),
        }
    }
}
pub struct AuthenticatedSession {
    pub identity: Identity,
    pub document: Value,
    pub key: String,
}
/// A rolling sign-in moves its end forward at most this often (seconds), so a guest's use
/// writes its sign-in record at most once a day.
pub(crate) const ROLL_EVERY: u64 = 86_400;
// The digest covers the group too, so a cookie with another group's name finds no record there.
pub(crate) fn auth_key(token: &str) -> String {
    format!("auth:{}", webagent_configuration::digest(&json!(token)))
}
/// The sign-in record key of a browser cookie value; `None` for a malformed token.
pub fn session_key(token: &str) -> Option<String> {
    cookie_group(token).map(|_| auth_key(token))
}
impl<C: RecordCodec> Repository<'_, C> {
    /// The record key of `token` when it is a sign-in of this group.
    fn own_key(&self, token: &str) -> Option<String> {
        (cookie_group(token)? == self.group).then(|| auth_key(token))
    }
}
impl<C: RecordCodec> Repository<'_, C> {
    /// Whether `user` has the sign-in `id`, which is then deleted, and its notification devices
    /// ended. Ownership is checked again in the transaction that deletes it.
    pub async fn revoke_session(&self, user: &str, id: &str) -> Result<bool> {
        let rows: Vec<(String, Vec<u8>)> =
            sqlx::query_as("SELECT key,value FROM docs WHERE key LIKE 'auth:%'")
                .fetch_all(self.accounts)
                .await?;
        for (key, blob) in rows {
            if self.is_sign_in_of(&blob, user, id)? {
                self.end_devices(&key, End::Revoked).await;
                let deleted = self.delete_owned_sign_in(&key, user, id).await?;
                self.end_devices(&key, End::Revoked).await;
                return Ok(deleted);
            }
        }
        Ok(false)
    }
    /// A record that names no owner matches nobody, so it is never revoked on the
    /// administrator's behalf by default.
    fn is_sign_in_of(&self, blob: &[u8], user: &str, id: &str) -> Result<bool> {
        let doc = self.unseal(blob)?;
        Ok(doc["user_id"].as_str() == Some(user) && doc["id"] == id)
    }
    async fn delete_owned_sign_in(&self, key: &str, user: &str, id: &str) -> Result<bool> {
        // Takes the writer before checking ownership, to fence a concurrent replacement.
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let blob: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(key)
            .fetch_optional(&mut *tx)
            .await?;
        let owned = match blob {
            Some(blob) => self.is_sign_in_of(&blob, user, id)?,
            None => false,
        };
        if owned {
            sqlx::query("DELETE FROM docs WHERE key=?")
                .bind(key)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(owned)
    }
}

/// What an agent-browser sign-in is bound to, recorded in its sign-in record.
pub struct AgentBrowserBinding<'a> {
    pub agent_id: &'a str,
    pub allowed_session_ids: &'a [String],
}

pub struct IssuedSession {
    pub token: String,
    pub csrf: String,
    pub expires: u64,
    pub id: String,
}
impl<C: RecordCodec> Repository<'_, C> {
    /// Consume the credential proof without refreshing its account generation.
    /// A concurrent password/status change therefore keeps the resulting cookie revoked.
    pub async fn issue_verified_session(
        &self,
        proof: crate::VerifiedCredentials,
        now: u64,
        user_agent: &str,
        agent: Option<&str>,
    ) -> Result<IssuedSession> {
        let mut extra = self.home(agent);
        extra["methods"] = json!(["password"]);
        extra["authenticated_at"] = json!(now);
        let duration = self
            .session_days(&proof.identity().user_id)
            .await?
            .checked_mul(86400)
            .ok_or_else(|| anyhow::anyhow!("Session duration overflow"))?;
        self.issue_record(
            proof.identity(),
            proof.generation(),
            now,
            user_agent,
            duration,
            extra,
        )
        .await
    }
    pub(crate) async fn issue_versioned_session(
        &self,
        identity: &Identity,
        generation: &str,
        now: u64,
        user_agent: &str,
        duration: u64,
        agent_browser: Option<AgentBrowserBinding<'_>>,
    ) -> Result<IssuedSession> {
        anyhow::ensure!(
            crate::valid_id(&identity.user_id)
                && identity.status == AccountStatus::Active
                && !generation.is_empty(),
            "Account is not active"
        );
        let extra = match agent_browser {
            Some(binding) => json!({"kind": crate::AGENT_BROWSER_KIND,
                "agent_id": binding.agent_id,
                "allowed_session_ids": binding.allowed_session_ids}),
            None => json!({}),
        };
        self.issue_record(identity, generation, now, user_agent, duration, extra)
            .await
    }
    /// Stores a new sign-in record with `extra` fields (its kind and binding) and returns its
    /// token; the account checks are the caller's.
    pub(crate) async fn issue_record(
        &self,
        identity: &Identity,
        generation: &str,
        now: u64,
        user_agent: &str,
        duration: u64,
        extra: Value,
    ) -> Result<IssuedSession> {
        anyhow::ensure!(
            crate::valid_id(&identity.user_id)
                && identity.status == AccountStatus::Active
                && !generation.is_empty(),
            "Account is not active"
        );
        let token = self.with_group(&uuid::Uuid::new_v4().to_string());
        let csrf = uuid::Uuid::new_v4().to_string();
        let id = uuid::Uuid::new_v4().to_string();
        let expires = now
            .checked_add(duration)
            .ok_or_else(|| anyhow::anyhow!("Session expiry overflow"))?;
        let mut doc = json!({"id":id,"user":identity.username,"user_id":identity.user_id,"csrf":csrf,"generation":generation,"created_at":now,"user_agent":user_agent.chars().take(256).collect::<String>(),"expires":expires});
        if let Some(extra) = extra.as_object() {
            for (key, value) in extra {
                doc[key] = value.clone();
            }
        }
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(auth_key(&token))
            .bind(self.seal(&doc)?)
            .execute(&mut *tx)
            .await?;
        let tomorrow = i64::try_from(now.saturating_add(86_400))?;
        self.expect_work(Due::CleanUp, tomorrow).await?;
        tx.commit().await?;
        Ok(IssuedSession {
            token,
            csrf,
            expires,
            id,
        })
    }
    /// Moves a rolling sign-in's end (a guest's, which records its length as `rolling` when
    /// issued) to `now` plus that length, at most once per [`ROLL_EVERY`], replacing the record
    /// only while it still holds exactly `record` (the bytes the caller read). Returns the length
    /// to give the cookie when it moved.
    pub async fn extend_rolling_session(
        &self,
        key: &str,
        record: &[u8],
        document: &Value,
        now: u64,
    ) -> Result<Option<u64>> {
        let Some(length) = document["rolling"].as_u64().filter(|length| *length > 0) else {
            return Ok(None);
        };
        let renewed = now.saturating_add(length);
        let expires = document["expires"].as_u64().unwrap_or(0);
        if !key.starts_with("auth:") || renewed < expires.saturating_add(ROLL_EVERY) {
            return Ok(None);
        }
        let mut doc = document.clone();
        doc["expires"] = json!(renewed);
        let changed = sqlx::query("UPDATE docs SET value=? WHERE key=? AND value=?")
            .bind(self.seal(&doc)?)
            .bind(key)
            .bind(record)
            .execute(self.accounts)
            .await?
            .rows_affected();
        Ok((changed == 1).then_some(length))
    }
    /// Deletes every sign-in record of the accounts in `users` (removed guests): one pass over
    /// the sign-in records, each decrypted to read its owner. Returns how many went.
    pub async fn delete_sign_ins(&self, users: &std::collections::HashSet<String>) -> Result<u64> {
        if users.is_empty() {
            return Ok(0);
        }
        let rows: Vec<(String, Vec<u8>)> =
            sqlx::query_as("SELECT key,value FROM docs WHERE key>='auth:' AND key<'auth;'")
                .fetch_all(self.accounts)
                .await?;
        let mut deleted = 0;
        for (key, blob) in rows {
            let owner = self.unseal(&blob)?["user_id"].as_str().map(str::to_owned);
            if owner.is_some_and(|owner| users.contains(&owner)) {
                deleted += sqlx::query("DELETE FROM docs WHERE key=? AND value=?")
                    .bind(&key)
                    .bind(&blob)
                    .execute(self.accounts)
                    .await?
                    .rows_affected();
            }
        }
        Ok(deleted)
    }
    /// One bounded step of the sweep that removes ended sign-in records: up to `batch` records
    /// after the key `after`, in key order, each decrypted to read its end; those that ended
    /// before `now` go (only while unchanged, so a sign-in renewed meanwhile stays). Returns
    /// how many went and the key to continue after, or `None` once the sweep reached the end.
    pub async fn prune_ended_sign_ins(
        &self,
        after: &str,
        batch: u32,
        now: u64,
    ) -> Result<(u64, Option<String>)> {
        let rows: Vec<(String, Vec<u8>)> = sqlx::query_as(
            "SELECT key,value FROM docs WHERE key>? AND key<'auth;' ORDER BY key LIMIT ?",
        )
        .bind(after.max("auth:"))
        .bind(i64::from(batch.max(1)))
        .fetch_all(self.accounts)
        .await?;
        let next = (rows.len() == batch.max(1) as usize)
            .then(|| rows.last().map(|(key, _)| key.clone()))
            .flatten();
        let mut deleted = 0;
        for (key, blob) in rows {
            // Sign-in records only: `auth:` and a token digest, never another `auth:` document.
            let digest = &key["auth:".len()..];
            if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            // An unreadable record is left for the request path to refuse, never a reason to
            // stop the sweep.
            let ended = self
                .unseal(&blob)
                .is_ok_and(|doc| doc["expires"].as_u64().is_some_and(|end| end <= now));
            if ended {
                deleted += sqlx::query("DELETE FROM docs WHERE key=? AND value=?")
                    .bind(&key)
                    .bind(&blob)
                    .execute(self.accounts)
                    .await?
                    .rows_affected();
            }
        }
        Ok((deleted, next))
    }
    /// Ends the sign-in of `token` and the notification devices opened under it.
    pub async fn logout(&self, token: &str) -> Result<()> {
        if let Some(key) = self.own_key(token) {
            self.end_devices(&key, End::SignedOut).await;
            let mut tx = self.accounts.begin().await?;
            sqlx::query("DELETE FROM docs WHERE key=?")
                .bind(&key)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            self.end_devices(&key, End::SignedOut).await;
        }
        Ok(())
    }
}

impl<C: RecordCodec> Repository<'_, C> {
    /// Revokes one sign-in (the Revoke buttons) and the notification devices opened under it.
    pub(crate) async fn delete_auth_key(&self, key: &str) -> Result<()> {
        anyhow::ensure!(key.starts_with("auth:"), "Invalid authentication key");
        self.end_devices(key, End::Revoked).await;
        let mut tx = self.accounts.begin().await?;
        sqlx::query("DELETE FROM docs WHERE key=?")
            .bind(key)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.end_devices(key, End::Revoked).await;
        Ok(())
    }
    /// Ends the notification devices opened under the cookie `token`, of whichever group it is.
    pub async fn end_devices_of(&self, token: &str) {
        if let Some(key) = session_key(token) {
            self.end_devices(&key, End::SignedOut).await;
        }
    }
    /// Ends the notification devices opened under the sign-in `key`. They are kept in `app.db` and
    /// the sign-in is an account record, so this is a write of its own, made twice: before the
    /// sign-in is deleted, so that a stop right after the deletion leaves no device on, and after
    /// it, for a device turned on in between. A failure never keeps the sign-in: the sender's
    /// checks and the hourly clean-up end what is left, until the sign-in's normal end.
    async fn end_devices(&self, key: &str, end: End) {
        let ended = async {
            let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
            end_sign_in(&mut tx, key, end).await?;
            anyhow::Ok(tx.commit().await?)
        };
        if ended.await.is_err() {
            tracing::warn!("Notification devices of an ended sign-in are left to the clean-up");
        }
    }
}

impl RegistrationMode {
    pub fn from_legacy(legacy: Option<&Value>) -> Self {
        if legacy.and_then(|v| v["access_mode"].as_str()) == Some("public_registered") {
            Self::Open
        } else {
            Self::Restricted
        }
    }
    pub const fn policy_name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Restricted => "restricted",
        }
    }
    pub fn write_policy(self, policy: &mut Value) -> Result<()> {
        anyhow::ensure!(policy.is_object(), "Invalid registration policy");
        policy["registration"] = json!(self.policy_name());
        Ok(())
    }
}

/// Session snapshot pending the host's live Access admission check.
pub struct SessionCandidate {
    identity: Identity,
    document: Value,
    key: String,
    state: Value,
    generation_matches: bool,
    auth_epoch: Option<i64>,
    record: Vec<u8>,
}
impl SessionCandidate {
    /// The sign-in record's sealed bytes as read, for later unchanged-record checks.
    pub fn record(&self) -> &[u8] {
        &self.record
    }
    /// The account's `auth_epoch` read together with the record this candidate came from.
    pub fn auth_epoch(&self) -> Option<i64> {
        self.auth_epoch
    }
    pub fn account_state(&self) -> &Value {
        &self.state
    }
    pub fn guest(&self) -> bool {
        self.state["role"] == "guest"
    }
    pub fn finish(self) -> Option<AuthenticatedSession> {
        self.generation_matches.then_some(AuthenticatedSession {
            identity: self.identity,
            document: self.document,
            key: self.key,
        })
    }
}
impl<C: RecordCodec> Repository<'_, C> {
    /// The account's `auth_epoch` while sign-in record `key` still holds the sealed bytes
    /// `record` (one indexed read, no decryption); `None` means the remembered identity is
    /// stale or the sign-in ended.
    pub async fn sign_in_epoch(&self, user: &str, key: &str, record: &[u8]) -> Result<Option<i64>> {
        crate::account_rows::sign_in_epoch(self.accounts, user, key, record).await
    }
    /// Access page authorization deliberately precedes generation validation in browser middleware.
    pub async fn inspect_session(&self, token: &str, now: u64) -> Result<Option<SessionCandidate>> {
        let Some(key) = self.own_key(token) else {
            return Ok(None);
        };
        self.inspect_session_key(&key, now).await
    }
    async fn inspect_session_key(&self, key: &str, now: u64) -> Result<Option<SessionCandidate>> {
        if !key.starts_with("auth:") {
            return Ok(None);
        }
        let blob: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(key)
            .fetch_optional(self.accounts)
            .await?;
        let Some(record) = blob else {
            return Ok(None);
        };
        let document = self.unseal(&record)?;
        if document["expires"].as_u64().unwrap_or(0) <= now {
            return Ok(None);
        }
        let user = document["user_id"].as_str().unwrap_or("admin");
        let Some((blob, auth_epoch)) =
            crate::account_rows::record_with_epoch(self.accounts, user).await?
        else {
            return Ok(None);
        };
        let account = self.unseal(&blob)?;
        let Ok(identity) = crate::identity(&account) else {
            return Ok(None);
        };
        if identity.user_id != user
            || identity.status != AccountStatus::Active
            || account["is_approved"] != true
        {
            return Ok(None);
        }
        let generation_matches = document["generation"] == account["generation"];
        Ok(Some(SessionCandidate {
            identity,
            document,
            key: key.to_owned(),
            state: crate::access_records::state(&account),
            generation_matches,
            auth_epoch,
            record,
        }))
    }

    /// Consumers retain resource authorization; Accounts owns browser-session liveness.
    pub async fn session_reference_live(
        &self,
        key: &str,
        user: &str,
        generation: &Value,
        now: u64,
    ) -> Result<bool> {
        let Some(candidate) = self.inspect_session_key(key, now).await? else {
            return Ok(false);
        };
        if candidate.identity.user_id != user || &candidate.document["generation"] != generation {
            return Ok(false);
        }
        Ok(candidate.finish().is_some())
    }
    pub async fn authenticate_session(
        &self,
        token: &str,
        now: u64,
        mode: RegistrationMode,
    ) -> Result<Option<AuthenticatedSession>> {
        let Some(candidate) = self.inspect_session(token, now).await? else {
            return Ok(None);
        };
        if candidate.guest() && mode != RegistrationMode::Open {
            return Ok(None);
        }
        Ok(candidate.finish())
    }
}

impl<C: RecordCodec> Repository<'_, C> {
    pub(crate) async fn auth_document(&self, token: &str) -> Result<Option<Value>> {
        let Some(key) = self.own_key(token) else {
            return Ok(None);
        };
        let blob: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(key)
            .fetch_optional(self.accounts)
            .await?;
        blob.as_ref().map(|blob| self.unseal(blob)).transpose()
    }
    /// The stored sign-in record `key`, whatever its state (callers compare generation and
    /// end); `None` for any key that is not `auth:`.
    pub async fn sign_in_record(&self, key: &str) -> Result<Option<Value>> {
        if !key.starts_with("auth:") {
            return Ok(None);
        }
        let blob: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(key)
            .fetch_optional(self.accounts)
            .await?;
        blob.as_ref().map(|blob| self.unseal(blob)).transpose()
    }
    /// Whether the sign-in record `key` exists (no decryption, no expiry check).
    pub async fn sign_in_exists(&self, key: &str) -> Result<bool> {
        if !key.starts_with("auth:") {
            return Ok(false);
        }
        Ok(
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM docs WHERE key=?)")
                .bind(key)
                .fetch_one(self.accounts)
                .await?,
        )
    }
}

impl RegistrationMode {
    pub const fn access_mode_name(self) -> &'static str {
        match self {
            Self::Open => "public_registered",
            Self::Restricted => "admin_approval",
        }
    }
}

impl<C: RecordCodec> Repository<'_, C> {
    /// The host supplies its inspected generation; never refresh a revoked browser authority.
    /// The record names its kind, agent and allowed sessions, so requests made with it are
    /// recognised as an agent browser's.
    pub async fn issue_trusted_browser_session(
        &self,
        user: &str,
        expected_generation: &str,
        now: u64,
        user_agent: &str,
        duration: u64,
        binding: AgentBrowserBinding<'_>,
    ) -> Result<crate::IssuedSession> {
        let identity = self.trusted_caller(user, expected_generation).await?;
        self.issue_versioned_session(
            &identity,
            expected_generation,
            now,
            user_agent,
            duration,
            Some(binding),
        )
        .await
    }
    /// The view-only sign-in of an agent's browser while it checks its own draft
    /// (docs/live-preview.md): an agent browser's record that also names the run it ends with.
    /// The caller decides who may have one; code that does not know `draft` sees an ordinary
    /// agent browser.
    ///
    /// # Errors
    /// An unavailable account, a malformed run id, or a store failure.
    pub async fn issue_draft_browser_session(
        &self,
        user: &str,
        expected_generation: &str,
        now: u64,
        duration: u64,
        binding: AgentBrowserBinding<'_>,
        run_id: &str,
    ) -> Result<crate::IssuedSession> {
        anyhow::ensure!(
            (1..=64).contains(&run_id.len())
                && run_id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'),
            "Invalid draft sign-in binding"
        );
        let identity = self.trusted_caller(user, expected_generation).await?;
        self.issue_record(
            &identity,
            expected_generation,
            now,
            "Browser Control draft check",
            duration,
            json!({"kind": crate::AGENT_BROWSER_KIND,
                "agent_id": binding.agent_id,
                "allowed_session_ids": binding.allowed_session_ids,
                "draft": {"run_id": run_id}}),
        )
        .await
    }
    /// The active account `user` at the generation the host inspected.
    async fn trusted_caller(&self, user: &str, expected_generation: &str) -> Result<Identity> {
        let account = self
            .account_by_id(user)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Caller unavailable"))?;
        let identity = crate::identity(&account)?;
        anyhow::ensure!(
            identity.user_id == user
                && identity.status == AccountStatus::Active
                && account["is_approved"] == true
                && account["generation"] == expected_generation,
            "Caller unavailable"
        );
        Ok(identity)
    }
    /// Existing one-time grant repair: Access supplies the role and target tier; identity is unchanged.
    pub async fn initialize_tier_assignment_in(
        &self,
        tx: &mut crate::AccountTransaction,
        role: &str,
        tier: &str,
    ) -> Result<()> {
        anyhow::ensure!(
            crate::valid_id(role) && crate::valid_id(tier),
            "Invalid initial account assignment"
        );
        let rows: Vec<(String, Vec<u8>)> =
            sqlx::query_as("SELECT user_id,value FROM user_accounts")
                .fetch_all(&mut *tx.0)
                .await?;
        for (id, blob) in rows {
            let mut account = self.unseal(&blob)?;
            if account["role"] != role || account["tier_id"] == tier {
                continue;
            }
            account["tier_id"] = json!(tier);
            account["access_revision"] = json!(account["access_revision"]
                .as_u64()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("Account revision overflow"))?);
            crate::account_rows::update(&mut tx.0, &id, None, &self.seal(&account)?).await?;
        }
        Ok(())
    }
}
