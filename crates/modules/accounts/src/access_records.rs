//! Transaction operations for Accounts records; Access supplies validated grants.
use crate::{AccountStatus, RecordCodec, Repository};
use anyhow::{anyhow, ensure, Result};
use serde_json::{json, Value};
use sqlx::{Sqlite, Transaction};

/// Two accounts as they are stored. Every save encrypts a record afresh, so two equal readings
/// mean that neither record was saved, removed or made again between them.
#[derive(Clone, PartialEq, Eq)]
pub struct StoredAccounts {
    pub caller: Option<Vec<u8>>,
    pub owner: Option<Vec<u8>>,
}

/// One account in work over several, which one damaged record must not stop (#984), nor a
/// client's file that cannot be opened. `Unreadable`
/// is not `Gone`: skip it where nothing depends on it, and never delete, allow or count by it.
#[derive(Clone, Debug, PartialEq)]
pub enum ListedAccount {
    Gone,
    Unreadable,
    Whole(Value),
}
impl ListedAccount {
    /// The account's state, if there is one that can be read.
    #[must_use]
    pub fn whole(self) -> Option<Value> {
        match self {
            Self::Whole(account) => Some(account),
            Self::Gone | Self::Unreadable => None,
        }
    }
}

/// A write transaction on the database that holds the accounts. Its connection is private to this
/// crate, so nothing but account records can be written in it. No `Deref` and no public field:
/// either would let a caller put app.db statements here. Dropping it undoes its writes.
#[must_use]
pub struct AccountTransaction(pub(crate) Transaction<'static, Sqlite>);
impl AccountTransaction {
    pub async fn commit(self) -> Result<()> {
        Ok(self.0.commit().await?)
    }
}

/// Persisted authorization assignment supplied by Access, never evaluated by Accounts.
pub struct AccessMutation<'a> {
    pub expected_revision: u64,
    pub status: AccountStatus,
    pub role: &'a str,
    pub tier_id: &'a str,
    /// When the tier ends (Unix seconds) and the account returns to Free; `None` keeps it
    /// until changed. The `account_due` row that brings the change is the caller's.
    pub tier_until: Option<u64>,
    /// The tier's other sources and the catalog switch; `None` keeps the stored ones.
    pub sources: Option<TierSources<'a>>,
    pub profile_is_admin: bool,
}

/// Where an account's tier comes from beside the administrator's choice, and its catalog
/// switch (plus tier spec 3.4, 3.8), supplied by Access, never evaluated by Accounts.
pub struct TierSources<'a> {
    /// The administrator's own tier choice while a paid grant raises the account above it
    /// (`None`: `tier_id` is the administrator's choice).
    pub granted_tier: Option<&'a str>,
    /// The billing service's paid grant.
    pub paid: Option<PaidGrant<'a>>,
    /// Whether the account's agents may run catalog models (`None`: its tier's default).
    pub catalog_models: Option<bool>,
}

/// A paid grant: a tier until a time (Unix seconds), applied once per provider reference.
pub struct PaidGrant<'a> {
    pub tier: &'a str,
    pub until: u64,
    pub reference: &'a str,
}
pub(crate) fn state(value: &Value) -> Value {
    let mut result = serde_json::Map::new();
    for field in [
        "user_id",
        "username",
        "status",
        "role",
        "tier_id",
        "tier_until",
        "granted_tier",
        "paid",
        "catalog_models",
        "access_revision",
        "generation",
        "is_approved",
        "is_test_account",
        "outside_visitor",
    ] {
        if let Some(value) = value.get(field) {
            result.insert(field.into(), value.clone());
        }
    }
    Value::Object(result)
}
impl<C: RecordCodec> Repository<'_, C> {
    pub async fn begin(&self) -> Result<AccountTransaction> {
        Ok(AccountTransaction(self.accounts.begin().await?))
    }
    /// Takes the write lock first: for a transaction that reads before it writes (#743).
    pub async fn begin_immediate(&self) -> Result<AccountTransaction> {
        Ok(AccountTransaction(
            self.accounts.begin_with("BEGIN IMMEDIATE").await?,
        ))
    }
    /// One account audit row in the caller's account transaction.
    pub async fn audit_in(
        &self,
        tx: &mut AccountTransaction,
        kind: &str,
        payload: &Value,
    ) -> Result<()> {
        crate::repository::audit(&mut tx.0, self, kind, payload).await
    }
    /// The stored accounts of a caller and an agent's owner, as one moment of the database
    /// (one statement, nothing decrypted). An unreadable database is an error.
    pub async fn stored_accounts(
        &self,
        caller: &str,
        owner: Option<&str>,
    ) -> Result<StoredAccounts> {
        let (caller, owner) = sqlx::query_as(
            "SELECT (SELECT value FROM user_accounts WHERE user_id=?1),
                (SELECT value FROM user_accounts WHERE user_id=?2)",
        )
        .bind(caller)
        .bind(owner)
        .fetch_one(self.accounts)
        .await?;
        Ok(StoredAccounts { caller, owner })
    }
    /// [`Self::account_state`] of an account read by [`Self::stored_accounts`].
    pub fn stored_state(&self, stored: Option<&[u8]>) -> Result<Option<Value>> {
        stored
            .map(|stored| Ok(state(&self.unseal(stored)?)))
            .transpose()
    }
    pub async fn account_state(&self, id: &str) -> Result<Option<Value>> {
        Ok(self.account_by_id(id).await?.as_ref().map(state))
    }
    /// The record of `id` as work over several accounts takes it: one that opens and whose status,
    /// level and revision can be used. Everything else counts as a record that cannot be read.
    fn whole(&self, id: &str, blob: &[u8]) -> Result<Value> {
        let account = self.unseal(blob)?;
        self.names(&account, id)?;
        crate::usable(&account)?;
        Ok(account)
    }
    /// The account for work over several. Only a record that cannot be read ([`Self::whole`]) is
    /// `Unreadable`, and the log names it; a database that does not answer stays an error.
    pub async fn listed_account(&self, id: &str) -> Result<ListedAccount> {
        let blob: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT value FROM user_accounts WHERE user_id=?")
                .bind(id)
                .fetch_optional(self.accounts)
                .await?;
        Ok(match blob.map(|blob| self.whole(id, &blob)) {
            None => ListedAccount::Gone,
            Some(Ok(account)) => ListedAccount::Whole(state(&account)),
            Some(Err(error)) => {
                tracing::warn!(account = id, %error, "Skipped an account that cannot be read");
                ListedAccount::Unreadable
            }
        })
    }
    /// Whether the account exists: a primary-key lookup without decrypting its record.
    pub async fn account_exists(&self, id: &str) -> Result<bool> {
        Ok(
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM user_accounts WHERE user_id=?)")
                .bind(id)
                .fetch_one(self.accounts)
                .await?,
        )
    }
    pub async fn all_user_ids(&self) -> Result<Vec<String>> {
        Ok(
            sqlx::query_scalar("SELECT user_id FROM user_accounts ORDER BY user_id")
                .fetch_all(self.accounts)
                .await?,
        )
    }
    /// Changes when an account row is added (row count, highest rowid): a cache version for
    /// [`Self::all_user_ids`].
    pub async fn account_list_version(&self) -> Result<(i64, i64)> {
        Ok(
            sqlx::query_as("SELECT count(*),coalesce(max(rowid),0) FROM user_accounts")
                .fetch_one(self.accounts)
                .await?,
        )
    }
    /// Ids of accounts whose plain columns say guest (a guest's username is its id; not a test
    /// account, not `admin`), without decrypting; the caller re-checks each record.
    pub async fn guest_ids(&self) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT user_id FROM user_accounts \
             WHERE username=user_id AND is_test_account=0 AND user_id<>'admin'",
        )
        .fetch_all(self.accounts)
        .await?)
    }
    /// Whole account records (first 1,000 by username), for views that also need fields the
    /// public state leaves out, such as the administrator's address summary; and the ids of those
    /// among them that cannot be read.
    pub(crate) async fn list_account_records(&self) -> Result<(Vec<Value>, Vec<String>)> {
        let rows: Vec<(String, Vec<u8>)> =
            sqlx::query_as("SELECT user_id,value FROM user_accounts ORDER BY username LIMIT 1000")
                .fetch_all(self.accounts)
                .await?;
        let (mut readable, mut unreadable) = (Vec::new(), Vec::new());
        for (id, blob) in rows {
            match self.whole(&id, &blob) {
                Ok(account) => readable.push(account),
                Err(_) => unreadable.push(id),
            }
        }
        Ok((readable, unreadable))
    }
    async fn account_state_in(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        id: &str,
    ) -> Result<Option<Value>> {
        let blob: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT value FROM user_accounts WHERE user_id=?")
                .bind(id)
                .fetch_optional(&mut **tx)
                .await?;
        blob.as_ref()
            .map(|blob| Ok(state(&self.unseal(blob)?)))
            .transpose()
    }
    /// Locks the account row and returns its state (`None`: no such account).
    pub async fn lock_account_in(
        &self,
        tx: &mut AccountTransaction,
        id: &str,
    ) -> Result<Option<Value>> {
        crate::account_rows::lock(&mut tx.0, id).await?;
        self.account_state_in(&mut tx.0, id).await
    }
    /// The account's state as `tx` sees it, without taking the write lock.
    pub async fn read_account_in(
        &self,
        tx: &mut AccountTransaction,
        id: &str,
    ) -> Result<Option<Value>> {
        self.account_state_in(&mut tx.0, id).await
    }
    pub async fn all_account_states_in(
        &self,
        tx: &mut AccountTransaction,
    ) -> Result<Vec<(String, Value)>> {
        let rows: Vec<(String, Vec<u8>)> =
            sqlx::query_as("SELECT user_id,value FROM user_accounts")
                .fetch_all(&mut *tx.0)
                .await?;
        rows.into_iter()
            .map(|(id, blob)| Ok((id, state(&self.unseal(&blob)?))))
            .collect()
    }
    /// For a start, which one damaged record must not stop (#884): the accounts that can be read,
    /// and the ids of those that cannot. The caller leaves the second ones as they are; to
    /// everybody else they stay an error, never "no such account". When none can be read, that is
    /// an error here too: then the key or the file is wrong, not one record. The app's own test
    /// accounts do not count as read.
    pub async fn readable_account_states_in(
        &self,
        tx: &mut AccountTransaction,
    ) -> Result<(Vec<(String, Value)>, Vec<String>)> {
        let rows: Vec<(String, Vec<u8>)> =
            sqlx::query_as("SELECT user_id,value FROM user_accounts ORDER BY user_id")
                .fetch_all(&mut *tx.0)
                .await?;
        let (mut readable, mut unreadable, mut reason) = (Vec::new(), Vec::new(), None);
        for (id, blob) in rows {
            match self.unseal(&blob) {
                Ok(account) => readable.push((id, state(&account))),
                Err(error) => {
                    unreadable.push(id);
                    reason = Some(error);
                }
            }
        }
        let none_read = readable
            .iter()
            .all(|(_, account)| crate::is_test_account(account));
        match reason {
            Some(error) if none_read => {
                Err(error.context("None of the account records can be read"))
            }
            _ => Ok((readable, unreadable)),
        }
    }
    /// The id of every account whose record cannot be read.
    pub async fn unreadable_accounts(&self) -> Result<Vec<String>> {
        let rows: Vec<(String, Vec<u8>)> =
            sqlx::query_as("SELECT user_id,value FROM user_accounts ORDER BY user_id")
                .fetch_all(self.accounts)
                .await?;
        Ok(rows
            .into_iter()
            .filter(|(id, blob)| self.whole(id, blob).is_err())
            .map(|(id, _)| id)
            .collect())
    }
    /// Caller retains its transaction until the Access audit/assignment work also succeeds.
    pub async fn apply_access_in(
        &self,
        tx: &mut AccountTransaction,
        id: &str,
        update: AccessMutation<'_>,
    ) -> Result<Value> {
        ensure!(
            crate::valid_id(id) && crate::valid_id(update.tier_id) && update.expected_revision > 0,
            "Invalid account update"
        );
        ensure!(crate::valid_id(update.role), "Invalid account role");
        crate::account_rows::lock(&mut tx.0, id).await?;
        let blob: Vec<u8> = sqlx::query_scalar("SELECT value FROM user_accounts WHERE user_id=?")
            .bind(id)
            .fetch_optional(&mut *tx.0)
            .await?
            .ok_or_else(|| anyhow!("Account not found"))?;
        let mut account = self.unseal(&blob)?;
        let revision = account["access_revision"]
            .as_u64()
            .unwrap_or(if id == "admin" { 1 } else { 0 });
        ensure!(
            revision == update.expected_revision,
            "Account revision changed"
        );
        // A test account keeps the role and tier of its definition: never administrator.
        if crate::is_test_account(&account) {
            ensure!(
                update.role != "administrator"
                    && account["role"] == update.role
                    && account["tier_id"] == update.tier_id,
                "{}",
                crate::TEST_ACCOUNT_FIXED
            );
        }
        let before = account.clone();
        account["status"] = json!(update.status);
        account["role"] = json!(update.role);
        account["tier_id"] = json!(update.tier_id);
        match update.tier_until {
            Some(until) => account["tier_until"] = json!(until),
            None => {
                if let Some(record) = account.as_object_mut() {
                    record.remove("tier_until");
                }
            }
        }
        if let Some(sources) = &update.sources {
            ensure!(
                sources.granted_tier.is_none_or(crate::valid_id)
                    && sources
                        .paid
                        .as_ref()
                        .is_none_or(|paid| crate::valid_id(paid.tier) && !paid.reference.is_empty()),
                "Invalid account update"
            );
            let record = account
                .as_object_mut()
                .ok_or_else(|| anyhow!("Invalid account record"))?;
            match sources.granted_tier {
                Some(tier) => record.insert("granted_tier".into(), json!(tier)),
                None => record.remove("granted_tier"),
            };
            match &sources.paid {
                Some(paid) => record.insert(
                    "paid".into(),
                    json!({"tier":paid.tier,"until":paid.until,"reference":paid.reference}),
                ),
                None => record.remove("paid"),
            };
            match sources.catalog_models {
                Some(allowed) => record.insert("catalog_models".into(), json!(allowed)),
                None => record.remove("catalog_models"),
            };
        }
        // The catalog switch alone changes no right of the account: every new model call reads it
        // again. The revision then stays, or a tool already running or waiting for approval
        // would be refused because the plan changed.
        if !only_catalog_switch_changed(&before, &account) {
            account["access_revision"] = json!(revision
                .checked_add(1)
                .ok_or_else(|| anyhow!("Account revision overflow"))?);
        }
        // Role and tier apply from the next request through the access revision; only a
        // deactivation ends the account's sign-ins.
        if update.status != AccountStatus::Active {
            account["generation"] = json!(uuid::Uuid::new_v4().to_string());
        }
        account["is_approved"] = json!(update.status == AccountStatus::Active);
        crate::account_rows::update(&mut tx.0, id, None, &self.seal(&account)?).await?;
        let blob: Vec<u8> = sqlx::query_scalar("SELECT value FROM user_profiles WHERE user_id=?")
            .bind(id)
            .fetch_one(&mut *tx.0)
            .await?;
        let mut profile = self.unseal(&blob)?;
        profile["is_admin"] = json!(update.profile_is_admin);
        sqlx::query("UPDATE user_profiles SET value=? WHERE user_id=?")
            .bind(self.seal(&profile)?)
            .bind(id)
            .execute(&mut *tx.0)
            .await?;
        Ok(state(&account))
    }
    /// Makes a person who just signed up active in this group, where Access, which writes only the
    /// app's own accounts, does not reach.
    pub(crate) async fn activate_person(
        &self,
        id: &str,
        initial: crate::InitialAccess<'_>,
    ) -> Result<()> {
        initial.validate()?;
        let update = AccessMutation {
            expected_revision: 1,
            status: AccountStatus::Active,
            role: initial.role,
            tier_id: initial.tier_id,
            tier_until: None,
            sources: None,
            profile_is_admin: initial.profile_is_admin,
        };
        let mut tx = self.begin().await?;
        let account = self.apply_access_in(&mut tx, id, update).await?;
        let entry = json!({"user_id":id,"status":account["status"],"role":account["role"],
            "tier_id":account["tier_id"],"access_revision":account["access_revision"]});
        self.audit_in(&mut tx, "account_access_changed", &entry)
            .await?;
        tx.commit().await
    }
    pub async fn bump_access_version_in(
        &self,
        tx: &mut AccountTransaction,
        id: &str,
        expected: u64,
    ) -> Result<()> {
        crate::account_rows::lock(&mut tx.0, id).await?;
        let blob: Vec<u8> = sqlx::query_scalar("SELECT value FROM user_accounts WHERE user_id=?")
            .bind(id)
            .fetch_one(&mut *tx.0)
            .await?;
        let mut account = self.unseal(&blob)?;
        ensure!(
            account["access_revision"]
                .as_u64()
                .unwrap_or(if id == "admin" { 1 } else { 0 })
                == expected,
            "Account revision changed"
        );
        // A tier edit applies from the next request; it does not sign the tier's accounts out.
        account["access_revision"] = json!(expected
            .checked_add(1)
            .ok_or_else(|| anyhow!("Account revision overflow"))?);
        crate::account_rows::update(&mut tx.0, id, None, &self.seal(&account)?).await?;
        Ok(())
    }
    /// Existing startup import only: Access owns which initial grant is supplied. Whether there is
    /// an administrator; repeating it changes nothing. A record that cannot be read is left as it
    /// is: the administrator exists, and stays closed.
    pub async fn initialize_admin_assignment(
        &self,
        status: AccountStatus,
        role: &str,
        tier: &str,
    ) -> Result<bool> {
        let mut tx = self.begin_immediate().await?;
        let blob: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT value FROM user_accounts WHERE user_id='admin'")
                .fetch_optional(&mut *tx.0)
                .await?;
        let Some(blob) = blob else {
            return Ok(false);
        };
        let Ok(mut account) = self.unseal(&blob) else {
            return Ok(true);
        };
        if ["status", "role", "tier_id", "access_revision"]
            .iter()
            .any(|key| account[*key].is_null())
        {
            account["status"] = json!(status);
            account["role"] = json!(role);
            account["tier_id"] = json!(tier);
            account["access_revision"] = json!(1);
            crate::account_rows::update(&mut tx.0, "admin", None, &self.seal(&account)?).await?;
        }
        tx.commit().await?;
        Ok(true)
    }
}

/// Whether `after` differs from `before` only in the account's own "catalog models allowed"
/// value ([`TierSources::catalog_models`]).
fn only_catalog_switch_changed(before: &Value, after: &Value) -> bool {
    let without = |account: &Value| {
        let mut account = account.clone();
        account
            .as_object_mut()
            .and_then(|record| record.remove("catalog_models"));
        account
    };
    before["catalog_models"] != after["catalog_models"] && without(before) == without(after)
}

#[derive(Clone, Copy)]
pub struct InitialAccess<'a> {
    pub role: &'a str,
    pub tier_id: &'a str,
    pub profile_is_admin: bool,
}
impl InitialAccess<'_> {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            crate::valid_id(self.role) && crate::valid_id(self.tier_id),
            "Invalid initial account assignment"
        );
        Ok(())
    }
}

impl<C: RecordCodec> Repository<'_, C> {
    pub async fn account_state_by_username(&self, username: &str) -> Result<Option<Value>> {
        Ok(self
            .account_by_username(username)
            .await?
            .as_ref()
            .map(state))
    }
}
