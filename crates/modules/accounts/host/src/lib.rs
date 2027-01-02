//! Accounts storage for the shared storage handle. Accounts owns the record SQL
//! (`webagent_accounts::Repository`); this crate binds it to `StoreCore`'s
//! account and application pools and codec. Root calls these methods on its `Store` through
//! `Deref` with this trait imported.
pub mod group_accounts;
pub mod group_making;
pub mod groups;
pub mod place;

use anyhow::Result;
use serde_json::Value;
use std::future::Future;
pub use webagent_accounts::ListedAccount;
use webagent_accounts::{RecordCodec, Repository};
use webagent_host_core::StoreCore;

/// The handle's codec as the Accounts record codec. A wrapper because the orphan
/// rule forbids implementing a foreign trait on the foreign `StoreCore` here.
#[derive(Clone, Copy)]
pub struct AccountsCodec<'a>(&'a StoreCore);

impl RecordCodec for AccountsCodec<'_> {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.0.seal_account(value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        self.0.unseal_account(value)
    }
    fn seal_app(&self, value: &Value) -> Result<Vec<u8>> {
        self.0.seal(value)
    }
    fn unseal_app(&self, value: &[u8]) -> Result<Value> {
        self.0.unseal(value)
    }
}

/// Accounts record access for one storage handle. Futures are `Send` so routes
/// and background tasks can hold them across awaits.
pub trait AccountsStore {
    /// The repository of the app's own accounts. The functions below, which take an account's
    /// ID, also find the accounts of a client group.
    fn accounts_repository(&self) -> Repository<'_, AccountsCodec<'_>>;
    /// Every account id, guests included, in id order.
    fn all_user_ids(&self) -> impl Future<Output = Result<Vec<String>>> + Send;
    /// Creates a guest account and returns its record.
    fn create_guest_account(&self) -> impl Future<Output = Result<Value>> + Send;
    /// Creates an ordinary account from an already hashed password.
    fn create_user_account<'a>(
        &'a self,
        username: &'a str,
        password_hash: &'a str,
    ) -> impl Future<Output = Result<Value>> + Send + 'a;
    /// Whether the built-in administrator account exists.
    fn has_admin_account(&self) -> impl Future<Output = Result<bool>> + Send;
    /// Whether the account exists, without reading its record. An error never means no.
    fn account_exists<'a>(&'a self, id: &'a str) -> impl Future<Output = Result<bool>> + Send + 'a;
    /// The account record for an id, if it exists.
    fn account_by_id<'a>(
        &'a self,
        id: &'a str,
    ) -> impl Future<Output = Result<Option<Value>>> + Send + 'a;
    /// The account for work over several, where one unreadable record is skipped and logged. So
    /// is everybody in a client group that cannot be opened: nobody knows whether they exist, and
    /// `Unreadable` says just that. Only when too many groups are open is it an error.
    fn listed_account<'a>(
        &'a self,
        id: &'a str,
    ) -> impl Future<Output = Result<ListedAccount>> + Send + 'a;
    /// The record of the app's own account with this username, if it exists.
    fn account_by_username<'a>(
        &'a self,
        name: &'a str,
    ) -> impl Future<Output = Result<Option<Value>>> + Send + 'a;
    /// The account's verified email address, only when verified and the account is active.
    fn verified_email<'a>(
        &'a self,
        id: &'a str,
    ) -> impl Future<Output = Result<Option<String>>> + Send + 'a;
    /// The profile record (display name, default agent, last sign-in) for an account id.
    fn user_profile<'a>(
        &'a self,
        id: &'a str,
    ) -> impl Future<Output = Result<Option<Value>>> + Send + 'a;
    /// [`Self::user_profile`] for lists of several people: a damaged one is `{"unreadable":true}`.
    fn listed_profile<'a>(
        &'a self,
        id: &'a str,
    ) -> impl Future<Output = Result<Option<Value>>> + Send + 'a;
}

impl AccountsStore for StoreCore {
    fn accounts_repository(&self) -> Repository<'_, AccountsCodec<'_>> {
        Repository::new(&self.accounts_pool, &self.app_pool, AccountsCodec(self))
    }
    async fn all_user_ids(&self) -> Result<Vec<String>> {
        let mut users = self.accounts_repository().all_user_ids().await?;
        let clients = groups::client_user_ids(self).await?;
        if !clients.is_empty() {
            users.extend(clients);
            users.sort_unstable();
        }
        Ok(users)
    }
    async fn create_guest_account(&self) -> Result<Value> {
        self.accounts_repository()
            .create_guest_account(webagent_access::initial_guest_access())
            .await
    }
    async fn create_user_account<'a>(
        &'a self,
        username: &'a str,
        password_hash: &'a str,
    ) -> Result<Value> {
        self.accounts_repository()
            .create_user_account(
                username,
                password_hash,
                webagent_access::initial_user_access(),
            )
            .await
    }
    async fn has_admin_account(&self) -> Result<bool> {
        self.accounts_repository().has_admin_account().await
    }
    async fn account_by_id<'a>(&'a self, id: &'a str) -> Result<Option<Value>> {
        if let Some(account) = self.accounts_repository().account_state(id).await? {
            return Ok(Some(account));
        }
        match groups::of_client(self, id).await? {
            Some(group) => group.repository().account_state(id).await,
            None => Ok(None),
        }
    }
    async fn listed_account<'a>(&'a self, id: &'a str) -> Result<ListedAccount> {
        let own = self.accounts_repository().listed_account(id).await?;
        if own != ListedAccount::Gone {
            return Ok(own);
        }
        let Some(entry) = groups::entry(self, id).await? else {
            return Ok(ListedAccount::Gone);
        };
        match groups::open(self, entry.group).await {
            Ok(group) => group.repository().listed_account(id).await,
            Err(error) if error.is::<webagent_storage::pool::Busy>() => Err(error),
            Err(error) => {
                tracing::warn!(
                    account = id,
                    error = format!("{error:#}"),
                    "Skipped an account whose group cannot be opened"
                );
                Ok(ListedAccount::Unreadable)
            }
        }
    }
    async fn account_exists<'a>(&'a self, id: &'a str) -> Result<bool> {
        Ok(self.accounts_repository().account_exists(id).await?
            || groups::client_exists(self, id).await?)
    }
    async fn account_by_username<'a>(&'a self, name: &'a str) -> Result<Option<Value>> {
        self.accounts_repository()
            .account_state_by_username(name)
            .await
    }
    async fn verified_email<'a>(&'a self, id: &'a str) -> Result<Option<String>> {
        if let Some(email) = self.accounts_repository().verified_email(id).await? {
            return Ok(Some(email));
        }
        match groups::of_client(self, id).await? {
            Some(group) => group.repository().verified_email(id).await,
            None => Ok(None),
        }
    }
    async fn user_profile<'a>(&'a self, id: &'a str) -> Result<Option<Value>> {
        if let Some(profile) = self.accounts_repository().user_profile(id).await? {
            return Ok(Some(profile));
        }
        match groups::of_client(self, id).await? {
            Some(group) => group.repository().user_profile(id).await,
            None => Ok(None),
        }
    }
    async fn listed_profile<'a>(&'a self, id: &'a str) -> Result<Option<Value>> {
        if let Some(profile) = self.accounts_repository().listed_profile(id).await? {
            return Ok(Some(profile));
        }
        match groups::of_client(self, id).await? {
            Some(group) => group.repository().listed_profile(id).await,
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod group_making_tests;
#[cfg(test)]
mod groups_tests;
#[cfg(test)]
mod place_tests;
#[cfg(test)]
mod tests;
