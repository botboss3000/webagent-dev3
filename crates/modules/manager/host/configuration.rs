//! Root supplies existing registered-agent selection and configuration owner operations.
use crate::ManagerStoreExt;
use anyhow::Result;
pub use webagent_manager::configuration::IncomingMessage;
pub async fn incoming(store: &crate::store::Store, agent: &str) -> Result<IncomingMessage> {
    webagent_manager::settings::incoming(&store.manager_repository(), agent).await
}
