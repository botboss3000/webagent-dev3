//! The rows of a client's group of accounts while it is made, and who may use it.
//!
//! The file is made by `webagent_accounts_host::group_making`.
use crate::groups::AccountsId;
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

/// The one group that can be made for `agent` of `owner`. Derived, so asking twice, or again after
/// a stop, always finds the same group and never makes a second one. Not a secret.
pub fn id_for(owner: &str, agent: &str) -> Result<AccountsId> {
    let mut digest = Sha256::new();
    for part in ["own accounts", owner, agent] {
        digest.update((part.len() as u64).to_be_bytes());
        digest.update(part);
    }
    let digits: String = digest.finalize()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    AccountsId::parse(&format!("acc_{digits}"))
}

/// A client's group as the application database knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupRow {
    pub owner_id: String,
    pub file_id: String,
    pub state: String,
}

pub async fn row(app: &SqlitePool, id: &AccountsId) -> Result<Option<GroupRow>> {
    let row: Option<(String, String, String)> =
        sqlx::query_as("SELECT owner_id,file_id,state FROM account_groups WHERE accounts_id=?")
            .bind(id.as_str())
            .fetch_optional(app)
            .await?;
    Ok(row.map(|(owner_id, file_id, state)| GroupRow {
        owner_id,
        file_id,
        state,
    }))
}

/// The owner has as many groups as one owner can have (`client_accounts.groups_per_owner`).
#[derive(Debug)]
pub struct TooManyGroups;
impl std::fmt::Display for TooManyGroups {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str(
            "The owner of this agent has as many separate groups of accounts as one owner can have. \
             An administrator can raise the limit",
        )
    }
}
impl std::error::Error for TooManyGroups {}

/// Before the file of `id` is made: says so, with the ID the file gets, unless an earlier try did.
/// `most` is how many groups `owner` can have. It is counted in the statement that adds the row,
/// so two requests at once cannot both take the last place.
///
/// # Errors
/// [`TooManyGroups`], or the group belongs to somebody else or is being deleted.
pub async fn begin(app: &SqlitePool, id: &AccountsId, owner: &str, most: u32) -> Result<GroupRow> {
    ensure!(!id.is_app(), "The app's own accounts are not made here");
    sqlx::query(
        "INSERT OR IGNORE INTO account_groups(accounts_id,owner_id,file_id,state,created_at)
        SELECT ?1,?2,?3,'making',unixepoch()
        WHERE (SELECT COUNT(*) FROM account_groups WHERE owner_id=?2)<?4",
    )
    .bind(id.as_str())
    .bind(owner)
    .bind(uuid::Uuid::new_v4().simple().to_string())
    .bind(most)
    .execute(app)
    .await?;
    let Some(row) = row(app, id).await? else {
        return Err(TooManyGroups.into());
    };
    ensure!(
        row.owner_id == owner,
        "The group of accounts {} belongs to somebody else",
        id.as_str()
    );
    ensure!(
        matches!(row.state.as_str(), "making" | "in_use"),
        "The group of accounts {} is {}",
        id.as_str(),
        row.state
    );
    Ok(row)
}

/// The file `file_id` of `id` is complete and on the disk: from now on the group can be used.
pub async fn finish(app: &SqlitePool, id: &AccountsId, file_id: &str) -> Result<()> {
    let done = sqlx::query(
        "UPDATE account_groups SET state='in_use'
        WHERE accounts_id=? AND file_id=? AND state='making'",
    )
    .bind(id.as_str())
    .bind(file_id)
    .execute(app)
    .await?;
    ensure!(
        done.rows_affected() == 1,
        "The group of accounts {} changed while it was made",
        id.as_str()
    );
    Ok(())
}

/// Whether nobody is in the client group `id`. The index has everybody, and somebody who is being
/// made before their account is there.
pub async fn is_empty(app: &SqlitePool, id: &AccountsId) -> Result<bool> {
    ensure!(!id.is_app(), "Only for a client's group");
    Ok(
        sqlx::query_scalar("SELECT NOT EXISTS(SELECT 1 FROM account_index WHERE accounts_id=?)")
            .bind(id.as_str())
            .fetch_one(app)
            .await?,
    )
}
