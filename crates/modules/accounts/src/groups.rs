//! Groups of accounts: the app's own, and one for each client whose agents have accounts of
//! their own. The application database says which groups exist and who belongs to one.
//!
//! Opening a group's file is `webagent_accounts_host::groups`; docs/account-databases.md
//! describes the whole.
use crate::account_database::APP_ACCOUNTS;
use crate::{RecordCodec, Repository};
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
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

/// The group named in front of `value`, a cookie or a one-time value, and the rest. The group
/// says where to look and is never a right: everything after that is checked in its file.
pub fn named_group(value: &str) -> Option<(AccountsId, &str)> {
    let (group, secret) = value.split_once('.')?;
    Some((AccountsId::parse(group).ok()?, secret))
}

/// The clients' groups, and the mark of an index entry whose account is being made or deleted.
pub(crate) async fn schema(app: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS account_groups(accounts_id TEXT PRIMARY KEY,
            owner_id TEXT NOT NULL,file_id TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('making','in_use','deleting')),
            created_at INTEGER NOT NULL) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS account_group_due(accounts_id TEXT NOT NULL,kind TEXT NOT NULL,
            next_due_at INTEGER NOT NULL,PRIMARY KEY(accounts_id,kind)) WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS account_group_due_at ON account_group_due(kind,next_due_at)",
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

/// Whether the client group `id` is there to be used. For a name somebody sent in: what the app
/// itself wrote down goes to [`file_of`], where a missing group is an error.
pub async fn usable(app: &SqlitePool, id: &AccountsId) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM account_groups WHERE accounts_id=? AND state='in_use')",
    )
    .bind(id.as_str())
    .fetch_one(app)
    .await?)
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

/// The clients' groups of accounts in the access policy (`client_accounts`).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct ClientAccounts {
    /// Accounts that can be created in one client's group in 24 hours, from all addresses.
    pub new_accounts_per_group_per_day: u32,
    /// Groups one owner can have. Every one that was ever made counts, whatever became of its
    /// agent, so making and deleting agents does not get round it.
    pub groups_per_owner: u32,
    /// Whether agents can be given accounts of their own. Switched off, agents that have them
    /// keep them and go on working; no further one gets any.
    pub enabled: bool,
}
impl Default for ClientAccounts {
    fn default() -> Self {
        Self {
            new_accounts_per_group_per_day: 200,
            groups_per_owner: 20,
            enabled: false,
        }
    }
}
impl ClientAccounts {
    /// Interpret the shared access-policy document; missing values take the defaults.
    pub fn from_policy(policy: &Value) -> Result<Self> {
        let Some(section) = policy.get("client_accounts") else {
            return Ok(Self::default());
        };
        let limits = serde_json::from_value::<Self>(section.clone())
            .map_err(|error| anyhow::anyhow!("Invalid client_accounts policy: {error}"))?;
        if !(1..=100_000).contains(&limits.new_accounts_per_group_per_day) {
            bail!("client_accounts.new_accounts_per_group_per_day must be 1..=100000");
        }
        if !(1..=10_000).contains(&limits.groups_per_owner) {
            bail!("client_accounts.groups_per_owner must be 1..=10000");
        }
        Ok(limits)
    }
}

/// Work that waits in the files of client groups, so a pass opens only those. The app's own
/// accounts are looked at in every pass and have no entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Due {
    /// Password reset requests and mail of account changes.
    Mail,
    /// Ended sign-ins, and details of the guest log that are kept for a limited time.
    CleanUp,
}
impl Due {
    const fn name(self) -> &'static str {
        match self {
            Self::Mail => "mail",
            Self::CleanUp => "clean_up",
        }
    }
}
/// How long a pass has for one group before another pass takes it up again, in seconds.
const DUE_AGAIN: i64 = 300;
/// Most groups one pass takes.
const DUE_GROUPS: i64 = 50;

/// A group taken for a pass. Say [`DueGroup::done`] when nothing was left; otherwise, also after
/// a stop, the group is due again in five minutes.
#[derive(Debug)]
pub struct DueGroup {
    pub group: AccountsId,
    kind: Due,
    until: i64,
}
impl DueGroup {
    /// Puts the group down for `at`, unless new work came in since it was taken.
    pub async fn again(&self, app: &SqlitePool, at: i64) -> Result<()> {
        sqlx::query(
            "UPDATE account_group_due SET next_due_at=?
            WHERE accounts_id=? AND kind=? AND next_due_at=?",
        )
        .bind(at)
        .bind(self.group.as_str())
        .bind(self.kind.name())
        .bind(self.until)
        .execute(app)
        .await?;
        Ok(())
    }
    /// Takes the group off the list, unless new work came in since it was taken.
    pub async fn done(&self, app: &SqlitePool) -> Result<()> {
        sqlx::query(
            "DELETE FROM account_group_due WHERE accounts_id=? AND kind=? AND next_due_at=?",
        )
        .bind(self.group.as_str())
        .bind(self.kind.name())
        .bind(self.until)
        .execute(app)
        .await?;
        Ok(())
    }
}

/// The client groups whose work of `kind` is due, longest first.
pub async fn take_due(app: &SqlitePool, kind: Due, now: i64) -> Result<Vec<DueGroup>> {
    let until = now + DUE_AGAIN;
    sqlx::query_scalar::<_, String>(
        "UPDATE account_group_due SET next_due_at=? WHERE kind=? AND accounts_id IN
            (SELECT accounts_id FROM account_group_due WHERE kind=? AND next_due_at<=?
            ORDER BY next_due_at LIMIT ?) RETURNING accounts_id",
    )
    .bind(until)
    .bind(kind.name())
    .bind(kind.name())
    .bind(now)
    .bind(DUE_GROUPS)
    .fetch_all(app)
    .await?
    .iter()
    .map(|group| {
        Ok(DueGroup {
            group: AccountsId::parse(group)?,
            kind,
            until,
        })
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

/// The group a browser cookie says its account is in ([`named_group`]); `None` for a value that
/// is no cookie of this app.
pub fn cookie_group(token: &str) -> Option<AccountsId> {
    let (group, secret) = named_group(token)?;
    (secret.len() == 36).then_some(group)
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
    /// Inside the transaction that leaves work of `kind` in a client group's file, due at `at`:
    /// written before that transaction commits, so a stop leaves no work nobody looks for. A pass
    /// that comes too early waits for the file's write lock.
    pub(crate) async fn expect_work(&self, kind: Due, at: i64) -> Result<()> {
        if !self.group.is_app() {
            sqlx::query(
                "INSERT INTO account_group_due(accounts_id,kind,next_due_at) VALUES(?,?,?)
                ON CONFLICT(accounts_id,kind) DO UPDATE SET
                next_due_at=MIN(next_due_at,excluded.next_due_at)",
            )
            .bind(self.group.as_str())
            .bind(kind.name())
            .bind(at)
            .execute(self.app_pool)
            .await?;
        }
        Ok(())
    }
    pub fn is_app(&self) -> bool {
        self.group.is_app()
    }
    /// `secret` with this group's name in front, as it is given out.
    pub(crate) fn with_group(&self, secret: &str) -> String {
        format!("{}.{secret}", self.group.as_str())
    }
    /// The part of `value` after the group's name; empty, which nothing accepts, when `value`
    /// names another group or none.
    pub(crate) fn own_secret<'v>(&self, value: &'v str) -> &'v str {
        named_group(value)
            .filter(|(group, _)| *group == self.group)
            .map_or("", |(_, secret)| secret)
    }
    /// What wrong passwords for `username` are counted under: equal names in two groups are two
    /// people. No username has a control character, so no name looks like a group's.
    pub(crate) fn attempt_name(&self, username: &str) -> String {
        if self.group.is_app() {
            username.to_owned()
        } else {
            format!("{}\n{username}", self.group.as_str())
        }
    }
    /// What a sign-in record keeps of the agent somebody signed in at: a client's person goes back
    /// to it. `agent` was checked by the host, which found this group through it.
    pub(crate) fn home(&self, agent: Option<&str>) -> Value {
        match agent.filter(|_| !self.group.is_app()) {
            Some(agent) => json!({"home_agent": agent}),
            None => json!({}),
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cookie_or_link_names_its_group_or_nothing() {
        let client = format!("acc_{}", "0a".repeat(16));
        let secret = uuid::Uuid::new_v4().to_string();
        for group in [APP_ACCOUNTS, client.as_str()] {
            let token = format!("{group}.{secret}");
            assert_eq!(cookie_group(&token).unwrap().as_str(), group);
            assert_eq!(named_group(&token).unwrap().1, secret);
        }
        // The cookie of an older version, and everything else that is none.
        for token in [
            secret.clone(),
            format!(".{secret}"),
            format!("acc_1.{secret}"),
            format!("other.{secret}"),
            format!("{}.{secret}", client.to_uppercase()),
            format!("{APP_ACCOUNTS}.{secret}0"),
            format!("{APP_ACCOUNTS}.{client}.{secret}"),
            String::new(),
        ] {
            assert!(cookie_group(&token).is_none(), "{token}");
        }
    }

    #[test]
    fn the_sign_up_limit_of_a_group_is_checked() {
        let read = |value| ClientAccounts::from_policy(&json!({"client_accounts": value}));
        let usual = ClientAccounts::from_policy(&json!({})).unwrap();
        assert_eq!(usual.new_accounts_per_group_per_day, 200);
        assert_eq!(usual.groups_per_owner, 20);
        let own = read(json!({"new_accounts_per_group_per_day": 7})).unwrap();
        assert_eq!(own.new_accounts_per_group_per_day, 7);
        // Off until somebody switches it on.
        assert!(!usual.enabled && read(json!({"enabled": true})).unwrap().enabled);
        for wrong in [
            json!({"new_accounts_per_group_per_day": 0}),
            json!({"groups_per_owner": 0}),
            json!({"groups_per_owner": 10_001}),
            json!({"new_accounts_per_group_per_day": 100_001}),
            json!({"new_accounts": 5}),
            json!(5),
        ] {
            assert!(read(wrong.clone()).is_err(), "{wrong}");
        }
    }
}
