//! Groups of accounts: the app's own, and one for each client whose agents have accounts of
//! their own. The application database says which groups exist and who belongs to one.
//!
//! Opening a group's file is `webagent_accounts_host::groups`; docs/account-databases.md
//! describes the whole.
use crate::account_database::APP_ACCOUNTS;
use crate::{RecordCodec, Repository};
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use sqlx::{Row, SqlitePool};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// The ID of a group, in the only two forms there are. It names a folder and a file.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AccountsId(Cow<'static, str>);

impl AccountsId {
    /// The app's own accounts.
    pub const fn app() -> Self {
        Self(Cow::Borrowed(APP_ACCOUNTS))
    }
    /// # Errors
    /// Any text that is neither `app_accounts` nor `acc_` and 32 lower-case hex digits.
    pub fn parse(text: &str) -> Result<Self> {
        if text == APP_ACCOUNTS {
            return Ok(Self::app());
        }
        let digits = text.strip_prefix("acc_").unwrap_or_default();
        ensure!(
            digits.len() == 32
                && digits
                    .bytes()
                    .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f')),
            "Invalid ID of a group of accounts"
        );
        Ok(Self(Cow::Owned(text.to_owned())))
    }
    pub fn is_app(&self) -> bool {
        self.0 == APP_ACCOUNTS
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The clients' groups, and the mark of an index entry whose account is being made or deleted.
pub(crate) async fn schema(app: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS account_groups(accounts_id TEXT PRIMARY KEY,
            owner_id TEXT NOT NULL,file_id TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('making','in_use','deleting')),
            created_at INTEGER NOT NULL) WITHOUT ROWID",
    )
    .execute(app)
    .await?;
    let there: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('account_index') WHERE name='pending')",
    )
    .fetch_one(app)
    .await?;
    if !there {
        let added =
            sqlx::query("ALTER TABLE account_index ADD COLUMN pending INTEGER NOT NULL DEFAULT 0")
                .execute(app)
                .await;
        // Another program may have added it since.
        if let Err(error) = added {
            if !error.to_string().contains("duplicate column name") {
                return Err(error.into());
            }
        }
    }
    Ok(())
}

/// The ID of the file that holds the accounts of the client group `id`.
///
/// # Errors
/// The group is unknown, unfinished or being deleted: never a reason to use another one.
pub async fn file_of(app: &SqlitePool, id: &AccountsId) -> Result<String> {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT file_id,state FROM account_groups WHERE accounts_id=?")
            .bind(id.as_str())
            .fetch_optional(app)
            .await?;
    match row {
        Some((file_id, state)) if state == "in_use" => Ok(file_id),
        Some((_, state)) => bail!("The group of accounts {} is {state}", id.as_str()),
        None => bail!("The group of accounts {} is not known", id.as_str()),
    }
}

/// Every client group that has been finished, with the ID of its file.
pub async fn finished(app: &SqlitePool) -> Result<Vec<(AccountsId, String)>> {
    sqlx::query("SELECT accounts_id,file_id FROM account_groups WHERE state<>'making'")
        .fetch_all(app)
        .await?
        .iter()
        .map(|row| {
            Ok((
                AccountsId::parse(row.try_get("accounts_id")?)?,
                row.try_get("file_id")?,
            ))
        })
        .collect()
}

/// What the index says about somebody who is not among the app's own accounts.
#[derive(Debug, PartialEq, Eq)]
pub struct ClientEntry {
    pub group: AccountsId,
    /// The account is being made or deleted, or a stop left it so: only the group's file says
    /// whether it is there. Otherwise it is.
    pub pending: bool,
}

/// The client group of `user`; `None` when no client group has such an account. Ask only after
/// the app's own accounts: an entry of theirs counts as none here.
pub async fn client_entry(app: &SqlitePool, user: &str) -> Result<Option<ClientEntry>> {
    let row: Option<(String, bool)> = sqlx::query_as(
        "SELECT accounts_id,pending FROM account_index WHERE user_id=? AND accounts_id<>?",
    )
    .bind(user)
    .bind(APP_ACCOUNTS)
    .fetch_optional(app)
    .await?;
    row.map(|(group, pending)| {
        Ok(ClientEntry {
            group: AccountsId::parse(&group)?,
            pending,
        })
    })
    .transpose()
}

/// Everybody in the index of a client group, with the entry's `pending` mark, in ID order.
pub async fn client_users(app: &SqlitePool) -> Result<Vec<(String, bool)>> {
    Ok(sqlx::query_as(
        "SELECT user_id,pending FROM account_index WHERE accounts_id<>? ORDER BY user_id",
    )
    .bind(APP_ACCOUNTS)
    .fetch_all(app)
    .await?)
}

// A client group's index entry is there before its account and stays until after it, so "no
// entry" always means "no such account", unless one of the two files came from an older copy;
// each opening of the group puts that right. The app's own accounts
// keep the other order (`account_database.rs`): their file is always asked first.
impl<C: RecordCodec> Repository<'_, C> {
    /// Just before the transaction commits that makes `user` in a client group. A failure has
    /// to end that transaction.
    pub(crate) async fn expect_account(&self, user: &str) -> Result<()> {
        if !self.group.is_app() {
            sqlx::query("INSERT INTO account_index(user_id,accounts_id,pending) VALUES(?,?,1)")
                .bind(user)
                .bind(self.group.as_str())
                .execute(self.app_pool)
                .await?;
        }
        Ok(())
    }
    /// Just before the transaction commits that deletes `user` from a client group. A failure
    /// has to end that transaction.
    pub(crate) async fn expect_deletion(&self, user: &str) -> Result<()> {
        if !self.group.is_app() {
            sqlx::query("UPDATE account_index SET pending=1 WHERE user_id=? AND accounts_id=?")
                .bind(user)
                .bind(self.group.as_str())
                .execute(self.app_pool)
                .await?;
        }
        Ok(())
    }
    /// At every opening of a client group: its people missing in the index get an entry, and what
    /// a stop left unfinished is settled. An ID the index gives to another group is an error: one
    /// of the two files is not what it should be, so this one stays closed.
    pub async fn repair_client_index(&self) -> Result<()> {
        ensure!(!self.group.is_app(), "Only for a client's group");
        // The write lock of the group's file: nobody is being made or deleted in it meanwhile.
        let mut accounts = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        let there: HashSet<String> = sqlx::query_scalar("SELECT user_id FROM user_accounts")
            .fetch_all(&mut *accounts)
            .await?
            .into_iter()
            .collect();
        let entries: HashMap<String, bool> =
            sqlx::query_as("SELECT user_id,pending FROM account_index WHERE accounts_id=?")
                .bind(self.group.as_str())
                .fetch_all(self.app_pool)
                .await?
                .into_iter()
                .collect();
        let missing: Vec<&String> = there
            .iter()
            .filter(|id| !entries.contains_key(*id))
            .collect();
        let unfinished: Vec<&String> = entries
            .iter()
            .filter_map(|(id, pending)| pending.then_some(id))
            .collect();
        if !missing.is_empty() || !unfinished.is_empty() {
            let mut app = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
            for id in missing {
                sqlx::query("INSERT INTO account_index(user_id,accounts_id) VALUES(?,?)")
                    .bind(id)
                    .bind(self.group.as_str())
                    .execute(&mut *app)
                    .await
                    .context("An account is not in the index, or there under another group")?;
            }
            for id in unfinished {
                sqlx::query(if there.contains(id) {
                    "UPDATE account_index SET pending=0 WHERE user_id=? AND accounts_id=?"
                } else {
                    "DELETE FROM account_index WHERE user_id=? AND accounts_id=? AND pending=1"
                })
                .bind(id)
                .bind(self.group.as_str())
                .execute(&mut *app)
                .await?;
            }
            app.commit().await?;
        }
        accounts.rollback().await?;
        Ok(())
    }
    /// Whether `record` may be in this group's file. An administrator, a paid level and a test
    /// account are the app's own accounts alone, so a client's file that names one is refused at
    /// every read and write: nobody gets a right over the app from there.
    pub(crate) fn fits_group(&self, record: &Value) -> Result<()> {
        if self.group.is_app() {
            return Ok(());
        }
        let one_of = |field: &str, allowed: [&str; 2]| match &record[field] {
            Value::Null => true,
            Value::String(value) => allowed.contains(&value.as_str()),
            _ => false,
        };
        let not_set = |field: &str| matches!(record[field], Value::Null | Value::Bool(false));
        ensure!(
            record["user_id"] != "admin"
                && one_of("role", ["user", "guest"])
                && one_of("tier_id", ["free", "anonymous"])
                && one_of("granted_tier", ["free", "anonymous"])
                && record["paid"].is_null()
                && not_set("is_admin")
                && not_set("is_test_account"),
            "A record of the group {} has rights only the app's own accounts can have",
            self.group.as_str()
        );
        Ok(())
    }
    /// Whether the account record `record`, read from the row of `id`, is that person's own.
    pub(crate) fn names(&self, record: &Value, id: &str) -> Result<()> {
        ensure!(
            self.group.is_app() || record["user_id"] == id,
            "An account record of the group {} names somebody else",
            self.group.as_str()
        );
        Ok(())
    }
    /// Refuses what only the app's own accounts have: an administrator, test accounts.
    pub(crate) fn app_accounts_only(&self) -> Result<()> {
        ensure!(
            self.group.is_app(),
            "Only the app's own accounts can have this"
        );
        Ok(())
    }
}
