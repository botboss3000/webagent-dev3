//! App-plane session directory; conversation contents remain in the owner's encrypted store.
use anyhow::bail;
use anyhow::Result;
use serde_json::{json, Value};
use webagent_accounts_host::AccountsStore;
use webagent_host_core::StoreCore;
use webagent_storage_host::StorageStore;

/// App-plane directory repository owned by Chat; the handle's core supplies the pool and codec.
fn directory_repository(
    store: &StorageStore,
) -> webagent_chat::shared::DirectoryRepository<'_, StoreCore> {
    webagent_chat::shared::DirectoryRepository::new(&store.app_pool, &store.core)
}

/// The app-plane shared-session directory, invites and help requests. Methods on the storage handle; import the trait to call them on `Store`.
#[allow(async_fn_in_trait)] // Called on the concrete handle, whose futures stay `Send`.
pub trait SharedChatStore {
    async fn shared_schema(&self) -> Result<()>;
    async fn register_shared_session(&self, owner: &str, sid: &str, agent: &str) -> Result<()>;
    async fn shared_directory(&self, sid: &str) -> Result<Option<Value>>;
    async fn shared_is_participant(&self, sid: &str, user: &str) -> Result<bool>;
    async fn shared_sessions_for(&self, user: &str) -> Result<Vec<Value>>;
    async fn shared_all_sessions(&self) -> Result<Vec<Value>>;
    async fn shared_participants(&self, sid: &str) -> Result<Vec<Value>>;
    async fn shared_join(&self, sid: &str, user: &str) -> Result<bool>;
    /// Test accounts and real accounts never share a conversation: refused when exactly one
    /// of `owner` and `user` is a test account (plain flag, no decryption).
    async fn refuse_test_mix(&self, owner: &str, user: &str) -> Result<()>;
    async fn shared_invite_issue(
        &self,
        sid: &str,
        issuer: &str,
        request: &str,
        ttl: u64,
    ) -> Result<Value>;
    async fn shared_invites(&self, sid: &str) -> Result<Vec<Value>>;
    async fn shared_invite_session(&self, token: &str) -> Result<Option<String>>;
    async fn shared_invite_redeem(&self, token: &str, user: &str) -> Result<(String, bool)>;
    async fn shared_invite_revoke(&self, sid: &str, id: &str) -> Result<()>;
    async fn shared_observe_audit(&self, sid: &str, user: &str) -> Result<()>;

    async fn shared_help_request(&self, sid: &str, actor: &str, request: &str) -> Result<Value>;

    async fn shared_invite_session_for(&self, token: &str, user: &str) -> Result<Option<String>>;
}

impl SharedChatStore for StorageStore {
    async fn shared_schema(&self) -> Result<()> {
        directory_repository(self).schema().await
    }
    async fn register_shared_session(&self, owner: &str, sid: &str, agent: &str) -> Result<()> {
        directory_repository(self)
            .register_session(owner, sid, agent)
            .await
    }
    async fn shared_directory(&self, sid: &str) -> Result<Option<Value>> {
        directory_repository(self).directory(sid).await
    }
    async fn shared_is_participant(&self, sid: &str, user: &str) -> Result<bool> {
        directory_repository(self).is_participant(sid, user).await
    }
    async fn shared_sessions_for(&self, user: &str) -> Result<Vec<Value>> {
        directory_repository(self).sessions_for(user).await
    }
    async fn shared_all_sessions(&self) -> Result<Vec<Value>> {
        directory_repository(self).all_sessions().await
    }
    async fn shared_participants(&self, sid: &str) -> Result<Vec<Value>> {
        directory_repository(self).participants(sid).await
    }
    async fn shared_join(&self, sid: &str, user: &str) -> Result<bool> {
        if let Some(directory) = directory_repository(self).directory(sid).await? {
            self.refuse_test_mix(directory["owner_id"].as_str().unwrap_or(""), user)
                .await?;
        }
        directory_repository(self)
            .join(sid, user, webagent_host_core::now())
            .await
    }
    async fn refuse_test_mix(&self, owner: &str, user: &str) -> Result<()> {
        let accounts = self.accounts_repository();
        if accounts.is_test_account_id(owner).await? != accounts.is_test_account_id(user).await? {
            bail!("Test accounts and other accounts cannot share a conversation");
        }
        Ok(())
    }
    async fn shared_invite_issue(
        &self,
        sid: &str,
        issuer: &str,
        request: &str,
        ttl: u64,
    ) -> Result<Value> {
        directory_repository(self)
            .invite_issue(sid, issuer, request, ttl, webagent_host_core::now())
            .await
    }
    async fn shared_invites(&self, sid: &str) -> Result<Vec<Value>> {
        directory_repository(self).invites(sid).await
    }
    async fn shared_invite_session(&self, token: &str) -> Result<Option<String>> {
        directory_repository(self)
            .invite_session(token, webagent_host_core::now())
            .await
    }
    async fn shared_invite_redeem(&self, token: &str, user: &str) -> Result<(String, bool)> {
        let directory = match self.shared_invite_session(token).await? {
            Some(sid) => directory_repository(self).directory(&sid).await?,
            None => None,
        };
        if let Some(directory) = directory {
            self.refuse_test_mix(directory["owner_id"].as_str().unwrap_or(""), user)
                .await?;
        }
        directory_repository(self)
            .invite_redeem(token, user, webagent_host_core::now())
            .await
    }
    async fn shared_invite_revoke(&self, sid: &str, id: &str) -> Result<()> {
        directory_repository(self).invite_revoke(sid, id).await
    }
    async fn shared_observe_audit(&self, sid: &str, user: &str) -> Result<()> {
        directory_repository(self)
            .observe_audit(sid, user, webagent_host_core::now())
            .await
    }
    async fn shared_help_request(&self, sid: &str, actor: &str, request: &str) -> Result<Value> {
        let key = format!("shared_help:{sid}");
        let receipt = format!("receipt:session:{sid}:help:{actor}:{request}");
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE docs SET key=key WHERE key=?")
            .bind(format!("session:{sid}"))
            .execute(&mut *tx)
            .await?;
        if let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(&receipt)
            .fetch_optional(&mut *tx)
            .await?
        {
            tx.commit().await?;
            return self.unseal(&raw);
        }
        let current = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(&key)
            .fetch_optional(&mut *tx)
            .await?
            .map(|raw| self.unseal(&raw))
            .transpose()?;
        let value = if let Some(current) = current.filter(|v| v["status"] == "pending") {
            current
        } else {
            let value = json!({"id":uuid::Uuid::new_v4().to_string(),"status":"pending","requested_by":actor,"requested_at":webagent_host_core::now()});
            self.write_document(&mut tx, &key, &value).await?;
            sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES(?,'help_changed',?)")
                .bind(sid)
                .bind(self.encode_user_record(&value)?)
                .execute(&mut *tx)
                .await?;
            let event_key = format!(
                "help:{}",
                value["id"]
                    .as_str()
                    .expect("the help request was built with its id")
            );
            self.stage_notification(
                &mut tx,
                &event_key,
                "session.help_requested",
                sid,
                None,
                Some("pending"),
            )
            .await?;
            sqlx::query("UPDATE notification_stage SET actor=? WHERE event_id=?")
                .bind(actor)
                .bind(format!("{}:{event_key}", self.user_id))
                .execute(&mut *tx)
                .await?;
            value
        };
        self.write_document(&mut tx, &receipt, &value).await?;
        tx.commit().await?;
        Ok(value)
    }
    async fn shared_invite_session_for(&self, token: &str, user: &str) -> Result<Option<String>> {
        directory_repository(self)
            .invite_session_for(token, user, webagent_host_core::now())
            .await
    }
}
