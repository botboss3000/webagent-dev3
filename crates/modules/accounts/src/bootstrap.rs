//! The first administrator's account. Access adds its membership after this is committed.
use crate::{AccountTransaction, RecordCodec, Repository};
use anyhow::{anyhow, Result};
use serde_json::json;
const ADMIN_ID: &str = "admin";
impl<C: RecordCodec> Repository<'_, C> {
    pub async fn create_admin_in(
        &self,
        tx: &mut AccountTransaction,
        username: &str,
        password_hash: &str,
        generation: &str,
        initial: crate::InitialAccess<'_>,
    ) -> Result<()> {
        initial.validate()?;
        self.app_accounts_only()?;
        let account = json!({
            "user_id": ADMIN_ID,
            "username": username,
            "password_hash": password_hash,
            "generation": generation,
            "is_approved": true,
            "status": "active",
            "role": initial.role,
            "tier_id": initial.tier_id,
            "access_revision": 1
        });
        let profile = json!({
            "user_id": ADMIN_ID,
            "display_name": username,
            "is_admin": initial.profile_is_admin,
            "default_agent_id": "shared_default",
            "last_login_at": null
        });
        let existing: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM user_accounts WHERE user_id=?")
                .bind(ADMIN_ID)
                .fetch_optional(&mut *tx.0)
                .await?;
        if existing.is_some() {
            return Err(anyhow!("Admin account already exists"));
        }
        crate::account_rows::insert(&mut tx.0, ADMIN_ID, username, &self.seal(&account)?, false)
            .await?;
        sqlx::query("INSERT INTO user_profiles(user_id,value) VALUES(?,?)")
            .bind(ADMIN_ID)
            .bind(self.seal(&profile)?)
            .execute(&mut *tx.0)
            .await?;
        Ok(())
    }
}
