//! Tests of `webagent_store_host::naming` that need the whole app (root split P2b kept them in the root).
#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use webagent_store_host::naming::*;
#[cfg(test)]
mod participation_tests {
    use super::*;
    #[tokio::test]
    async fn naming_binds_trusted_admitted_author_instead_of_storage_owner() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let actor = app
            .store
            .create_user_account("naming-participant", "long-hash-placeholder")
            .await
            .unwrap()["user_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut session = app
            .store
            .get(&format!("session:{sid}"))
            .await
            .unwrap()
            .unwrap();
        session["auto_naming"] = json!({"stage":"awaiting_message"});
        app.store
            .put(&format!("session:{sid}"), &session)
            .await
            .unwrap();
        let mut tx = app.store.pool.begin().await.unwrap();
        app.store
            .begin_session_naming(
                &mut tx,
                &sid,
                "participant-run",
                &json!({"author_id":actor,"content":"Participant title"}),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let saved = app
            .store
            .get(&format!("session:{sid}"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(saved["auto_naming"]["requester_user_id"], actor);
        assert_ne!(
            saved["auto_naming"]["requester_user_id"],
            app.store.current_user_id()
        );
        assert_eq!(saved["auto_naming"]["participation_generation"], 0);
    }
}
