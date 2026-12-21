//! Root compatibility delegates; Manager owns all review SQL and transitions.
use super::*;
#[allow(async_fn_in_trait)]
pub trait ManagerStoreExt {
    fn manager_repository(&self) -> webagent_manager::storage::Repository<'_, crate::Store>;
    #[cfg(any(test, feature = "test-support"))]
    async fn claim_manager_review(&self, id: &str) -> Result<Option<Value>>;
    #[cfg(any(test, feature = "test-support"))]
    async fn finish_manager_review(
        &self,
        observed: &Value,
        state: &str,
        verdict: Option<webagent_manager::Verdict>,
    ) -> Result<bool>;
}
impl ManagerStoreExt for Store {
    fn manager_repository(&self) -> webagent_manager::storage::Repository<'_, crate::Store> {
        webagent_manager::storage::Repository::new(&self.pool, (self))
    }
    #[cfg(any(test, feature = "test-support"))]
    async fn claim_manager_review(&self, id: &str) -> Result<Option<Value>> {
        self.manager_repository().claim_manager_review(id).await
    }
    #[cfg(any(test, feature = "test-support"))]
    async fn finish_manager_review(
        &self,
        observed: &Value,
        state: &str,
        verdict: Option<webagent_manager::Verdict>,
    ) -> Result<bool> {
        self.manager_repository()
            .finish_manager_review(observed, state, verdict)
            .await
    }
}
