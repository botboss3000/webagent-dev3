//! Preserve guest identity while assigning the installation's Anonymous ceiling.
use crate::StorageStore;
use anyhow::Result;
use serde_json::json;
use webagent_accounts_host::AccountsStore;
impl StorageStore {
    pub async fn reconcile_guest_account_levels(&self) -> Result<()> {
        let marker = "migration:guest_account_levels_v1";
        let done: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(marker)
            .fetch_optional(&self.app_pool)
            .await?;
        if done.is_some() {
            return Ok(());
        }
        // The accounts first, then the marker: a crash in between repeats an assignment that
        // leaves guests it already moved as they are.
        let assignment = webagent_access::initial_guest_access();
        let accounts = self.accounts_repository();
        let mut tx = accounts.begin_immediate().await?;
        accounts
            .initialize_tier_assignment_in(&mut tx, assignment.role, assignment.tier_id)
            .await?;
        tx.commit().await?;
        sqlx::query("INSERT OR IGNORE INTO docs(key,value) VALUES(?,?)")
            .bind(marker)
            .bind(self.seal(&json!({"version":1}))?)
            .execute(&self.app_pool)
            .await?;
        Ok(())
    }
    /// One test account per signed-in tier of the live policy (never administrator; the
    /// anonymous tier's test visitor is a fresh guest per sign-in). Idempotent; a tier whose
    /// reserved username a person already holds is left alone with a warning.
    pub async fn ensure_test_accounts(&self) -> Result<()> {
        let policy = webagent_access::storage::Repository::new(
            &self.root,
            &self.app_pool,
            &self.accounts_pool,
            &self.agent_pool,
            &self.agent_id,
            &self.user_id,
            &self.core,
        )
        .read_access_policy()?;
        let tiers: Vec<String> = policy["tiers"]
            .as_object()
            .map(|tiers| tiers.keys().cloned().collect())
            .unwrap_or_default();
        for tier in tiers {
            let role = webagent_access::Role::for_tier(&tier);
            if role != webagent_access::Role::User {
                continue;
            }
            match self
                .accounts_repository()
                .ensure_test_account(&tier, "user")
                .await
            {
                Ok(Some(_)) => {}
                Ok(None) => {
                    tracing::warn!(tier=%tier,"Test account username is held by another account; not created")
                }
                Err(error) => tracing::warn!(tier=%tier,error=%error,"Test account not created"),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// A stop between the accounts and the marker: the next start repeats it and changes nothing.
    #[tokio::test]
    async fn guest_levels_repeat_after_a_stop_before_the_marker() {
        let root = tempfile::tempdir().unwrap();
        let core = webagent_host_core::test_support::store_core(root.path(), "admin").await;
        let store = StorageStore { core };
        let accounts = store.accounts_repository();
        accounts.initialize().await.unwrap();
        let mut access = webagent_access::initial_guest_access();
        access.tier_id = "free";
        let guest = accounts.create_guest_account(access).await.unwrap();
        let id = guest["user_id"].as_str().unwrap();
        sqlx::raw_sql(
            "CREATE TRIGGER marker_fails BEFORE INSERT ON docs \
             WHEN NEW.key='migration:guest_account_levels_v1' \
             BEGIN SELECT RAISE(ABORT,'test marker'); END",
        )
        .execute(&store.app_pool)
        .await
        .unwrap();
        assert!(store.reconcile_guest_account_levels().await.is_err());
        let moved = accounts.account_state(id).await.unwrap().unwrap();
        let level = webagent_access::initial_guest_access().tier_id;
        assert_eq!(moved["tier_id"], level);
        sqlx::raw_sql("DROP TRIGGER marker_fails")
            .execute(&store.app_pool)
            .await
            .unwrap();
        store.reconcile_guest_account_levels().await.unwrap();
        assert_eq!(accounts.account_state(id).await.unwrap().unwrap(), moved);
        let markers: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM docs WHERE key='migration:guest_account_levels_v1'",
        )
        .fetch_one(&store.app_pool)
        .await
        .unwrap();
        assert_eq!(markers, 1);
    }
}
