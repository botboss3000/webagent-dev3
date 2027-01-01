//! The whole start with the accounts in their own file.
use super::*;
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore};
use webagent_accounts_host::{place, AccountsStore};

async fn people(store: &Store) -> Vec<String> {
    store.all_user_ids().await.unwrap()
}

#[tokio::test]
async fn the_accounts_are_only_in_their_own_file_and_a_read_error_is_an_error() {
    let root = tempfile::tempdir().unwrap();
    let (before, first) = {
        let store = Store::open(root.path()).await.unwrap();
        let made = store
            .create_user_account("first-person", "long-fixture-password-hash")
            .await
            .unwrap();
        let old: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('user_accounts','guest_details')",
        )
        .fetch_one(&store.app_pool)
        .await
        .unwrap();
        assert_eq!(old, 0);
        let changes = store.access_audit(50).await.unwrap();
        assert!(changes
            .iter()
            .any(|change| change["kind"] == "account_created"));
        let first = made["user_id"].as_str().unwrap().to_owned();
        (people(&store).await, first)
    };
    let store = Store::open(root.path()).await.unwrap();
    assert_eq!(people(&store).await, before);
    // What cannot be read is an error to every finder, never "no such account" (rule R1).
    sqlx::query("ALTER TABLE user_accounts RENAME TO out_of_reach")
        .execute(&store.accounts_pool)
        .await
        .unwrap();
    let repo = store.accounts_repository();
    assert!(store.account_by_id(&first).await.is_err());
    assert!(store.account_by_username("first-person").await.is_err());
    assert!(store.all_user_ids().await.is_err());
    assert!(store.verified_email(&first).await.is_err());
    assert!(store.has_admin_account().await.is_err());
    assert!(repo.account_exists(&first).await.is_err());
    assert!(repo.identity(&first).await.is_err());
    assert!(repo.is_test_account_id(&first).await.is_err());
    let access = store.live_access(&first, "shared_default").await;
    assert!(!access.is_ok_and(|access| access.admitted()));
}

/// A client group beside the app's accounts: its people are in every scan, and an unreadable
/// group stops neither the start nor makes anybody's files go.
#[tokio::test]
async fn an_unreadable_client_group_stops_no_start_and_deletes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let (group, person) = {
        let store = Store::open(root.path()).await.unwrap();
        let group = place::make_group(root.path(), &store.app_pool, &store.codec, "client")
            .await
            .unwrap();
        let made = webagent_accounts_host::groups::open(&store, group.clone())
            .await
            .unwrap()
            .repository()
            .create_user_account(
                "client-person",
                "long-fixture-password-hash",
                webagent_access::initial_user_access(),
            )
            .await
            .unwrap();
        let person = made["user_id"].as_str().unwrap().to_owned();
        let own = store.for_user(&person).await.unwrap();
        own.put("probe", &json!({"kept":true})).await.unwrap();
        assert!(store.account_ids().await.unwrap().contains(&person));
        // No access yet, neither to the app's agents nor with a forged place in them.
        let access = store.live_access(&person, "shared_default").await;
        assert!(!access.is_ok_and(|access| access.admitted()));
        (group, person)
    };
    let id = group.as_str();
    std::fs::remove_file(root.path().join(format!("user_accounts/{id}/{id}.db"))).unwrap();
    let store = Store::open(root.path()).await.unwrap();
    assert!(people(&store).await.contains(&person));
    assert!(store.account_by_id(&person).await.is_err());
    assert!(store.remove_account_files(&person).await.is_err());
    // Also when a stop left open whether the account is there.
    sqlx::query("UPDATE account_index SET pending=1 WHERE user_id=?")
        .bind(&person)
        .execute(&store.app_pool)
        .await
        .unwrap();
    assert!(store.remove_account_files(&person).await.is_err());
    drop(store);
    Store::open(root.path()).await.unwrap();
    assert!(root.path().join("user_data").join(&person).exists());
    assert!(!root
        .path()
        .join(format!("user_accounts/{id}/{id}.db"))
        .exists());
}

/// Another program that is starting may hold `app.db` for longer than a connection waits for it:
/// a start waits for that program, not for the database.
#[tokio::test]
async fn a_start_waits_for_another_that_takes_long() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    let lock = place::starting(root.path()).await.unwrap();
    let held = store.app_pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let starting = async {
        tokio::time::sleep(std::time::Duration::from_secs(7)).await;
        held.rollback().await.unwrap();
        drop(lock);
        std::time::Instant::now()
    };
    let start = async {
        let started = Store::open(root.path()).await;
        (started, std::time::Instant::now())
    };
    let (ended, (started, ready)) = tokio::join!(starting, start);
    assert!(started.is_ok(), "{:#}", started.err().unwrap());
    assert!(ready >= ended);
}
