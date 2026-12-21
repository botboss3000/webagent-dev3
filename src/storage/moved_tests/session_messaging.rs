//! Tests of `webagent_store_host::session_messaging` that need the whole app (root split P2b kept them in the root).
#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use webagent_store_host::session_messaging::*;
#[cfg(test)]
mod core_spawn_tests {
    use super::*;
    use crate::store::session::SessionMessagingStoreExt;
    #[tokio::test]
    async fn transaction_capacity_counts_queued_children_and_frees_settled_slots() {
        let (_root, app) = crate::runtime_tests::fixture_uninitialized().await;
        app.store
            .put(
                "receipt:agent_message:parent:first",
                &json!({"result":{"session_created":true,"session_id":"child"}}),
            )
            .await
            .unwrap();
        app.store.put("followup_queue:child",&json!({"schema_version":1,"session_id":"child","revision":0,"held":false,"entries":[{"status":"pending"}]})).await.unwrap();
        let limits = json!({"depth":0,"max_depth":2,"max_children":1,"max_active":1});
        {
            let mut tx = app.store.pool.begin().await.unwrap();
            assert!(app
                .store
                .require_spawn_capacity(&mut tx, "parent", &limits)
                .await
                .is_err());
        }
        app.store.put("followup_queue:child",&json!({"schema_version":1,"session_id":"child","revision":1,"held":false,"entries":[]})).await.unwrap();
        {
            let mut tx = app.store.pool.begin().await.unwrap();
            assert!(app
                .store
                .require_spawn_capacity(&mut tx, "parent", &limits)
                .await
                .is_ok());
        }
        let mut nested = limits.clone();
        nested["depth"] = json!(1);
        {
            let mut tx = app.store.pool.begin().await.unwrap();
            assert!(app
                .store
                .require_spawn_capacity(&mut tx, "parent", &nested)
                .await
                .is_err());
        }
        nested["depth"] = json!(3);
        {
            let mut tx = app.store.pool.begin().await.unwrap();
            assert!(app
                .store
                .require_spawn_capacity(&mut tx, "parent", &nested)
                .await
                .is_err());
        }
    }
}

#[cfg(test)]
mod notice_tests {
    use super::*;

    /// A notice carries the reply's image captures, bounded, and nothing that is not one.
    #[test]
    fn a_notice_carries_bounded_image_captures() {
        let link = json!({"files":[
            {"id":"a","name":"desktop.png","media_type":"image/png","preview":true},
            {"id":"b","name":"phone.png","media_type":"image/png","preview":true},
            {"id":"c","name":"notes.txt","media_type":"text/plain","preview":true},
            {"id":"d","name":"raw.png","media_type":"image/png","preview":false},
            {"id":"e","name":"3.png","media_type":"image/png","preview":true},
            {"id":"f","name":"4.png","media_type":"image/png","preview":true},
            {"id":"g","name":"5.png","media_type":"image/png","preview":true}
        ]});
        let files =
            <Store as crate::store::session::SessionMessagingStoreExt>::notice_attachments(&link);
        assert_eq!(files.len(), 4, "bounded to four captures");
        assert_eq!(files[0]["id"], "a");
        assert!(files.iter().all(|file| file["media_type"] == "image/png"));
        assert!(
            <Store as crate::store::session::SessionMessagingStoreExt>::notice_attachments(
                &json!({"files":[]})
            )
            .is_empty()
        );
    }
}
