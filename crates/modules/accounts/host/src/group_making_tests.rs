//! Making a client's group: a stop after each step, repeats, and files that are not its own.
#![allow(clippy::unwrap_used)]
use crate::group_making::make;
use crate::{groups, place, AccountsStore};
use webagent_accounts::group_making::{begin, id_for, is_empty, row};
use webagent_host_core::test_support::store_core;
use webagent_host_core::StoreCore;

const OWNER: &str = "owner";
const AGENT: &str = "agent-one";

async fn store() -> (tempfile::TempDir, StoreCore) {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    store.accounts_repository().initialize().await.unwrap();
    (root, store)
}
async fn state(store: &StoreCore) -> String {
    let id = id_for(OWNER, AGENT).unwrap();
    row(&store.app_pool, &id).await.unwrap().unwrap().state
}

#[test]
fn each_owner_and_agent_has_one_group_of_its_own() {
    let id = id_for(OWNER, AGENT).unwrap();
    assert_eq!(id, id_for(OWNER, AGENT).unwrap());
    for (owner, agent) in [
        ("other", AGENT),
        (OWNER, "agent-two"),
        ("ownera", "gent-one"),
    ] {
        assert_ne!(id, id_for(owner, agent).unwrap());
    }
}

#[tokio::test]
async fn a_repeat_finds_the_same_group() {
    let (_root, store) = store().await;
    let (one, other) = tokio::join!(make(&store, OWNER, AGENT), make(&store, OWNER, AGENT));
    let id = one.unwrap();
    assert_eq!(other.unwrap(), id);
    assert_eq!(make(&store, OWNER, AGENT).await.unwrap(), id);
    assert_eq!(state(&store).await, "in_use");
    assert!(is_empty(&store.app_pool, &id).await.unwrap());
    let group = groups::open(&store, id).await.unwrap();
    assert!(group.repository().all_user_ids().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_next_try_goes_on_after_a_stop() {
    // After the row, and after the file.
    for file in [false, true] {
        let (_root, store) = store().await;
        let id = id_for(OWNER, AGENT).unwrap();
        let begun = begin(&store.app_pool, &id, OWNER).await.unwrap();
        if file {
            let (root, app) = (&store.root, &store.app_pool);
            place::make_file(root, app, &store.codec, &id, &begun.file_id)
                .await
                .unwrap();
        }
        assert!(
            groups::open(&store, id.clone()).await.is_err(),
            "unfinished"
        );
        assert_eq!(make(&store, OWNER, AGENT).await.unwrap(), id);
        let after = row(&store.app_pool, &id).await.unwrap().unwrap();
        assert_eq!(after.file_id, begun.file_id);
        assert!(groups::open(&store, id).await.is_ok());
    }
}

#[tokio::test]
async fn a_strange_file_is_refused_and_stays() {
    for readable in [false, true] {
        let (_root, store) = store().await;
        let id = id_for(OWNER, AGENT).unwrap();
        let path = place::database_file(&store.root, &id);
        if readable {
            let (root, app) = (&store.root, &store.app_pool);
            place::make_file(root, app, &store.codec, &id, "another")
                .await
                .unwrap();
        } else {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"not a database").unwrap();
        }
        let before = std::fs::read(&path).unwrap();
        assert!(make(&store, OWNER, AGENT).await.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(state(&store).await, "making");
    }
}

#[tokio::test]
async fn a_group_of_somebody_else_or_one_being_deleted_is_not_taken() {
    let (_root, store) = store().await;
    let id = make(&store, OWNER, AGENT).await.unwrap();
    assert!(begin(&store.app_pool, &id, "other").await.is_err());
    sqlx::query("UPDATE account_groups SET state='deleting'")
        .execute(&store.app_pool)
        .await
        .unwrap();
    assert!(make(&store, OWNER, AGENT).await.is_err());
}
