//! An administrator of the app finds, suspends and restores the people in a client's group
//! (docs/account-databases.md, "Suspending somebody in a client's accounts"). The app's own accounts
//! are changed through Access, which also keeps their level.
use crate::access_records::ListedAccount;
use crate::{AccessMutation, AccountStatus, RecordCodec, Repository};
use anyhow::{anyhow, ensure, Result};
use serde_json::{json, Value};

/// The account is not as the administrator saw it, or is in a state that is not changed here.
#[derive(Debug)]
pub struct Refused(pub &'static str);
impl std::fmt::Display for Refused {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str(self.0)
    }
}
impl std::error::Error for Refused {}

impl<C: RecordCodec> Repository<'_, C> {
    /// Up to `most` people whose username starts with `start`, people before guests, as an
    /// administrator sees them.
    pub async fn people_named(&self, start: &str, most: u32) -> Result<Vec<Value>> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT user_id FROM user_accounts WHERE substr(username,1,length(?1))=?1
            ORDER BY username=user_id,username LIMIT ?2",
        )
        .bind(start)
        .bind(most)
        .fetch_all(self.accounts)
        .await?;
        let mut people = Vec::with_capacity(ids.len());
        for id in ids {
            people.extend(self.person_for_administrator(&id).await?);
        }
        Ok(people)
    }

    /// One person as an administrator sees them; `None` when nobody here has that ID.
    pub async fn person_for_administrator(&self, id: &str) -> Result<Option<Value>> {
        let account = match self.listed_account(id).await? {
            ListedAccount::Gone => return Ok(None),
            ListedAccount::Unreadable => {
                return Ok(Some(json!({"user_id":id,"status":"unreadable"})))
            }
            ListedAccount::Whole(account) => account,
        };
        let profile = self.listed_profile(id).await?.unwrap_or_default();
        Ok(Some(json!({"user_id":id,"username":account["username"],
            "display_name":profile["display_name"],"role":account["role"],
            "status":account["status"],"access_revision":account["access_revision"]})))
    }

    /// The person this client's own website knows as `subject`, compared exactly. Also while the
    /// sign-in from the website is switched off.
    pub async fn person_of_website(&self, subject: &str) -> Result<Option<Value>> {
        let Some(connection) = self.client_connection().await? else {
            return Ok(None);
        };
        let lookup = self.subject_lookup(&connection.id, subject).await?;
        let user: Option<String> = sqlx::query_scalar(
            "SELECT user_id FROM client_identities WHERE connection_id=? AND subject_lookup=?",
        )
        .bind(&connection.id)
        .bind(&lookup)
        .fetch_optional(self.accounts)
        .await?;
        match user {
            Some(user) => self.person_for_administrator(&user).await,
            None => Ok(None),
        }
    }

    /// Suspends an active person of this client's group, or restores a suspended one, in one
    /// transaction with its entry in the account history. Suspending ends every sign-in for good:
    /// restoring brings none of them back. Level and role stay.
    ///
    /// # Errors
    /// [`Refused`]; or this is the app's own group, or the record cannot be read or written.
    pub async fn set_suspended(
        &self,
        id: &str,
        expected_revision: u64,
        suspended: bool,
        administrator: &str,
    ) -> Result<Value> {
        ensure!(!self.is_app(), "Only for people in a client's accounts");
        let mut tx = self.begin_immediate().await?;
        let Some(account) = self.lock_account_in(&mut tx, id).await? else {
            return Err(Refused("This person has no account any more").into());
        };
        self.names(&account, id)?;
        if account["access_revision"].as_u64() != Some(expected_revision) {
            return Err(Refused("The account changed; reload and try again").into());
        }
        let (from, to) = if suspended {
            (AccountStatus::Active, AccountStatus::Suspended)
        } else {
            (AccountStatus::Suspended, AccountStatus::Active)
        };
        // Nobody who still waits for the owner's approval gets in this way.
        if crate::account_status(&account)? != from {
            return Err(Refused(if suspended {
                "Only an active account can be suspended"
            } else {
                "Only a suspended account can be restored"
            })
            .into());
        }
        let text = |field: &str| {
            account[field]
                .as_str()
                .ok_or_else(|| anyhow!("Account has no valid {field}"))
        };
        let update = AccessMutation {
            expected_revision,
            status: to,
            role: text("role")?,
            tier_id: text("tier_id")?,
            tier_until: account["tier_until"].as_u64(),
            sources: None,
            profile_is_admin: false,
        };
        let changed = self.apply_access_in(&mut tx, id, update).await?;
        let entry = json!({"user_id":id,"status":changed["status"],"role":changed["role"],
            "tier_id":changed["tier_id"],"access_revision":changed["access_revision"],
            "by":administrator});
        self.audit_in(&mut tx, "account_access_changed", &entry)
            .await?;
        tx.commit().await?;
        Ok(changed)
    }
}
