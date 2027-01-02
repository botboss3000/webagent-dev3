//! Makes the group of accounts of a client's agent: its rows, its file, and the order of both
//! (docs/account-databases.md, "Groups for clients").
use crate::place;
use anyhow::{ensure, Context, Result};
use tokio::runtime::Handle;
use webagent_accounts::group_making as rows;
use webagent_accounts::groups::AccountsId;
use webagent_host_core::StoreCore;

/// The group for `agent` of `owner`, made if it is not there yet and `owner` has fewer than `most`. No agent uses it before the
/// caller links it, so a stop leaves at most an empty group, which the next try goes on with.
///
/// # Errors
/// `webagent_accounts::group_making::TooManyGroups`; or a file is there that is not this group's own empty one. It stays as it is.
pub async fn make(store: &StoreCore, owner: &str, agent: &str, most: u32) -> Result<AccountsId> {
    let (store, owner, agent) = (store.clone(), owner.to_owned(), agent.to_owned());
    let runtime = Handle::current();
    // On a thread for blocking work: this waits for a file lock and for the disk. There the future
    // also never changes threads, which the compiler cannot prove safe here (rust-lang/rust#100013).
    tokio::task::spawn_blocking(move || runtime.block_on(make_now(&store, &owner, &agent, most)))
        .await?
}
async fn make_now(store: &StoreCore, owner: &str, agent: &str, most: u32) -> Result<AccountsId> {
    let id = rows::id_for(owner, agent)?;
    let row = rows::begin(&store.app_pool, &id, owner, most).await?;
    if row.state == "in_use" {
        return Ok(id);
    }
    // One program and one request at a time makes a file.
    let _lock = place::starting(&store.root).await?;
    // Another request may have finished it meanwhile.
    let row = rows::begin(&store.app_pool, &id, owner, most).await?;
    if row.state == "in_use" {
        return Ok(id);
    }
    let path = place::database_file(&store.root, &id);
    if path.try_exists()? {
        let found = place::described(&path, &id)
            .await
            .with_context(|| format!("{} cannot be read", path.display()))?;
        ensure!(
            found.file_id == row.file_id && !found.in_use && !found.holds_accounts,
            "{} is not the empty file of this group; it was left as it is",
            path.display()
        );
    } else {
        place::make_file(
            &store.root,
            &store.app_pool,
            &store.codec,
            &id,
            &row.file_id,
        )
        .await?;
    }
    rows::finish(&store.app_pool, &id, &row.file_id).await?;
    Ok(id)
}
