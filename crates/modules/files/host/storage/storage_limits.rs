//! Storage-limit records in the user's own database: what each session takes up, removing a
//! session's files while keeping the session, and the `storage_state` the limit service
//! keeps (level reached, whether the account is full).
// Traits of sibling storage modules that are private in storage/mod.rs, reachable from here.
pub(crate) use super::attachments::AttachmentStoreExt;
pub(crate) use super::attachments::StorageUsageStoreExt;
pub(crate) use super::history_retention::HistoryRetentionStoreExt;
#[cfg(test)]
use super::*;

pub(crate) use webagent_files_host_storage::storage_limits::{POLICY_KEY, STATE_KEY};

// The storage-limit methods (`StorageLimitsStoreExt`) live in `webagent-files-host-storage`.
pub(crate) use webagent_files_host_storage::storage_limits::StorageLimitsStoreExt;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::storage_limits::StorageLimitsStoreExt;

    #[tokio::test]
    async fn session_files_go_and_the_quota_follows() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        for (aid, sid, bytes) in [("a1", "s1", 100), ("a2", "s1", 50), ("a3", "s2", 7)] {
            store
                .put(
                    &format!("attachment:{aid}"),
                    &json!({"id":aid,"session_id":sid,"agent_id":"shared_default","bytes":bytes}),
                )
                .await
                .unwrap();
        }
        store
            .put("attachment_quota", &json!({"bytes":157}))
            .await
            .unwrap();
        assert_eq!(store.session_file_bytes().await.unwrap()["s1"], (2, 150));
        assert_eq!(store.remove_session_files("s1").await.unwrap(), (2, 150));
        assert!(store.get("attachment:a1").await.unwrap().is_none());
        assert!(store.get("attachment:a3").await.unwrap().is_some());
        assert_eq!(
            store.get("attachment_quota").await.unwrap().unwrap()["bytes"],
            7
        );
        assert!(!store.storage_full().await.unwrap());
        store.put(STATE_KEY, &json!({"full":true})).await.unwrap();
        assert!(store.storage_full().await.unwrap());
    }
}
