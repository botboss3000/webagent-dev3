//! The accounts of people who belong to a client group (docs/account-databases.md, "Groups for
//! clients"), as far as a decision about access needs them.
//!
//! An agent's owner is always among the app's own accounts; only the caller can be in a client
//! group. The index in the application database finds the caller's group and decides nothing: the
//! record in that group's file does, and [`crate::membership::group_admits`] says which agents a
//! group may reach. The host opens the file.
use crate::account_looks::Files;
use crate::storage::{RecordCodec, Repository};
use anyhow::{anyhow, bail, Result};
use serde_json::Value;
use sqlx::SqlitePool;
use std::{future::Future, pin::Pin};
pub use webagent_accounts::groups::AccountsId;
use webagent_accounts::StoredAccounts;

/// A client group's open file with its key. It stays open while this lives.
pub trait OpenAccounts: webagent_accounts::RecordCodec + Send + Sync {
    fn pool(&self) -> &SqlitePool;
}
pub type Opening<'a> =
    Pin<Box<dyn Future<Output = Result<Box<dyn OpenAccounts + 'a>>> + Send + 'a>>;
/// Opens exactly the named group or fails; never another one.
pub type OpenGroup<C> = for<'a> fn(&'a C, AccountsId) -> Opening<'a>;

/// Where a caller's account is.
pub enum CallerAccounts<'a> {
    App,
    Client(AccountsId, Box<dyn OpenAccounts + 'a>),
}
/// Whether somebody with an app account reaches an agent that uses the accounts of `agent`. `member`
/// is their stored membership of it, and `owns` whether they own it. The rule is the one that
/// decides every access.
///
/// # Errors
/// The stored membership is not what it should be.
pub fn app_account_stays(
    agent: &AccountsId,
    owns: bool,
    person: &crate::Principal,
    member: &Value,
) -> Result<bool> {
    crate::membership::group_admits(agent, &AccountsId::app(), owns, person, Some(member))
}

impl<'a, C: RecordCodec> Repository<'a, C> {
    /// Lets decisions read the accounts of client groups. Without it their people are refused.
    #[must_use]
    pub fn with_groups(mut self, open: OpenGroup<C>) -> Self {
        self.open_group = Some(open);
        self
    }

    /// The group the index names for `user`. Somebody it doesn't know counts as an app account:
    /// those are looked up in the app's file, which then decides whether they exist.
    pub(crate) fn group_named(user: &str, indexed: Option<&str>) -> Result<AccountsId> {
        match indexed {
            // The built-in administrator is only ever there, whatever the index says.
            Some(group) if user != "admin" => AccountsId::parse(group),
            _ => Ok(AccountsId::app()),
        }
    }

    /// The group of `user` by the index alone.
    pub(crate) async fn group_of(&self, user: &str) -> Result<AccountsId> {
        let indexed: Option<String> =
            sqlx::query_scalar("SELECT accounts_id FROM account_index WHERE user_id=?")
                .bind(user)
                .fetch_optional(self.app_pool)
                .await?;
        Self::group_named(user, indexed.as_deref())
    }

    pub(crate) async fn caller_accounts(&self, group: AccountsId) -> Result<CallerAccounts<'a>> {
        if group.is_app() {
            return Ok(CallerAccounts::App);
        }
        let open = self
            .open_group
            .ok_or_else(|| anyhow!("The accounts of client groups cannot be read here"))?;
        let accounts = open(self.codec, group.clone()).await?;
        Ok(CallerAccounts::Client(group, accounts))
    }

    pub(crate) fn files(&self, from: &CallerAccounts<'_>) -> Files {
        match from {
            CallerAccounts::App => self.accounts_pool.into(),
            CallerAccounts::Client(_, accounts) => Files::new(accounts.pool(), self.accounts_pool),
        }
    }

    /// Both accounts as stored now: one statement for app accounts, one per file otherwise.
    pub(crate) async fn read_accounts(
        &self,
        from: &CallerAccounts<'_>,
        caller: &str,
        owner: Option<&str>,
    ) -> Result<StoredAccounts> {
        let CallerAccounts::Client(group, accounts) = from else {
            return self.accounts().stored_accounts(caller, owner).await;
        };
        let caller = self
            .client_repository(group, accounts.as_ref())
            .stored_accounts(caller, None)
            .await?
            .caller;
        let owner = match owner {
            Some(owner) => self.accounts().stored_accounts(owner, None).await?.caller,
            None => None,
        };
        Ok(StoredAccounts { caller, owner })
    }

    /// The record of `caller` in a look, opened with the key of the file it came from. A record
    /// that names somebody else is an error.
    pub(crate) fn caller_state(
        &self,
        from: &CallerAccounts<'_>,
        stored: &StoredAccounts,
        caller: &str,
    ) -> Result<Option<Value>> {
        let record = stored.caller.as_deref();
        let account = match from {
            CallerAccounts::App => self.accounts().stored_state(record),
            CallerAccounts::Client(group, accounts) => self
                .client_repository(group, accounts.as_ref())
                .stored_state(record),
        }?;
        if account
            .as_ref()
            .is_some_and(|found| found["user_id"] != caller)
        {
            bail!("Account identity conflict");
        }
        Ok(account)
    }

    /// The account of `user`: one of the app's own, or else of the client group the index names.
    /// For what somebody may use; who may change something is asked of app accounts only.
    pub async fn account_of(&self, user: &str) -> Result<Option<Value>> {
        match self.account_by_id(user).await? {
            Some(account) => Ok(Some(account)),
            None => Ok(self.account_in_its_group(user).await?.1),
        }
    }

    /// The account of `user`, whichever group it belongs to, with that group.
    pub(crate) async fn account_in_its_group(
        &self,
        user: &str,
    ) -> Result<(AccountsId, Option<Value>)> {
        let group = self.group_of(user).await?;
        let from = self.caller_accounts(group.clone()).await?;
        let stored = self.read_accounts(&from, user, None).await?;
        Ok((group, self.caller_state(&from, &stored, user)?))
    }

    /// The client groups that can have somebody on `tier`.
    async fn groups_with_tier(&self, tier: &str) -> Result<Vec<AccountsId>> {
        // What `fits_group` lets a client's account be.
        if !["free", "anonymous"].contains(&tier) {
            return Ok(Vec::new());
        }
        let groups = webagent_accounts::groups::finished(self.app_pool).await?;
        Ok(groups.into_iter().map(|(group, _)| group).collect())
    }

    /// The people of `group` who are on `tier`; with `bump`, what they were granted counts no more.
    async fn clients_on_tier(
        &self,
        group: &AccountsId,
        tier: &str,
        bump: bool,
    ) -> Result<Vec<String>> {
        let CallerAccounts::Client(_, open) = self.caller_accounts(group.clone()).await? else {
            return Ok(Vec::new());
        };
        let accounts = self.client_repository(group, open.as_ref());
        let mut people = Vec::new();
        for id in accounts.all_user_ids().await? {
            let listed = accounts.listed_account(&id).await?.whole();
            if listed.is_some_and(|account| account["tier_id"] == tier) {
                people.push(id);
            }
        }
        if bump && !people.is_empty() {
            // One commit for the whole group: it can have thousands of guests.
            let mut tx = accounts.begin_immediate().await?;
            for id in &people {
                // Read again: somebody may have gone or changed since.
                if let Some(account) = accounts.read_account_in(&mut tx, id).await? {
                    let revision = crate::Principal::from_account(&account)?.access_revision;
                    accounts
                        .bump_access_version_in(&mut tx, id, revision)
                        .await?;
                }
            }
            tx.commit().await?;
        }
        Ok(people)
    }

    /// Everybody in client groups who is on `tier`; with `bump` after a change of it, as for the
    /// app's own accounts. Call that without the application's gate: it can take long. One group
    /// is open at a time, and one that cannot be used now is skipped and logged. That is safe:
    /// what was granted before the change also names the level's old revision and the old policy
    /// (`AccessRevision`), so it no longer counts, whatever the account says.
    pub async fn tier_clients(&self, tier: &str, bump: bool) -> Result<Vec<String>> {
        let mut people = Vec::new();
        for group in self.groups_with_tier(tier).await? {
            match self.clients_on_tier(&group, tier, bump).await {
                Ok(found) => people.extend(found),
                Err(error) => tracing::warn!(
                    group = group.as_str(),
                    error = format!("{error:#}"),
                    "Work over everybody skipped a client group"
                ),
            }
        }
        Ok(people)
    }

    fn client_repository<'b>(
        &'b self,
        group: &AccountsId,
        accounts: &'b (dyn OpenAccounts + 'b),
    ) -> webagent_accounts::Repository<'b, &'b (dyn OpenAccounts + 'b)> {
        webagent_accounts::Repository::new(accounts.pool(), self.app_pool, accounts)
            .in_group(group.clone())
    }
}
