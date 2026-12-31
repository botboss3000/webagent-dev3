//! The whole start with accounts that get their own file, and the older start after the way back.
use super::*;
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore};
use webagent_accounts_host::{place, AccountsStore};

async fn people(store: &Store) -> Vec<String> {
    store.all_user_ids().await.unwrap()
}

/// The accounts' file holds nothing that the move and the way back do not know: they would leave
/// it out without an error. A new table or kind of record there belongs in `TABLES`
/// (`account_database.rs`) first.
async fn only_known_records(store: &Store) {
    let mut file = store.accounts_pool.acquire().await.unwrap();
    let mut held: Vec<(String, i64)> = Vec::new();
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT GLOB 'sqlite_*'
        AND name<>'accounts_file'",
    )
    .fetch_all(&mut *file)
    .await
    .unwrap();
    for name in names {
        let rows = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM \"{name}\""))
            .fetch_one(&mut *file)
            .await
            .unwrap();
        held.push((name, rows));
    }
    let any = |_: &[u8]| -> anyhow::Result<serde_json::Value> { Ok(serde_json::Value::Null) };
    let mut known: Vec<(String, i64)> =
        webagent_accounts::account_database::unreadable(&mut file, &any)
            .await
            .unwrap()
            .into_iter()
            .map(|table| (table.table.to_owned(), table.rows))
            .collect();
    held.sort();
    known.sort();
    assert_eq!(held, known);
}

#[tokio::test]
async fn a_start_moves_the_accounts_and_the_way_back_brings_them_all() {
    let root = tempfile::tempdir().unwrap();
    let first = {
        let store = Store::open_moving(root.path(), false).await.unwrap();
        let made = store
            .create_user_account("before-the-move", "long-fixture-password-hash")
            .await
            .unwrap();
        assert!(store.accounts_place.cipher.is_none());
        made["user_id"].as_str().unwrap().to_owned()
    };
    let (before, second) = {
        let store = Store::open_moving(root.path(), true).await.unwrap();
        assert!(store.accounts_place.cipher.is_some());
        assert!(people(&store).await.contains(&first));
        let made = store
            .create_user_account("after-the-move", "long-fixture-password-hash")
            .await
            .unwrap();
        let old: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM user_accounts WHERE username=?")
            .bind("after-the-move")
            .fetch_one(&store.app_pool)
            .await
            .unwrap();
        assert_eq!(old, 0);
        // The list of changes opens both kinds, each with its own key.
        let changes = store.access_audit(50).await.unwrap();
        assert!(changes
            .iter()
            .any(|change| change["kind"] == "account_created"));
        only_known_records(&store).await;
        let second = made["user_id"].as_str().unwrap().to_owned();
        (people(&store).await, second)
    };
    {
        // The ordinary start finds the file by itself.
        let store = Store::open(root.path()).await.unwrap();
        assert!(store.accounts_place.cipher.is_some());
        assert_eq!(people(&store).await, before);
        // What cannot be read is an error to every finder, never "no such account" (rule R1).
        sqlx::query("ALTER TABLE user_accounts RENAME TO out_of_reach")
            .execute(&store.accounts_pool)
            .await
            .unwrap();
        let repo = store.accounts_repository();
        assert!(store.account_by_id(&first).await.is_err());
        assert!(store.account_by_username("before-the-move").await.is_err());
        assert!(store.all_user_ids().await.is_err());
        assert!(store.verified_email(&first).await.is_err());
        assert!(store.has_admin_account().await.is_err());
        assert!(repo.account_exists(&first).await.is_err());
        assert!(repo.identity(&first).await.is_err());
        assert!(repo.is_test_account_id(&first).await.is_err());
        let access = store.live_access(&first, "shared_default").await;
        assert!(!access.is_ok_and(|access| access.admitted()));
        sqlx::query("ALTER TABLE out_of_reach RENAME TO user_accounts")
            .execute(&store.accounts_pool)
            .await
            .unwrap();
    }
    assert!(place::run_copy_back(root.path()).await.unwrap().is_some());
    assert!(place::run_copy_back(root.path()).await.unwrap().is_none());
    let store = Store::open_moving(root.path(), false).await.unwrap();
    assert!(store.accounts_place.cipher.is_none());
    assert_eq!(people(&store).await, before);
    assert!(store.account_by_id(&second).await.unwrap().is_some());
}

/// An old single database is imported before the accounts move; one that turns up afterwards is
/// refused before anything is imported.
#[tokio::test]
async fn an_old_database_is_imported_before_the_move_or_refused() {
    async fn old_database(root: &std::path::Path, store: &Store) {
        let path = root.join("runtime.sqlite");
        let old = sqlx::SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB NOT NULL);
            CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT NOT NULL,
                kind TEXT NOT NULL,payload BLOB NOT NULL);
            CREATE TABLE run_index(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,
                status TEXT NOT NULL,updated_at INTEGER NOT NULL);",
        )
        .execute(&old)
        .await
        .unwrap();
        let first = json!({"username": "old-admin", "password_hash": "long-fixture-password-hash",
            "generation": "old"});
        for (key, value) in [("admin", first), ("a_setting", json!({"old": true}))] {
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                .bind(key)
                .bind(store.seal(&value).unwrap())
                .execute(&old)
                .await
                .unwrap();
        }
        old.close().await;
    }
    // The key is there, the old database not yet imported.
    let root = tempfile::tempdir().unwrap();
    {
        let store = Store::open_moving(root.path(), false).await.unwrap();
        old_database(root.path(), &store).await;
    }
    let store = Store::open_moving(root.path(), true).await.unwrap();
    assert!(store.accounts_place.cipher.is_some());
    assert!(people(&store).await.contains(&"admin".to_owned()));
    assert!(store.get("a_setting").await.unwrap().is_some());
    drop(store);
    assert!(Store::open_moving(root.path(), true).await.is_ok());

    let root = tempfile::tempdir().unwrap();
    {
        let store = Store::open_moving(root.path(), true).await.unwrap();
        assert!(store.accounts_place.cipher.is_some());
        old_database(root.path(), &store).await;
    }
    let error = Store::open_moving(root.path(), true).await.err().unwrap();
    assert!(format!("{error:#}").contains("never imported"), "{error:#}");
    std::fs::rename(root.path().join("runtime.sqlite"), root.path().join("kept")).unwrap();
    let store = Store::open_moving(root.path(), true).await.unwrap();
    assert!(store.get("a_setting").await.unwrap().is_none());
    assert!(!people(&store).await.contains(&"admin".to_owned()));
}

/// A move holds `app.db` for longer than a connection waits for it: a program that starts
/// meanwhile waits for the move, not for the database.
#[tokio::test]
async fn a_start_waits_for_a_move_that_takes_long() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open_moving(root.path(), false).await.unwrap();
    let lock = place::starting(root.path()).await.unwrap();
    let held = store.app_pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let moving = async {
        tokio::time::sleep(std::time::Duration::from_secs(7)).await;
        held.rollback().await.unwrap();
        drop(lock);
        std::time::Instant::now()
    };
    let start = async {
        let started = Store::open_moving(root.path(), false).await;
        (started, std::time::Instant::now())
    };
    let (ended, (started, ready)) = tokio::join!(moving, start);
    assert!(started.is_ok(), "{:#}", started.err().unwrap());
    assert!(ready >= ended);
}
