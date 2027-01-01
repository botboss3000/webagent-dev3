use crate::StorageStore;
use anyhow::Result;
use serde_json::Value;
impl StorageStore {
    pub async fn app_page_preferences(&self) -> Result<Value> {
        webagent_webapp::preferences::Repository::new(&self.pool, self)
            .read(webagent_webapp::preferences::Navigation::App)
            .await
    }
    pub async fn save_app_page_preferences(
        &self,
        pages: &[String],
        expected: u64,
    ) -> Result<Option<Value>> {
        webagent_webapp::preferences::Repository::new(&self.pool, self)
            .save(
                webagent_webapp::preferences::Navigation::App,
                pages,
                expected,
            )
            .await
    }
    pub async fn agent_sidebar(&self) -> Result<Value> {
        webagent_webapp::preferences::Repository::new(&self.pool, self)
            .read_sidebar()
            .await
    }
    pub async fn save_agent_sidebar(
        &self,
        order: &[String],
        starred: &[String],
        archived: &[String],
        shelf: (Option<&[String]>, Option<&[String]>),
        hide_unstarred: bool,
        expected: u64,
    ) -> Result<Option<Value>> {
        webagent_webapp::preferences::Repository::new(&self.pool, self)
            .save_sidebar(order, starred, archived, shelf, hide_unstarred, expected)
            .await
    }
}
