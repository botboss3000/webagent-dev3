//! Root compatibility for Engine-owned background task repository SQL.
use super::*;
#[allow(async_fn_in_trait)]
pub trait BackgroundTaskStoreExt {
    async fn background_index(&self) -> Result<()>;
    async fn background_get(&self, id: &str) -> Result<Option<Value>>;
    async fn background_scan(&self, sid: Option<&str>) -> Result<Vec<Value>>;
    #[cfg(any(test, feature = "test-support"))]
    async fn background_claim_delivery(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        run: &Value,
    ) -> Result<()>;
    async fn background_cas(&self, task: &Value, expected: Option<u64>) -> Result<bool>;
}
impl BackgroundTaskStoreExt for Store {
    async fn background_index(&self) -> Result<()> {
        self.engine_repository().background_index().await
    }
    async fn background_get(&self, id: &str) -> Result<Option<Value>> {
        self.engine_repository().background_get(id).await
    }
    async fn background_scan(&self, sid: Option<&str>) -> Result<Vec<Value>> {
        self.engine_repository().background_scan(sid).await
    }
    #[cfg(any(test, feature = "test-support"))]
    async fn background_claim_delivery(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        run: &Value,
    ) -> Result<()> {
        self.engine_repository()
            .background_claim_delivery(tx, run)
            .await
    }
    async fn background_cas(&self, task: &Value, expected: Option<u64>) -> Result<bool> {
        self.engine_repository()
            .background_cas(task, expected)
            .await
    }
}
