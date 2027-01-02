//! Which group of accounts an agent uses (docs/account-databases.md, "Groups for clients").
use crate::repository::{RecordCodec, Repository};
use anyhow::{bail, ensure, Result};

/// The group of accounts an agent uses, with the revision that says so.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentAccounts {
    pub accounts_id: String,
    pub revision: u64,
}

impl<C: RecordCodec> Repository<'_, C> {
    pub async fn accounts(&self) -> Result<AgentAccounts> {
        let row: Option<(String, i64)> =
            sqlx::query_as("SELECT accounts_id,revision FROM agents WHERE id=?")
                .bind(self.agent_id())
                .fetch_optional(self.pool())
                .await?;
        let Some((accounts_id, revision)) = row else {
            bail!("Agent not found");
        };
        Ok(AgentAccounts {
            accounts_id,
            revision: u64::try_from(revision)?,
        })
    }
    /// Gives the agent the accounts `to` instead of `from`. The only place that changes them, and
    /// the moment it counts: the next access check of anybody reads it. The revision goes up in
    /// the same statement, because a run in progress notices the change by it. Whether `to` may be
    /// used is the caller's to decide, under the application's gate.
    ///
    /// # Errors
    /// The agent was changed since `from` was read.
    pub async fn set_accounts(&self, from: &AgentAccounts, to: &str) -> Result<AgentAccounts> {
        ensure!(
            from.accounts_id != to,
            "The agent uses these accounts already"
        );
        let changed = sqlx::query(
            "UPDATE agents SET accounts_id=?,revision=revision+1,updated_at=strftime('%s','now')
            WHERE id=? AND revision=? AND accounts_id=?",
        )
        .bind(to)
        .bind(self.agent_id())
        .bind(i64::try_from(from.revision)?)
        .bind(&from.accounts_id)
        .execute(self.pool())
        .await?;
        if changed.rows_affected() != 1 {
            bail!("Agent revision changed");
        }
        Ok(AgentAccounts {
            accounts_id: to.to_owned(),
            revision: from.revision + 1,
        })
    }
}
