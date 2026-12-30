//! Root composition delegates Models domain and persistence to its independently compiled package.
use crate::store::Store;
#[cfg(test)]
use crate::store::StoreRootExt;
#[cfg(test)]
use anyhow::Result;
#[cfg(test)]
pub use webagent_models::platform_catalog::*;
/// Store methods of this file as a root-local extension trait (root split S1): the root's
/// `Store` can become a plain alias of the storage handle once no inherent impl remains.
pub(crate) trait PlatformModelsStoreExt {
    #[cfg(test)]
    async fn mutate_platform_roster(
        &self,
        expected: u64,
        operation: Mutation,
        actor: &str,
    ) -> Result<Roster>;
    #[cfg(test)]
    async fn platform_roster(&self) -> Result<Option<Roster>>;
    #[cfg(test)]
    async fn platform_credential_configured(&self, entry: &Entry) -> Result<bool>;
    #[cfg(test)]
    async fn platform_credential_set(
        &self,
        entry_id: &str,
        expected: u64,
        api_key: Option<&str>,
        actor: &str,
    ) -> Result<String>;
}
impl PlatformModelsStoreExt for Store {
    #[cfg(test)]
    async fn mutate_platform_roster(
        &self,
        expected: u64,
        operation: Mutation,
        actor: &str,
    ) -> Result<Roster> {
        self.models_repository()
            .mutate_platform_roster(expected, operation, actor)
            .await
    }
    #[cfg(test)]
    async fn platform_roster(&self) -> Result<Option<Roster>> {
        self.models_repository().platform_roster().await
    }
    #[cfg(test)]
    async fn platform_credential_configured(&self, entry: &Entry) -> Result<bool> {
        self.models_repository()
            .platform_credential_configured(entry)
            .await
    }
    #[cfg(test)]
    async fn platform_credential_set(
        &self,
        entry_id: &str,
        expected: u64,
        api_key: Option<&str>,
        actor: &str,
    ) -> Result<String> {
        self.models_repository()
            .platform_credential_set(entry_id, expected, api_key, actor)
            .await
    }
}
#[cfg(test)]
mod persistence_tests {
    use super::*;
    use crate::platform_catalog::PlatformModelsStoreExt;
    use std::collections::BTreeMap;
    #[tokio::test]
    async fn encrypted_lifecycle_reload_and_revision_fences() {
        let root = tempfile::tempdir().unwrap();
        let store = crate::store::Store::open(root.path()).await.unwrap();
        let draft = || Mutation::Draft {
            entries: BTreeMap::new(),
        };
        let first = store
            .mutate_platform_roster(0, draft(), "admin")
            .await
            .unwrap();
        assert!(first.published().is_none());
        assert!(store
            .mutate_platform_roster(0, draft(), "admin")
            .await
            .is_err());
        let published = store
            .mutate_platform_roster(1, Mutation::Publish { rollback: None }, "admin")
            .await
            .unwrap();
        let updated = store
            .mutate_platform_roster(2, draft(), "admin")
            .await
            .unwrap();
        assert_eq!(updated.published(), published.published());
        let rolled = store
            .mutate_platform_roster(3, Mutation::Publish { rollback: Some(2) }, "admin")
            .await
            .unwrap();
        assert_eq!(rolled.published_revision, Some(4));
        let reopened = crate::store::Store::open(root.path()).await.unwrap();
        assert_eq!(reopened.platform_roster().await.unwrap(), Some(rolled));
    }
}
#[cfg(test)]
mod credential_tests {
    use super::*;
    use crate::model_selection::Transport;
    use crate::platform_catalog::PlatformModelsStoreExt;
    use std::collections::{BTreeMap, BTreeSet};
    #[tokio::test]
    async fn rollback_never_restores_cleared_key_and_rotation_is_fenced() {
        let root = tempfile::tempdir().unwrap();
        let store = crate::store::Store::open(root.path()).await.unwrap();
        let entry = Entry {
            id: "model".into(),
            display_name: "Model".into(),
            upstream_model: "deepseek-chat".into(),
            transport: Transport::Deepseek,
            capabilities: BTreeSet::from(["text".into()]),
            bridge_client: None,
            bridge_route: None,
            compaction: Default::default(),
            effort: None,
            backups: Vec::new(),
            auto_resume_on_usage_reset: false,
            administrators_only: false,
        };
        store
            .mutate_platform_roster(
                0,
                Mutation::Draft {
                    entries: BTreeMap::from([("model".into(), entry.clone())]),
                },
                "admin",
            )
            .await
            .unwrap();
        let first = store
            .platform_credential_set("model", 1, Some("fixture-key"), "admin")
            .await
            .unwrap();
        assert!(store.platform_credential_configured(&entry).await.unwrap());
        assert!(store
            .platform_credential_set("model", 1, None, "admin")
            .await
            .is_err());
        store
            .mutate_platform_roster(2, Mutation::Publish { rollback: None }, "admin")
            .await
            .unwrap();
        let cleared = store
            .platform_credential_set("model", 3, None, "admin")
            .await
            .unwrap();
        assert_ne!(first, cleared);
        store
            .mutate_platform_roster(4, Mutation::Publish { rollback: Some(3) }, "admin")
            .await
            .unwrap();
        assert!(!store.platform_credential_configured(&entry).await.unwrap());
        assert!(
            !serde_json::to_string(&store.platform_roster().await.unwrap())
                .unwrap()
                .contains("fixture-key")
        );
    }
}
