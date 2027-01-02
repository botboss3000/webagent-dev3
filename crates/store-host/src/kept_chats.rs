//! Every chat there is, for the clean-up of what deleted chats left behind.
use crate::Store;
use anyhow::Result;
use webagent_accounts_host::groups::unless_client;
use webagent_accounts_host::AccountsStore;

/// The IDs of the chats of everybody that are not deleted.
///
/// # Errors
/// The chats of one person could not be listed: what belongs to them would look left over.
pub async fn ids(store: &Store) -> Result<Vec<String>> {
    let mut kept = Vec::new();
    for user in store.all_user_ids().await? {
        let opened = store.for_user(&user).await;
        let sessions = match unless_client(store, &user, opened).await? {
            Some(own) => own.list("session:").await?,
            // Their group's file cannot be opened; their chats are in a file of their own.
            None => {
                let file = store.root.join(format!("user_data/{user}/{user}.db"));
                if !file.try_exists()? {
                    continue;
                }
                store.open_user(&user).await?.list("session:").await?
            }
        };
        kept.extend(
            sessions
                .iter()
                .filter(|session| session["status"] != "deleted")
                .filter_map(|session| session["id"].as_str().map(str::to_owned)),
        );
    }
    Ok(kept)
}
