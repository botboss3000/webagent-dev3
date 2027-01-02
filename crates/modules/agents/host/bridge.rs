//! Borrow existing root resources; Access/Models/Storage/Engine retain their authority.
use crate::account_catalog::AccountModelsStoreExt;
use crate::agent_storage::AgentStorageStoreExt;
use crate::model_selection::ModelSelectionStoreExt;
use crate::store::session::ChatSessionStoreExt;
use crate::store::StoreRootExt;
use crate::App;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use webagent_access::{Principal, Relationship};
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts_host::AccountsStore;
use webagent_agents::service::AccountChats;
use webagent_chat_host_storage::SharedChatStore;

pub(super) struct Bridge<'a> {
    pub app: &'a App,
    pub identity: &'a Value,
}
/// The agents service's storage port over a borrowed store: the trait and `Store` are both
/// foreign to the root, so the root implements it on this local by-reference wrapper.
#[derive(Clone, Copy)]
pub(crate) struct AgentsPort<'a>(pub(crate) &'a crate::store::Store);
impl std::ops::Deref for AgentsPort<'_> {
    type Target = crate::store::Store;
    fn deref(&self) -> &crate::store::Store {
        self.0
    }
}
impl webagent_access::storage::RecordCodec for AgentsPort<'_> {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        webagent_access::storage::RecordCodec::seal(self.0, value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        webagent_access::storage::RecordCodec::unseal(self.0, value)
    }
    fn seal_account(&self, value: &Value) -> Result<Vec<u8>> {
        webagent_access::storage::RecordCodec::seal_account(self.0, value)
    }
    fn unseal_account(&self, value: &[u8]) -> Result<Value> {
        webagent_access::storage::RecordCodec::unseal_account(self.0, value)
    }
    fn encode_application(&self, value: &Value) -> Result<Vec<u8>> {
        webagent_access::storage::RecordCodec::encode_application(self.0, value)
    }
    fn seal_agent(&self, value: &Value) -> Result<Vec<u8>> {
        webagent_access::storage::RecordCodec::seal_agent(self.0, value)
    }
    fn unseal_agent(&self, value: &[u8]) -> Result<Value> {
        webagent_access::storage::RecordCodec::unseal_agent(self.0, value)
    }
    fn seal_agent_for(&self, agent: &str, value: &Value) -> Result<Vec<u8>> {
        webagent_access::storage::RecordCodec::seal_agent_for(self.0, agent, value)
    }
    fn unseal_agent_for(&self, agent: &str, value: &[u8]) -> Result<Value> {
        webagent_access::storage::RecordCodec::unseal_agent_for(self.0, agent, value)
    }
}
impl webagent_agents::service::Storage for AgentsPort<'_> {
    async fn agent_ids(&self) -> Result<Vec<String>> {
        crate::store::StorageStore::agent_ids(self).await
    }
    async fn agent_pool(&self, agent: &str) -> Result<SqlitePool> {
        Ok(self.for_agent(agent).await?.agent_pool.clone())
    }
    async fn creation_pool(&self, agent: &str) -> Result<SqlitePool> {
        crate::agent_storage::open_agent_pool(&self.root, agent).await
    }
    async fn registered(&self, agent: &str) -> Result<bool> {
        Ok(
            sqlx::query_scalar::<_, String>("SELECT id FROM agent_directory WHERE id=?")
                .bind(agent)
                .fetch_optional(&self.app_pool)
                .await?
                .is_some(),
        )
    }
    async fn register(&self, agent: &str, owner: &str) -> Result<()> {
        self.register_agent(agent, owner).await
    }
    async fn receipt(&self, key: &str) -> Result<Option<Value>> {
        self.get(key).await
    }
    async fn save_receipt(&self, key: &str, value: &Value) -> Result<()> {
        self.put(key, value).await
    }
}
impl webagent_agents::service::Access for Bridge<'_> {
    async fn principal(&self) -> Result<Principal> {
        let account = self
            .app
            .store
            .account_by_id(self.identity["_user_id"].as_str().unwrap_or(""))
            .await?
            .ok_or_else(|| anyhow!("Agent administration unavailable"))?;
        Principal::from_account(&account)
    }
    async fn authority(&self, agent: &str, write: bool) -> Result<Value> {
        super::authority(self.app, self.identity, agent, write)
            .await
            .map_err(|e| anyhow!(e.1))
    }
    async fn ensure_owner(
        &self,
        owner: &str,
        agent: &str,
        relationship: Relationship,
    ) -> Result<()> {
        if relationship != Relationship::Owner {
            bail!("Agent ownership changed");
        }
        match self.app.store.agent_membership(owner, agent).await? {
            None => {
                self.app
                    .store
                    .set_agent_membership(owner, agent, Relationship::Owner, 0)
                    .await?;
            }
            Some(value) if value["relationship"] == "owner" => {}
            Some(_) => bail!("Agent ownership changed"),
        }
        Ok(())
    }
    async fn status_authority(&self, agent: &str) -> Result<()> {
        crate::phase3_api::administrator(self.app, self.identity)
            .await
            .map_err(|e| anyhow!(e.1))?;
        super::authority(self.app, self.identity, agent, true)
            .await
            .map_err(|e| anyhow!(e.1))?;
        Ok(())
    }
    async fn leave(&self, agent: &str) -> Result<()> {
        let user = self.identity["_user_id"].as_str().unwrap_or("");
        self.app.store.leave_agent(user, agent).await?;
        Ok(())
    }
    async fn stop_own_runs(&self, agent: &str) -> Result<()> {
        let user = self.identity["_user_id"].as_str().unwrap_or("");
        crate::phase3_api::stop_user_runs(
            self.app,
            user,
            Some(agent),
            "the account left this agent",
        )
        .await
        .map_err(|e| anyhow!(e.1))
    }
}
impl webagent_agents::service::Effects for Bridge<'_> {
    async fn seed_model(&self, owner: &str, agent: &str) -> Result<bool> {
        self.app.store.seed_new_agent_default(owner, agent).await
    }
    async fn status_event(&self, status: &Value) -> Result<()> {
        let payload = json!({"agent_id":status["agent_id"],"status":status["status"],"revision":status["revision"]});
        sqlx::query(
            "INSERT INTO events(session_id,kind,payload) VALUES('','agent_status_changed',?)",
        )
        .bind(webagent_access::storage::RecordCodec::encode_application(
            (&self.app.store),
            &payload,
        )?)
        .execute(&self.app.store.app_pool)
        .await?;
        Ok(())
    }
    async fn stop_runs(&self, agent: &str) -> Result<()> {
        let changed_at = crate::now();
        let mut failed = None;
        for user in self.app.store.all_user_ids().await? {
            if let Err(error) = crate::phase3_api::stop_runs_now(
                self.app,
                &user,
                Some(agent),
                "this agent was disabled, archived or deleted",
                true,
                changed_at,
                || switched_on(&self.app.store, agent),
            )
            .await
            {
                failed = Some(anyhow!(error.1));
            }
        }
        failed.map_or(Ok(()), Err)
    }
    async fn stop_chats(&self, agent: &str) -> Result<Vec<AccountChats>> {
        let store = &self.app.store;
        let mut found = Vec::new();
        for user in store.all_user_ids().await? {
            let Some(account) = existing_account(store, &user, agent).await? else {
                continue;
            };
            let mut caller = self.app.clone();
            caller.store = account;
            let sessions = agent_chats(&caller, agent).await?;
            // One after another: pausing automations takes the account's module lock at once
            // or fails.
            for sid in &sessions {
                stop_chat(&caller, sid).await;
            }
            if !sessions.is_empty() {
                found.push(AccountChats { user, sessions });
            }
        }
        Ok(found)
    }
    async fn begin_deletion(&self, agent: &str) -> Result<()> {
        crate::agent_storage::mark_deletion(&self.app.store.root, agent)
    }
    fn deletion_begun(&self, agent: &str) -> bool {
        crate::agent_storage::deletion_marked(&self.app.store.root, agent)
    }
    async fn remove_files(&self, agent: &str) {
        if let Err(error) = self.app.store.remove_agent_files(agent).await {
            tracing::warn!(%error, "Files of a deleted agent left for the next start");
        }
    }
    /// Each chat is erased in one transaction, so a failure leaves an archived agent whose
    /// deletion can be retried.
    async fn erase_chats(&self, agent: &str, chats: &[AccountChats]) -> Result<()> {
        let store = &self.app.store;
        for account in chats {
            let Some(caller) = existing_account(store, &account.user, agent).await? else {
                continue;
            };
            if !account.sessions.is_empty() {
                caller.record_missing_owners().await?;
            }
            for sid in &account.sessions {
                caller.delete_agent_session(sid).await?;
            }
        }
        // Its guests' archived chats are in the store of its owner, who alone can delete it
        // (`docs/guest-accounts.md`).
        let owner = self.identity["_user_id"].as_str().unwrap_or("");
        let owned = store.for_user(owner).await?;
        owned.remove_agent_guest_archives(agent).await?;
        Ok(())
    }
    /// Each step is idempotent, so a failed erase leaves an archived agent that can be retried.
    async fn erase(&self, agent: &str) -> Result<()> {
        let store = &self.app.store;
        store.shared_schema().await?;
        // Read-then-write: take the write lock first, so a concurrent writer makes this wait
        // (busy_timeout) instead of failing with 'database is locked'.
        let mut tx = store.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("DELETE FROM shared_invitation_uses WHERE invitation_id IN (SELECT i.id FROM shared_invitations i JOIN shared_sessions s ON s.session_id=i.session_id WHERE s.agent_id=?)")
            .bind(agent)
            .execute(&mut *tx)
            .await?;
        for table in ["shared_participants", "shared_invitations"] {
            sqlx::query(&format!("DELETE FROM {table} WHERE session_id IN (SELECT session_id FROM shared_sessions WHERE agent_id=?)"))
                .bind(agent)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("DELETE FROM shared_sessions WHERE agent_id=?")
            .bind(agent)
            .execute(&mut *tx)
            .await?;
        webagent_notifications::help_alerts::forget_agent(&mut tx, agent).await?;
        webagent_notifications::agent_news::forget_agent(&mut tx, agent).await?;
        webagent_notifications::staff_chats::forget_agent(&mut tx, agent).await?;
        tx.commit().await?;
        // The catalog reads every referenced roster from its agent database, so take the
        // agent's roster and grants out of it before the agent database goes.
        store.remove_agent_from_catalog(agent).await?;
        store.unregister_agent(agent).await
    }
    fn remove_folders(&self, chats: Vec<AccountChats>) {
        let app = self.app.clone();
        webagent_boundary::spawn(async move {
            for sid in chats.iter().flat_map(|account| &account.sessions) {
                crate::phase3_api::purge_browser_folder(&app, sid).await;
            }
        });
    }
}

/// Whether `agent` is active; a status that cannot be read (a deleted agent) is not.
async fn switched_on(store: &crate::store::Store, agent: &str) -> bool {
    let Ok(view) = store.for_agent(agent).await else {
        return false;
    };
    super::status_value(&view, agent)
        .await
        .is_ok_and(|status| status["status"] == "active")
}

/// The store of `user`; `None` when the account was deleted since it was listed, or cannot have a
/// chat with `agent`: somebody in a client group that `agent` does not use, and whose file cannot
/// be opened. An agent leaves a client group only while nobody is in it, so that is certain.
async fn existing_account(
    store: &crate::store::Store,
    user: &str,
    agent: &str,
) -> Result<Option<crate::store::Store>> {
    let error = match store.for_user(user).await {
        Ok(account) => return Ok(Some(account)),
        Err(error) => error,
    };
    let unknown = match store.account_exists(user).await {
        Ok(false) => return Ok(None),
        Ok(true) => error,
        Err(unknown) => unknown,
    };
    let Some(entry) = webagent_accounts::groups::client_entry(&store.app_pool, user).await? else {
        return Err(unknown);
    };
    let used = store.accounts_id_of_agent(agent).await?;
    if used.is_none_or(|used| used == entry.group) {
        return Err(unknown);
    }
    tracing::warn!(
        user,
        error = format!("{unknown:#}"),
        "Skipped somebody of another client group, who cannot have a chat with this agent"
    );
    Ok(None)
}

/// The ids of `caller`'s chats with `agent` that are not deleted, from the plain session facts;
/// the records are read only when the facts cannot be.
async fn agent_chats(caller: &App, agent: &str) -> Result<Vec<String>> {
    if let Some(facts) = caller.store.session_facts().await {
        return Ok(facts
            .into_iter()
            .filter(|s| s.agent_id.as_deref() == Some(agent))
            .filter(|s| s.status.as_deref() != Some("deleted"))
            .map(|s| s.id)
            .collect());
    }
    Ok(caller
        .store
        .list("session:")
        .await?
        .iter()
        .filter(|s| s["agent_id"] == agent && s["status"] != "deleted")
        .filter_map(|s| s["id"].as_str().map(str::to_owned))
        .collect())
}

/// Stop a chat's runs, sub agents, background work and automations before it is erased.
async fn stop_chat(caller: &App, sid: &str) {
    if let Err(error) =
        crate::api::session_stop::stop_session_work(caller, sid, "agent-delete", false).await
    {
        tracing::warn!(error = %error.1, "Some work of a deleted agent's chat was not stopped");
    }
    crate::api::drop_dictation(caller, sid).await;
}
