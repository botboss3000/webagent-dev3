//! Accounts of the clients' groups, found through the index in the application database.
//!
//! "No such account" is said only when the index has no entry, or when the group's file was read
//! and has none. A group that is unknown, unfinished, missing or unreadable is an error: some
//! callers delete a person's files when the account is gone.
use crate::place;
use anyhow::Result;
use serde_json::Value;
use webagent_accounts::groups::{self, AccountsId};
use webagent_accounts::{RecordCodec, Repository};
use webagent_host_core::account_groups::GroupUse;
use webagent_host_core::StoreCore;

/// A client group's accounts, open as long as this lives.
pub struct ClientGroup<'a> {
    store: &'a StoreCore,
    id: AccountsId,
    open: GroupUse,
}

/// A client group's key beside the installation key.
pub struct GroupCodec<'a>(&'a ClientGroup<'a>);
impl RecordCodec for GroupCodec<'_> {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.0.open.cipher.seal(value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        self.0.open.cipher.unseal(value)
    }
    fn seal_app(&self, value: &Value) -> Result<Vec<u8>> {
        self.0.store.seal(value)
    }
    fn unseal_app(&self, value: &[u8]) -> Result<Value> {
        self.0.store.unseal(value)
    }
}

impl ClientGroup<'_> {
    #[cfg(test)]
    pub(crate) fn pool(&self) -> &sqlx::SqlitePool {
        &self.open.pool
    }
    pub fn repository(&self) -> Repository<'_, GroupCodec<'_>> {
        Repository::new(&self.open.pool, &self.store.app_pool, GroupCodec(self))
            .in_group(self.id.clone())
    }
}

/// Opens the client group `id` as the application database knows it now.
///
/// # Errors
/// Any reason not to use exactly this group; `webagent_storage::pool::Busy` when too many are in
/// use.
pub async fn open(store: &StoreCore, id: AccountsId) -> Result<ClientGroup<'_>> {
    let file_id = groups::file_of(&store.app_pool, &id).await?;
    let open = store
        .accounts_place
        .groups
        .get_or_open(id.as_str(), &file_id, || {
            place::open_group(&store.root, &store.app_pool, &store.codec, &id, &file_id)
        })
        .await?;
    Ok(ClientGroup { store, id, open })
}

/// The index entry of `user`, who is not among the app's own accounts. The built-in
/// administrator is only ever there, whatever the index says.
async fn entry(store: &StoreCore, user: &str) -> Result<Option<groups::ClientEntry>> {
    if user == "admin" {
        return Ok(None);
    }
    groups::client_entry(&store.app_pool, user).await
}

/// The group of `user`, who is not among the app's own accounts; `None` when nobody has that ID.
pub(crate) async fn of_client<'a>(
    store: &'a StoreCore,
    user: &str,
) -> Result<Option<ClientGroup<'a>>> {
    match entry(store, user).await? {
        Some(entry) => Ok(Some(open(store, entry.group).await?)),
        None => Ok(None),
    }
}

/// Whether a client group has the account `user`. A settled index entry is enough, so a scan
/// over everybody opens no group.
pub(crate) async fn client_exists(store: &StoreCore, user: &str) -> Result<bool> {
    match entry(store, user).await? {
        None => Ok(false),
        Some(entry) if !entry.pending => Ok(true),
        Some(entry) => {
            let group = open(store, entry.group).await?;
            group.repository().account_exists(user).await
        }
    }
}

/// Everybody in the clients' groups, in ID order. An entry that a stop left without an account is
/// left out; one that cannot be looked at stays in, because that person may be there.
pub async fn client_user_ids(store: &StoreCore) -> Result<Vec<String>> {
    let mut users = Vec::new();
    for (user, pending) in groups::client_users(&store.app_pool).await? {
        if pending {
            match client_exists(store, &user).await {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    tracing::warn!(
                        error = format!("{error:#}"),
                        "An account of a client group cannot be looked at"
                    );
                }
            }
        }
        users.push(user);
    }
    Ok(users)
}
