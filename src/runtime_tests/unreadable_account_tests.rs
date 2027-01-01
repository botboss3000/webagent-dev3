//! A start with account records that cannot be read (#884).
use super::*;
use webagent_access_host_storage::{AccessPolicyStore, AccountsInit};
use webagent_accounts_host::AccountsStore;

/// Overwrites the record of `id` with zero bytes of the same length and returns what is stored.
pub(super) async fn damage(store: &Store, id: &str) -> Vec<u8> {
    let changed =
        sqlx::query("UPDATE user_accounts SET value=zeroblob(length(value)) WHERE user_id=?")
            .bind(id)
            .execute(&store.accounts_pool)
            .await
            .unwrap();
    assert_eq!(changed.rows_affected(), 1);
    stored(store, id).await
}

pub(super) async fn stored(store: &Store, id: &str) -> Vec<u8> {
    sqlx::query_scalar("SELECT value FROM user_accounts WHERE user_id=?")
        .bind(id)
        .fetch_one(&store.accounts_pool)
        .await
        .unwrap()
}

pub(super) async fn person(store: &Store, name: &str) -> String {
    let made = store
        .create_user_account(name, "long-fixture-password-hash")
        .await
        .unwrap();
    made["user_id"].as_str().unwrap().to_owned()
}

/// The account is there, but nothing opens it, takes it for a new one or changes it.
async fn stays_closed(store: &Store, id: &str, name: &str, damaged: &[u8]) {
    let repo = store.accounts_repository();
    assert!(store.account_by_id(id).await.is_err(), "{name}");
    assert!(store.account_by_username(name).await.is_err(), "{name}");
    assert!(repo.identity(id).await.is_err(), "{name}");
    assert!(repo.account_exists(id).await.unwrap(), "{name}");
    let access = store.live_access(id, "shared_default").await;
    assert!(!access.is_ok_and(|access| access.admitted()), "{name}");
    let again = store.create_user_account(name, "long-fixture-password-hash");
    assert!(again.await.is_err(), "{name}");
    assert_eq!(stored(store, id).await, damaged, "{name}");
}

#[tokio::test]
async fn one_unreadable_account_does_not_stop_the_start() {
    let root = tempfile::tempdir().unwrap();
    let (broken, guest, whole, damaged) = {
        let store = Store::open(root.path()).await.unwrap();
        let broken = person(&store, "broken-person").await;
        let whole = person(&store, "whole-person").await;
        let guest = store.create_guest_account().await.unwrap();
        let guest = guest["user_id"].as_str().unwrap().to_owned();
        let damaged = [damage(&store, &broken).await, damage(&store, &guest).await];
        (broken, guest, whole, damaged)
    };
    // Twice: a start leaves the records as they are for the next one.
    for _ in 0..2 {
        let store = Store::open(root.path()).await.unwrap();
        stays_closed(&store, &broken, "broken-person", &damaged[0]).await;
        stays_closed(&store, &guest, &guest, &damaged[1]).await;
        let other = store.account_by_id(&whole).await.unwrap().unwrap();
        assert_eq!(other["username"], "whole-person");
    }
}

/// The first administrator's record is one like any other: no second one can be made for it.
#[tokio::test]
async fn an_unreadable_first_administrator_stays_closed_and_is_not_made_again() {
    let root = tempfile::tempdir().unwrap();
    let damaged = {
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("root", "long-hash-placeholder", "generation")
            .await
            .unwrap();
        person(&store, "whole-person").await;
        damage(&store, "admin").await
    };
    let store = Store::open(root.path()).await.unwrap();
    stays_closed(&store, "admin", "root", &damaged).await;
    assert!(store.has_admin_account().await.unwrap());
    let again = store.create_admin_account("other", "long-hash-placeholder", "generation");
    assert!(again.await.is_err());
    assert_eq!(stored(&store, "admin").await, damaged);
}

/// Damage to everything is no damage to one account: it looks like a wrong key or a wrong file.
/// The app's own test accounts, which are whole at first here, do not count.
#[tokio::test]
async fn a_start_that_reads_no_account_at_all_is_refused() {
    let root = tempfile::tempdir().unwrap();
    {
        let store = Store::open(root.path()).await.unwrap();
        let only = person(&store, "broken-person").await;
        damage(&store, &only).await;
        assert!(Store::open(root.path()).await.is_err());
        sqlx::query("UPDATE user_accounts SET value=zeroblob(length(value))")
            .execute(&store.accounts_pool)
            .await
            .unwrap();
    }
    assert!(Store::open(root.path()).await.is_err());
}

/// With another installation key no account is read at all, and the file is left as it is.
#[tokio::test]
async fn a_start_with_another_key_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let key = root.path().join("encryption.key");
    let right = {
        let store = Store::open(root.path()).await.unwrap();
        person(&store, "whole-person").await;
        std::fs::read(&key).unwrap()
    };
    let other = tempfile::tempdir().unwrap();
    drop(Store::open(other.path()).await.unwrap());
    std::fs::write(
        &key,
        std::fs::read(other.path().join("encryption.key")).unwrap(),
    )
    .unwrap();
    assert!(Store::open(root.path()).await.is_err());
    std::fs::write(&key, right).unwrap();
    let store = Store::open(root.path()).await.unwrap();
    assert!(store
        .account_by_username("whole-person")
        .await
        .unwrap()
        .is_some());
}

/// One alert names the account, and another comes only for a newly damaged one.
#[tokio::test]
async fn the_administrators_are_told_which_account_once() {
    use webagent_app_access::unreadable_accounts::report;
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    let alerts = || async {
        sqlx::query_scalar::<_, String>(
            "SELECT message FROM admin_alerts WHERE kind='account_unreadable' ORDER BY id",
        )
        .fetch_all(&store.app_pool)
        .await
        .unwrap()
    };
    let first = person(&store, "broken-person").await;
    let second = person(&store, "another-person").await;
    report(&store, 1).await.unwrap();
    assert!(alerts().await.is_empty());
    let whole = stored(&store, &first).await;
    damage(&store, &first).await;
    for now in 2..4 {
        report(&store, now).await.unwrap();
        let told = alerts().await;
        assert_eq!(told.len(), 1);
        assert!(told[0].contains(&first) && !told[0].contains(&second));
        assert!(!told[0].contains("broken-person"), "no usernames");
    }
    damage(&store, &second).await;
    report(&store, 4).await.unwrap();
    assert!(alerts().await[1].contains(&second));
    // Repaired, then damaged again: that is news.
    for (now, value) in [(5, whole.clone()), (6, vec![0; whole.len()])] {
        sqlx::query("UPDATE user_accounts SET value=? WHERE user_id=?")
            .bind(value)
            .bind(&first)
            .execute(&store.accounts_pool)
            .await
            .unwrap();
        report(&store, now).await.unwrap();
    }
    let told = alerts().await;
    assert_eq!(told.len(), 3);
    assert!(told[2].contains(&first));
    // Old alerts are deleted; while the accounts are still closed, the next start tells it again.
    sqlx::query("DELETE FROM admin_alerts")
        .execute(&store.app_pool)
        .await
        .unwrap();
    report(&store, 7).await.unwrap();
    assert_eq!(alerts().await.len(), 1);
}
