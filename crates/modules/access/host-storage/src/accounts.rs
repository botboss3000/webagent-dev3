use crate::AccessRepositoryStore;
use anyhow::Result;
use webagent_accounts_host::AccountsStore;
use webagent_storage_host::StorageStore;
/// Account and access bootstrap on the storage handle (both owners' records); import the trait to call it on `Store`.
#[allow(async_fn_in_trait)] // Called on the concrete handle, whose futures stay `Send`.
pub trait AccountsInit {
    async fn init_accounts(&self) -> Result<()>;
    async fn create_admin_account(&self, name: &str, hash: &str, generation: &str) -> Result<()>;
    async fn init_access_policy(&self) -> Result<()>;
    fn set_registration_policy(&self, registration: &str) -> Result<()>;
    fn set_registration_policy_revision(
        &self,
        registration: &str,
        expected: Option<u64>,
    ) -> Result<()>;
}

impl AccountsInit for StorageStore {
    async fn init_accounts(&self) -> Result<()> {
        self.accounts_repository().initialize().await?;
        // Each account row's never-reused instance (revision vector), once `user_accounts`
        // exists.
        webagent_storage::revisions::install_accounts(&self.accounts_pool).await?;
        self.access_repository()
            .initialize_authorization_tables()
            .await?;
        self.accounts_repository().import_original_admin().await?;
        self.access_repository().migrate_access_v1().await?;
        self.access_repository().migrate_tiers_v2().await?;
        self.accounts_repository().repair_index().await
    }
    async fn create_admin_account(&self, name: &str, hash: &str, generation: &str) -> Result<()> {
        let accounts = self.accounts_repository();
        let mut tx = accounts.begin_immediate().await?;
        accounts
            .create_admin_in(
                &mut tx,
                name,
                hash,
                generation,
                webagent_access::initial_admin_access(),
            )
            .await?;
        tx.commit().await?;
        accounts.index_account("admin").await;
        // Adds the membership, now and, after a crash here, at the next start.
        self.access_repository().migrate_access_v1().await
    }
    async fn init_access_policy(&self) -> Result<()> {
        // The live policy (a checkout-relative path) always exists; fixtures may lack theirs.
        let path = self.access_policy_path();
        if path.is_relative() || path.exists() {
            self.read_access_policy()?;
            return Ok(());
        }
        let legacy = self.get("auth:registration_policy").await?;
        self.access_repository().init_access_policy(legacy.as_ref())
    }
    fn set_registration_policy(&self, registration: &str) -> Result<()> {
        self.access_repository()
            .set_registration_policy(registration)
    }
    fn set_registration_policy_revision(
        &self,
        registration: &str,
        expected: Option<u64>,
    ) -> Result<()> {
        self.access_repository()
            .set_registration_policy_revision(registration, expected)
    }
}
