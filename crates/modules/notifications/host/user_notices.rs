//! Per-account app notifications: short messages in the user's own database that the
//! Notifications page lists for every signed-in user, such as storage nearly full or what an
//! automatic cleanup removed. Kept 30 days, at most 200; the page marks them read.
#[cfg(test)]
use super::*;
#[cfg(test)]
use webagent_notifications_host_storage::UserNotices;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn notices_are_listed_newest_first_and_marked_read() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .add_notice("storage", "warning", "Storage 80% full")
            .await
            .unwrap();
        store
            .add_notice("storage", "critical", "Storage full")
            .await
            .unwrap();
        assert!(store.add_notice("storage", "loud", "x").await.is_err());
        let page = store.notices().await.unwrap();
        assert_eq!(page["unread"], 2);
        assert_eq!(page["notices"][0]["message"], "Storage full");
        let first = page["notices"][1]["id"].as_i64().unwrap();
        assert_eq!(store.mark_notices_read(Some(first)).await.unwrap(), 1);
        assert_eq!(store.notices().await.unwrap()["unread"], 1);
        assert_eq!(store.mark_notices_read(None).await.unwrap(), 1);
        assert_eq!(store.notices().await.unwrap()["unread"], 0);
    }

    /// A sender that repeats itself after a crash adds nothing, also once the notification is
    /// read; the others keep their own.
    #[tokio::test]
    async fn a_notice_with_a_reference_is_added_once() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        for reference in ["b:1", "b:1", "b:2"] {
            store
                .add_notice_once(reference, "billing_credit_low", "info", "Low")
                .await
                .unwrap();
        }
        store.mark_notices_read(None).await.unwrap();
        store
            .add_notice_once("b:1", "billing_credit_low", "info", "Low")
            .await
            .unwrap();
        for _ in 0..2 {
            store.add_notice("storage", "info", "Same").await.unwrap();
        }
        let page = store.notices().await.unwrap();
        assert_eq!(page["notices"].as_array().unwrap().len(), 4);
        assert_eq!(page["unread"], 2);
    }
}
