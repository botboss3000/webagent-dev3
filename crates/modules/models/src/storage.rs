//! Concrete existing application records and owner-supplied codec/resources.
use anyhow::{anyhow, Result};
use serde_json::Value;
use sqlx::SqlitePool;
use std::{future::Future, path::Path, sync::Arc};
use webagent_access::{
    authority::LiveAccess,
    client_accounts::{AccountsId, Opening},
    storage::{RecordCodec, Repository as AccessRepository},
};
/// One account's own model database (`user_data/<uid>/models.db`) with its own data key.
///
/// It holds that owner's model partition (`model_selection:catalog:v1`: their connections,
/// entries and adopted platform entries), `account_models:v1:<uid>`, adoption records and
/// receipts, their credentials (`provider_credential:*`, `provider_tokens`, `credential:*`,
/// `model_credential:*`) and their bridge link secrets (`harness_bridge_provider:*`). Its key
/// is bound to the scope `user:<uid>`: a record sealed for one account opens neither with
/// another account's key nor with the Model Catalog's.
#[derive(Clone)]
pub struct UserModels {
    pub owner: String,
    pub pool: SqlitePool,
    seal: Arc<dyn Fn(&Value) -> Result<Vec<u8>> + Send + Sync>,
    unseal: Arc<dyn Fn(&[u8]) -> Result<Value> + Send + Sync>,
}
impl UserModels {
    pub fn new(
        owner: &str,
        pool: SqlitePool,
        seal: impl Fn(&Value) -> Result<Vec<u8>> + Send + Sync + 'static,
        unseal: impl Fn(&[u8]) -> Result<Value> + Send + Sync + 'static,
    ) -> Self {
        Self {
            owner: owner.to_owned(),
            pool,
            seal: Arc::new(seal),
            unseal: Arc::new(unseal),
        }
    }
    pub fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        (self.seal)(value)
    }
    pub fn unseal(&self, data: &[u8]) -> Result<Value> {
        (self.unseal)(data)
    }
    /// One decoded record of this owner's model database.
    pub async fn get(&self, key: &str) -> Result<Option<Value>> {
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(key)
            .fetch_optional(&self.pool)
            .await?;
        raw.map(|raw| self.unseal(&raw)).transpose()
    }
    pub async fn put(&self, key: &str, value: &Value) -> Result<()> {
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
            .bind(key)
            .bind(self.seal(value)?)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
    pub async fn delete(&self, key: &str) -> Result<()> {
        sqlx::query("DELETE FROM docs WHERE key=?")
            .bind(key)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
pub trait RuntimeStorage: RecordCodec + Clone + Send + Sync + 'static {
    /// `user`'s own model database, opened on first use. Credentials are read only through
    /// it, for the owner a caller has already decided (see `runtime::run_candidate`).
    fn user_models<'a>(
        &'a self,
        user: &'a str,
    ) -> impl Future<Output = Result<UserModels>> + Send + 'a;
    fn agent_pool<'a>(
        &'a self,
        agent: &'a str,
    ) -> impl Future<Output = Result<SqlitePool>> + Send + 'a;
    /// Whether the safety check stopped `agent`, so its database cannot be read (#519).
    fn agent_stopped<'a>(
        &'a self,
        _agent: &'a str,
    ) -> impl Future<Output = Result<bool>> + Send + 'a {
        async { Ok(false) }
    }
    /// The named account's own database.
    fn user_pool<'a>(
        &'a self,
        user: &'a str,
    ) -> impl Future<Output = Result<SqlitePool>> + Send + 'a;
    /// The Model Catalog's own database (`db/models.db`).
    fn models_pool(&self) -> &SqlitePool;
    /// A client group's accounts, for a caller who belongs to one.
    fn open_group(&self, id: AccountsId) -> Opening<'_>;
    /// Seal and open records of the Model Catalog database with its own key.
    fn models_seal(&self, value: &Value) -> Result<Vec<u8>>;
    fn models_unseal(&self, data: &[u8]) -> Result<Value>;
    /// One decoded document from the named agent's own database, read as that agent.
    fn agent_document<'a>(
        &'a self,
        agent: &'a str,
        key: &'a str,
    ) -> impl Future<Output = Result<Option<Value>>> + Send + 'a {
        async move {
            let pool = self.agent_pool(agent).await?;
            let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(key)
                .fetch_optional(&pool)
                .await?;
            raw.map(|raw| self.unseal(&raw)).transpose()
        }
    }
}
pub struct Repository<'a, C: RuntimeStorage> {
    pub(crate) root: &'a Path,
    pub(crate) app_pool: &'a SqlitePool,
    pub(crate) accounts_pool: &'a SqlitePool,
    pub(crate) agent_pool: &'a SqlitePool,
    pub(crate) agent_id: &'a str,
    pub(crate) actor: &'a str,
    pub(crate) storage: &'a C,
}
impl<'a, C: RuntimeStorage> Repository<'a, C> {
    pub fn new(
        root: &'a Path,
        app_pool: &'a SqlitePool,
        accounts_pool: &'a SqlitePool,
        agent_pool: &'a SqlitePool,
        agent_id: &'a str,
        actor: &'a str,
        storage: &'a C,
    ) -> Self {
        Self {
            root,
            app_pool,
            accounts_pool,
            agent_pool,
            agent_id,
            actor,
            storage,
        }
    }
    /// Model records live in the Model Catalog database under its own key.
    pub(crate) fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.storage.models_seal(value)
    }
    pub(crate) fn unseal(&self, value: &[u8]) -> Result<Value> {
        self.storage.models_unseal(value)
    }
    pub(crate) fn models_pool(&self) -> &SqlitePool {
        self.storage.models_pool()
    }
    pub(crate) fn access(&self) -> AccessRepository<'_, C> {
        AccessRepository::new(
            self.root,
            self.app_pool,
            self.accounts_pool,
            self.agent_pool,
            self.agent_id,
            self.actor,
            self.storage,
        )
        .with_groups(C::open_group)
    }
    pub(crate) async fn live_access(&self, user: &str, agent: &str) -> Result<LiveAccess> {
        webagent_access::authority::validate_live_access(user, agent)?;
        let pool = self.storage.agent_pool(agent).await?;
        AccessRepository::new(
            self.root,
            self.app_pool,
            self.accounts_pool,
            &pool,
            agent,
            self.actor,
            self.storage,
        )
        .with_groups(C::open_group)
        .live_access(user, agent)
        .await
    }
}

impl<C: RuntimeStorage> Repository<'_, C> {
    pub(crate) fn current_user_id(&self) -> &str {
        self.actor
    }
    /// One record of the Model Catalog database (`db/models.db`): platform keys and the
    /// catalog's bridge link only; account model records live in each owner's database.
    pub(crate) async fn catalog_get(&self, key: &str) -> Result<Option<Value>> {
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(key)
            .fetch_optional(self.models_pool())
            .await?;
        raw.map(|raw| self.unseal(&raw)).transpose()
    }
    pub(crate) async fn catalog_put(&self, key: &str, value: &Value) -> Result<()> {
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
            .bind(key)
            .bind(self.seal(value)?)
            .execute(self.models_pool())
            .await?;
        Ok(())
    }
    /// `owner`'s own model database: the only way to their model records and credentials.
    pub async fn user_models(&self, owner: &str) -> Result<UserModels> {
        if !webagent_access::valid_id(owner) {
            return Err(anyhow!("Invalid account identity"));
        }
        self.storage.user_models(owner).await
    }
    pub(crate) async fn for_agent(&self, agent: &str) -> Result<SqlitePool> {
        self.storage.agent_pool(agent).await
    }
    pub(crate) async fn account_by_id(&self, user: &str) -> Result<Option<Value>> {
        self.access().account_of(user).await
    }
    pub(crate) async fn entitlement_tier(&self, id: &str) -> Result<Option<webagent_access::Tier>> {
        self.access().entitlement_tier(id).await
    }
    pub(crate) async fn agent_authority(&self, user: &str, agent: &str) -> Result<Value> {
        let pool = self.storage.agent_pool(agent).await?;
        AccessRepository::new(
            self.root,
            self.app_pool,
            self.accounts_pool,
            &pool,
            agent,
            self.actor,
            self.storage,
        )
        .with_groups(C::open_group)
        .agent_authority(user, agent)
        .await
    }
}

#[cfg(test)]
pub(crate) mod fixtures;
