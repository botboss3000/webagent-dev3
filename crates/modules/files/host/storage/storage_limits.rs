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

    /// Text zstd cannot shrink much: a xorshift stream written as hex.
    fn noisy_text(seed: u64, len: usize) -> String {
        let mut state = seed | 1;
        let mut text = String::with_capacity(len + 16);
        while text.len() < len {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            text.push_str(&format!("{state:016x}"));
        }
        text
    }

    #[tokio::test]
    async fn deleted_rows_lower_storage_used() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        for n in 0..40u64 {
            store
                .put(
                    &format!("turn:big{n}"),
                    &json!({"text": noisy_text(n + 1, 64 * 1024)}),
                )
                .await
                .unwrap();
        }
        let file = root
            .path()
            .join("user_data")
            .join(&store.user_id)
            .join(format!("{}.db", store.user_id));
        let file_size = || std::fs::metadata(&file).map(|meta| meta.len()).unwrap_or(0);
        let (used_before, file_before) = (store.storage_used().await.unwrap(), file_size());
        sqlx::query("DELETE FROM docs WHERE key GLOB 'turn:big*'")
            .execute(&store.pool)
            .await
            .unwrap();
        let (used_after, file_after) = (store.storage_used().await.unwrap(), file_size());
        // Counted usage drops by the freed pages, though the file keeps them.
        assert!(
            used_after + 1024 * 1024 < used_before,
            "{used_before} -> {used_after}"
        );
        assert!(
            file_after + 64 * 1024 >= file_before,
            "{file_before} -> {file_after}"
        );
    }

    #[tokio::test]
    async fn breakdown_parts_add_up() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put("turn:big1", &json!({"text": noisy_text(3, 16 * 1024)}))
            .await
            .unwrap();
        store
            .put("attachment_quota", &json!({"bytes": 4321}))
            .await
            .unwrap();
        sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES('m1','s1','r1','user',?,1)")
            .bind(noisy_text(5, 8 * 1024).into_bytes())
            .execute(&store.pool)
            .await
            .unwrap();
        let elements = root
            .path()
            .join("agent_data/shared_default/ui_elements/users")
            .join(&store.user_id)
            .join("card");
        std::fs::create_dir_all(&elements).unwrap();
        std::fs::write(elements.join("element.html"), vec![b'x'; 777]).unwrap();
        sqlx::query("INSERT INTO guest_archives(id,agent_id,guest,summary,messages,archived_at,delete_after,bytes) VALUES(?,'shared_default','Guest 1',x'00',1,1,2,555)")
            .bind("c".repeat(64))
            .execute(&store.pool)
            .await
            .unwrap();
        let parts = store.storage_breakdown().await.unwrap();
        let sum: u64 = [
            "history",
            "files",
            "folders",
            "ui_elements",
            "guest_archives",
            "other",
        ]
        .iter()
        .map(|key| parts[*key].as_u64().unwrap())
        .sum();
        assert_eq!(sum, store.storage_used().await.unwrap(), "{parts}");
        assert!(parts["history"].as_u64().unwrap() >= 8 * 1024, "{parts}");
        assert_eq!(parts["files"], 4321);
        assert_eq!(parts["ui_elements"], 777);
        assert_eq!(parts["guest_archives"], 555);
    }

    #[tokio::test]
    async fn quiet_usage_matches_live_usage() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put("turn:big1", &json!({"text": noisy_text(7, 32 * 1024)}))
            .await
            .unwrap();
        store
            .put("attachment_quota", &json!({"bytes": 123}))
            .await
            .unwrap();
        let inputs = store.storage_inputs().await.unwrap();
        assert_eq!(
            store.storage_used().await.unwrap(),
            <crate::store::StorageStore as AttachmentStoreExt>::storage_used_from(
                root.path(),
                &store.user_id,
                inputs
            )
            .await
            .unwrap()
        );
    }
}
