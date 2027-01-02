//! Two clients' groups beside the app's own accounts, all with made-up people.
#![allow(clippy::unwrap_used)]
use super::*;
use crate::place;
use std::path::PathBuf;
use std::sync::Arc;
use webagent_access::client_accounts::OpenAccounts as _;
use webagent_accounts::groups::{client_entry, AccountsId};
use webagent_host_core::account_groups::OpenGroups;
use webagent_host_core::test_support::store_core;
use webagent_storage::pool::Busy;

const HASH: &str = "long-fixture-password-hash";

struct Fixture {
    _root: tempfile::TempDir,
    store: StoreCore,
    a: AccountsId,
    b: AccountsId,
}
impl Fixture {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = store_core(root.path(), "admin").await;
        store.accounts_repository().initialize().await.unwrap();
        let a = make(&store, "client-a").await;
        let b = make(&store, "client-b").await;
        Self {
            _root: root,
            store,
            a,
            b,
        }
    }
    /// A new person of `group`; returns the ID.
    async fn person(&self, group: &AccountsId, name: &str) -> String {
        let group = groups::open(&self.store, group.clone()).await.unwrap();
        let made = group
            .repository()
            .create_user_account(name, HASH, webagent_access::initial_user_access())
            .await
            .unwrap();
        id(&made)
    }
    fn file(&self, group: &AccountsId) -> PathBuf {
        let id = group.as_str();
        self.store.root.join(format!("user_accounts/{id}/{id}.db"))
    }
    /// The same installation in a program that has no group open.
    async fn restart(&mut self) {
        for group in [&self.a, &self.b] {
            let open = groups::open(&self.store, group.clone()).await.unwrap();
            webagent_storage::pool::close_pool(open.pool()).await;
        }
        self.store.accounts_place.groups = Arc::default();
    }
    async fn app(&self, sql: &str) {
        sqlx::raw_sql(sql)
            .execute(&self.store.app_pool)
            .await
            .unwrap();
    }
}
async fn make(store: &StoreCore, owner: &str) -> AccountsId {
    place::make_group(&store.root, &store.app_pool, &store.codec, owner)
        .await
        .unwrap()
}
fn id(account: &Value) -> String {
    account["user_id"].as_str().unwrap().to_owned()
}

#[test]
fn only_the_two_forms_of_an_id_are_accepted() {
    let digits = "0123456789abcdef".repeat(2);
    assert!(AccountsId::parse("app_accounts").unwrap().is_app());
    assert!(!AccountsId::parse(&format!("acc_{digits}"))
        .unwrap()
        .is_app());
    for wrong in [
        String::new(),
        digits.clone(),
        "acc_".into(),
        format!("acc_{}", &digits[1..]),
        format!("acc_{digits}0"),
        format!("acc_{}", digits.to_uppercase()),
        format!("acc_../{}", &digits[3..]),
        "app_accounts/".into(),
    ] {
        assert!(AccountsId::parse(&wrong).is_err(), "{wrong}");
    }
}

#[tokio::test]
async fn everybody_is_found_in_their_own_group_only() {
    let f = Fixture::new().await;
    let store = &f.store;
    // One name in all three: an ID finds its own, a name only the app's.
    let own = id(&store.create_user_account("same-name", HASH).await.unwrap());
    let of_a = f.person(&f.a, "same-name").await;
    let of_b = f.person(&f.b, "same-name").await;
    for user in [&own, &of_a, &of_b] {
        let found = store.account_by_id(user).await.unwrap().unwrap();
        assert_eq!(&id(&found), user);
        assert!(store.account_exists(user).await.unwrap());
        let listed = store.listed_account(user).await.unwrap();
        assert_eq!(&id(&listed.whole().unwrap()), user);
        assert!(store.user_profile(user).await.unwrap().is_some());
    }
    let named = store.account_by_username("same-name").await.unwrap();
    assert_eq!(id(&named.unwrap()), own);
    let mut everybody = vec![own.clone(), of_a.clone(), of_b.clone()];
    everybody.sort();
    assert_eq!(store.all_user_ids().await.unwrap(), everybody);
    // No group reads another's.
    for (group, stranger) in [(&f.a, &of_b), (&f.b, &of_a), (&f.a, &own)] {
        let group = groups::open(store, group.clone()).await.unwrap();
        assert!(!group.repository().account_exists(stranger).await.unwrap());
    }
    assert!(store.account_by_id("nobody").await.unwrap().is_none());
    assert!(!store.account_exists("nobody").await.unwrap());
    let nobody = store.listed_account("nobody").await.unwrap();
    assert_eq!(nobody, ListedAccount::Gone);
    // A damaged record in a client's group is not taken for an account that is gone.
    let group = groups::open(store, f.a.clone()).await.unwrap();
    sqlx::query("UPDATE user_accounts SET value=zeroblob(8) WHERE user_id=?")
        .bind(&of_a)
        .execute(group.pool())
        .await
        .unwrap();
    let damaged = store.listed_account(&of_a).await.unwrap();
    assert_eq!(damaged, ListedAccount::Unreadable);
}

#[tokio::test]
async fn a_group_that_cannot_be_used_is_an_error_and_never_replaced() {
    let mut f = Fixture::new().await;
    let of_a = f.person(&f.a, "person").await;
    let of_b = f.person(&f.b, "person").await;
    f.restart().await;
    let (file, aside) = (f.file(&f.a), f.store.root.join("aside.db"));
    std::fs::rename(&file, &aside).unwrap();
    let refused = |f: &Fixture, what: &'static str| {
        let (store, user) = (f.store.clone(), of_a.clone());
        async move {
            assert!(store.account_by_id(&user).await.is_err(), "{what}");
            // Work over everybody goes on without that person.
            let listed = store.listed_account(&user).await.unwrap();
            assert_eq!(listed, ListedAccount::Unreadable, "{what}");
            assert!(store.user_profile(&user).await.is_err(), "{what}");
            assert!(store.verified_email(&user).await.is_err(), "{what}");
            // Nobody takes that person for gone.
            assert!(store.account_exists(&user).await.unwrap(), "{what}");
            assert!(
                store.all_user_ids().await.unwrap().contains(&user),
                "{what}"
            );
        }
    };
    refused(&f, "missing").await;
    assert!(!file.exists(), "no empty file in its place");
    std::fs::copy(f.file(&f.b), &file).unwrap();
    refused(&f, "another group's file").await;
    std::fs::write(&file, b"").unwrap();
    refused(&f, "empty").await;
    assert_eq!(std::fs::metadata(&file).unwrap().len(), 0);
    std::fs::rename(&aside, &file).unwrap();
    for state in ["making", "deleting"] {
        f.app(&format!(
            "UPDATE account_groups SET state='{state}' WHERE owner_id='client-a'"
        ))
        .await;
        refused(&f, state).await;
    }
    f.app("UPDATE account_groups SET state='in_use',file_id='other' WHERE owner_id='client-a'")
        .await;
    refused(&f, "another file's ID").await;
    f.app("DELETE FROM account_groups WHERE owner_id='client-a'")
        .await;
    refused(&f, "unknown").await;
    // The other group and everybody else are not concerned.
    assert!(f.store.account_by_id(&of_b).await.unwrap().is_some());
    assert!(f.store.account_by_id("nobody").await.unwrap().is_none());
}

#[tokio::test]
async fn what_a_stop_leaves_in_the_index_is_judged_by_the_file() {
    let mut f = Fixture::new().await;
    let there = f.person(&f.a, "person").await;
    // Stopped before the account was stored; before the entry of a stored one was settled.
    f.app(&format!(
        "INSERT INTO account_index(user_id,accounts_id,pending) VALUES('never','{}',1);
        UPDATE account_index SET pending=1 WHERE user_id='{there}'",
        f.a.as_str()
    ))
    .await;
    assert!(f.store.account_by_id("never").await.unwrap().is_none());
    assert!(!f.store.account_exists("never").await.unwrap());
    assert!(f.store.account_exists(&there).await.unwrap());
    assert_eq!(f.store.all_user_ids().await.unwrap(), [there.clone()]);
    // Without the file nobody can say; so nobody is gone.
    f.restart().await;
    std::fs::remove_file(f.file(&f.a)).unwrap();
    assert!(f.store.account_exists("never").await.is_err());
    assert!(f.store.account_exists(&there).await.is_err());
    assert_eq!(f.store.all_user_ids().await.unwrap().len(), 2);
}

#[tokio::test]
async fn an_account_and_its_index_entry_come_and_go_together() {
    let f = Fixture::new().await;
    let pool = &f.store.app_pool;
    let group = groups::open(&f.store, f.a.clone()).await.unwrap();
    let repo = group.repository();
    let guest = repo
        .create_guest_account(webagent_access::initial_guest_access())
        .await
        .unwrap();
    let guest = id(&guest);
    let entry = client_entry(pool, &guest).await.unwrap().unwrap();
    assert_eq!((entry.group, entry.pending), (f.a.clone(), false));
    f.app(
        "CREATE TRIGGER no_mark BEFORE UPDATE ON account_index
            BEGIN SELECT RAISE(ABORT,'test'); END;
        CREATE TRIGGER no_entry BEFORE INSERT ON account_index
            BEGIN SELECT RAISE(ABORT,'test'); END",
    )
    .await;
    assert!(repo
        .delete_guest(&guest, &serde_json::json!({}))
        .await
        .is_err());
    assert!(repo.account_exists(&guest).await.unwrap());
    let refused = repo
        .create_user_account("person", HASH, webagent_access::initial_user_access())
        .await;
    assert!(refused.is_err());
    assert_eq!(repo.all_user_ids().await.unwrap(), [guest.clone()]);
    f.app("DROP TRIGGER no_mark; DROP TRIGGER no_entry").await;
    repo.delete_guest(&guest, &serde_json::json!({}))
        .await
        .unwrap();
    assert!(client_entry(pool, &guest).await.unwrap().is_none());
    assert!(!f.store.account_exists(&guest).await.unwrap());
}

#[tokio::test]
async fn the_administrator_and_test_accounts_are_the_apps_own() {
    let f = Fixture::new().await;
    f.app(&format!(
        "INSERT INTO account_index(user_id,accounts_id) VALUES('admin','{}')",
        f.a.as_str()
    ))
    .await;
    assert!(!f.store.account_exists("admin").await.unwrap());
    assert!(f.store.account_by_id("admin").await.unwrap().is_none());
    let group = groups::open(&f.store, f.a.clone()).await.unwrap();
    let repo = group.repository();
    assert!(repo.ensure_test_account("free", "user").await.is_err());
    assert!(repo
        .create_test_guest_account(webagent_access::initial_guest_access())
        .await
        .is_err());
    let mut tx = repo.begin_immediate().await.unwrap();
    assert!(repo
        .create_admin_in(
            &mut tx,
            "admin",
            HASH,
            "generation",
            webagent_access::initial_admin_access()
        )
        .await
        .is_err());
    assert!(repo.repair_index().await.is_err());
}

#[tokio::test]
async fn a_group_in_use_is_never_closed_for_another() {
    let mut f = Fixture::new().await;
    let (of_a, of_b) = (f.person(&f.a, "one").await, f.person(&f.b, "two").await);
    f.store.accounts_place.groups = Arc::new(OpenGroups::new(1));
    let used = groups::open(&f.store, f.a.clone()).await.unwrap();
    let error = f.store.account_by_id(&of_b).await.unwrap_err();
    assert!(error.is::<Busy>(), "{error:#}");
    assert!(used.repository().account_exists(&of_a).await.unwrap());
    // A waiting request goes on as soon as the group is free.
    let (found, ()) = tokio::join!(f.store.account_by_id(&of_b), async {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        drop(used);
    });
    assert!(found.unwrap().is_some());
    // And back, with many at once.
    let store = &f.store;
    let (a, b) = (of_a.as_str(), of_b.as_str());
    let (one, two, three) = tokio::join!(
        store.account_by_id(a),
        store.account_by_id(b),
        store.account_by_id(a)
    );
    for found in [one, two, three] {
        assert!(found.unwrap().is_some());
    }
}

#[tokio::test]
async fn opening_a_group_puts_its_index_right() {
    let mut f = Fixture::new().await;
    let (lost, kept) = (f.person(&f.a, "one").await, f.person(&f.a, "two").await);
    let of_b = f.person(&f.b, "three").await;
    f.restart().await;
    f.app(&format!(
        "DELETE FROM account_index WHERE user_id='{lost}';
        UPDATE account_index SET pending=1 WHERE user_id='{kept}';
        INSERT INTO account_index(user_id,accounts_id,pending) VALUES('never','{}',1)",
        f.a.as_str()
    ))
    .await;
    let open = groups::open(&f.store, f.a.clone()).await.unwrap();
    drop(open);
    for user in [&lost, &kept] {
        let entry = client_entry(&f.store.app_pool, user)
            .await
            .unwrap()
            .unwrap();
        assert_eq!((entry.group, entry.pending), (f.a.clone(), false));
    }
    let pool = &f.store.app_pool;
    assert!(client_entry(pool, "never").await.unwrap().is_none());
    // An ID the index has under another group: this file stays closed, the index as it was.
    f.restart().await;
    f.app(&format!(
        "UPDATE account_index SET accounts_id='{}' WHERE user_id='{lost}'",
        f.b.as_str()
    ))
    .await;
    assert!(groups::open(&f.store, f.a.clone()).await.is_err());
    let entry = client_entry(&f.store.app_pool, &lost)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.group, f.b);
    assert!(f.store.account_by_id(&of_b).await.unwrap().is_some());
}

/// Puts a copy of `file` in its place, as somebody does who restores a backup.
fn put_back(file: &std::path::Path) {
    let backup = file.with_extension("backup");
    std::fs::copy(file, &backup).unwrap();
    std::fs::remove_file(file).unwrap();
    // A file system that hands out the same number again still gives another time of creation.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::copy(&backup, file).unwrap();
    std::fs::remove_file(backup).unwrap();
}

#[tokio::test]
async fn a_backup_put_back_switches_the_sign_in_from_the_website_off() {
    let mut f = Fixture::new().await;
    let now = async |f: &Fixture| {
        let open = groups::open(&f.store, f.a.clone()).await.unwrap();
        open.repository()
            .client_connection()
            .await
            .unwrap()
            .unwrap()
    };
    let switch_on = async |f: &Fixture, seen: i64| {
        let open = groups::open(&f.store, f.a.clone()).await.unwrap();
        let done = open.repository().switch_connection(true, seen, 2).await;
        done.unwrap().unwrap();
    };
    let told = async |f: &Fixture| -> i64 {
        let open = groups::open(&f.store, f.a.clone()).await.unwrap();
        sqlx::query_scalar("SELECT COUNT(*) FROM events WHERE kind='client_pass_changed'")
            .fetch_one(open.pool())
            .await
            .unwrap()
    };
    let key = {
        let open = groups::open(&f.store, f.a.clone()).await.unwrap();
        let made = open.repository().add_connection_key(1).await;
        made.unwrap().unwrap()
    };
    switch_on(&f, now(&f).await.revision).await;
    let (on, events) = (now(&f).await, told(&f).await);
    assert!(on.enabled && on.restored_at.is_none());

    // The next start of the program finds the same file and writes nothing.
    f.restart().await;
    assert_eq!((now(&f).await, told(&f).await), (on.clone(), events));

    // Only this file is put back; app.db stays as it is.
    f.restart().await;
    put_back(&f.file(&f.a));
    let off = now(&f).await;
    assert!(!off.enabled && off.restored_at.is_some());
    // Above whatever was given between the backup and now.
    assert!(off.epoch > 1_700_000_000 && off.revision > 1_700_000_000);
    assert_eq!(told(&f).await, events + 1);
    f.restart().await;
    assert_eq!((now(&f).await, told(&f).await), (off.clone(), events + 1));

    // A backup from before the owner switched on again: what was let in since then stays out too.
    let file = f.file(&f.a);
    let second = file.with_extension("second");
    f.restart().await;
    std::fs::copy(&file, &second).unwrap();
    switch_on(&f, off.revision).await;
    let between = now(&f).await;
    f.restart().await;
    std::fs::remove_file(&file).unwrap();
    std::fs::rename(&second, &file).unwrap();
    let off = now(&f).await;
    assert!(!off.enabled && off.epoch > between.epoch && off.revision > on.revision);

    // Switched on again it stays on, and what was let in before the backup stays out.
    switch_on(&f, off.revision).await;
    f.restart().await;
    let again = now(&f).await;
    assert!(again.enabled && again.restored_at.is_none());
    let open = groups::open(&f.store, f.a.clone()).await.unwrap();
    let holds = async |epoch| {
        let holds = open.repository();
        let holds = holds.connection_holds(&again.id, epoch, key.id()).await;
        holds.unwrap()
    };
    assert!(holds(again.epoch).await && !holds(on.epoch).await);
    drop(open);

    // Without a mark, or with one from where no time of creation could be read, it counts as a copy.
    let number = {
        use webagent_platform::fs::MetadataExt;
        std::fs::metadata(f.file(&f.a)).unwrap().ino()
    };
    for other in [
        "DELETE FROM client_file".to_owned(),
        format!("UPDATE client_file SET mark='{number}:-'"),
    ] {
        let open = groups::open(&f.store, f.a.clone()).await.unwrap();
        sqlx::raw_sql(&other).execute(open.pool()).await.unwrap();
        drop(open);
        f.restart().await;
        let off = now(&f).await;
        assert!(!off.enabled && off.restored_at.is_some(), "{other}");
        switch_on(&f, off.revision).await;
    }

    // One that was off is told too: its removed keys are back. A group without one has nothing to say.
    {
        let open = groups::open(&f.store, f.a.clone()).await.unwrap();
        let seen = now(&f).await.revision;
        let done = open.repository().switch_connection(false, seen, 3).await;
        done.unwrap().unwrap();
    }
    f.restart().await;
    put_back(&f.file(&f.a));
    put_back(&f.file(&f.b));
    assert!(now(&f).await.restored_at.is_some());
    let other = groups::open(&f.store, f.b.clone()).await.unwrap();
    assert!(other
        .repository()
        .client_connection()
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn a_clients_file_never_gives_the_rights_of_an_app_account() {
    let f = Fixture::new().await;
    let user = f.person(&f.a, "person").await;
    let group = groups::open(&f.store, f.a.clone()).await.unwrap();
    let account = f.store.account_by_id(&user).await.unwrap().unwrap();
    for (field, value) in [
        ("role", serde_json::json!("administrator")),
        ("tier_id", serde_json::json!("administrator")),
        ("tier_id", serde_json::json!("plus")),
        ("paid", serde_json::json!({"tier":"plus"})),
        ("is_test_account", serde_json::json!(true)),
        ("role", serde_json::json!(1)),
        ("user_id", serde_json::json!("admin")),
        ("user_id", serde_json::json!("somebody-else")),
    ] {
        let mut forged = account.clone();
        forged[field] = value;
        sqlx::query("UPDATE user_accounts SET value=? WHERE user_id=?")
            .bind(group.seal(&forged).unwrap())
            .bind(&user)
            .execute(group.pool())
            .await
            .unwrap();
        assert!(f.store.account_by_id(&user).await.is_err(), "{field}");
    }
}

#[tokio::test]
async fn many_first_requests_open_a_group_once() {
    let mut f = Fixture::new().await;
    f.restart().await;
    let first = || groups::open(&f.store, f.a.clone());
    let all = tokio::join!(first(), first(), first(), first());
    let used = [all.0, all.1, all.2, all.3].map(Result::unwrap);
    // One set of connections: closing the first's closes everybody's.
    webagent_storage::pool::close_pool(used[0].pool()).await;
    assert!(used.iter().all(|group| group.pool().is_closed()));
}
