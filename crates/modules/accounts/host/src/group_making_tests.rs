//! Making a client's group: a stop after each step, repeats, and files that are not its own.
#![allow(clippy::unwrap_used)]
use crate::group_making::make;
use crate::{groups, place, AccountsStore};
use webagent_accounts::group_making::{begin, id_for, is_empty, row, TooManyGroups};
use webagent_host_core::test_support::store_core;
use webagent_host_core::StoreCore;

const OWNER: &str = "owner";
const AGENT: &str = "agent-one";
const MOST: u32 = 2;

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
    let (one, other) = tokio::join!(
        make(&store, OWNER, AGENT, MOST),
        make(&store, OWNER, AGENT, MOST)
    );
    let id = one.unwrap();
    assert_eq!(other.unwrap(), id);
    assert_eq!(make(&store, OWNER, AGENT, MOST).await.unwrap(), id);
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
        let begun = begin(&store.app_pool, &id, OWNER, MOST).await.unwrap();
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
        assert_eq!(make(&store, OWNER, AGENT, MOST).await.unwrap(), id);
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
        assert!(make(&store, OWNER, AGENT, MOST).await.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(state(&store).await, "making");
    }
}

#[tokio::test]
async fn a_group_of_somebody_else_or_one_being_deleted_is_not_taken() {
    let (_root, store) = store().await;
    let id = make(&store, OWNER, AGENT, MOST).await.unwrap();
    assert!(begin(&store.app_pool, &id, "other", MOST).await.is_err());
    sqlx::query("UPDATE account_groups SET state='deleting'")
        .execute(&store.app_pool)
        .await
        .unwrap();
    assert!(make(&store, OWNER, AGENT, MOST).await.is_err());
}

/// Every row counts, also one a stop left unfinished; a group that is there is found at any time.
#[tokio::test]
async fn an_owner_has_no_more_groups_than_allowed() {
    let (_root, store) = store().await;
    let first = make(&store, OWNER, AGENT, MOST).await.unwrap();
    let left = id_for(OWNER, "agent-two").unwrap();
    begin(&store.app_pool, &left, OWNER, MOST).await.unwrap();
    let more = make(&store, OWNER, "agent-three", MOST).await;
    assert!(more.unwrap_err().is::<TooManyGroups>());
    let third = id_for(OWNER, "agent-three").unwrap();
    assert_eq!(row(&store.app_pool, &third).await.unwrap(), None);
    assert!(!place::database_file(&store.root, &third).exists());

    // Also when the limit was lowered since.
    assert_eq!(make(&store, OWNER, AGENT, 1).await.unwrap(), first);
    assert_eq!(make(&store, OWNER, "agent-two", 1).await.unwrap(), left);
    // Somebody else has their own number.
    make(&store, "other", AGENT, MOST).await.unwrap();
}

#[tokio::test]
async fn two_at_once_do_not_both_take_the_last_place() {
    let (_root, store) = store().await;
    let (one, other) = tokio::join!(
        make(&store, OWNER, "agent-two", 1),
        make(&store, OWNER, "agent-three", 1)
    );
    assert_eq!(usize::from(one.is_ok()) + usize::from(other.is_ok()), 1);
}
