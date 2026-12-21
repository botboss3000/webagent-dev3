//! Root compatibility for the actual Engine-owned context selection ledger.
use super::*;
#[cfg(any(test, feature = "test-support"))]
pub use webagent_engine::context_ledger::scope_key;
#[allow(async_fn_in_trait)]
pub trait ContextAssetsStoreExt {
    async fn context_assets(
        &self,
        sid: &str,
        agent: &str,
        requester: &str,
    ) -> Result<webagent_assets_contracts::State>;
    async fn reset_context_asset_layouts(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
    ) -> Result<()>;
}
impl ContextAssetsStoreExt for Store {
    async fn context_assets(
        &self,
        sid: &str,
        agent: &str,
        requester: &str,
    ) -> Result<webagent_assets_contracts::State> {
        self.engine_repository()
            .context_assets(sid, agent, requester)
            .await
    }
    async fn reset_context_asset_layouts(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
    ) -> Result<()> {
        self.engine_repository()
            .reset_context_asset_layouts(tx, sid)
            .await
    }
}
