//! Accounts for the tests of this crate and of its routes.
// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used, clippy::missing_panics_doc)]

use webagent_accounts::{AccessMutation, AccountStatus};
use webagent_accounts_host::AccountsStore;
use webagent_host_core::StoreCore;

/// A store with two ordinary active accounts.
pub struct Fixture {
    _root: tempfile::TempDir,
    pub store: StoreCore,
    pub ann: String,
    pub bob: String,
}

pub async fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let store = webagent_host_core::test_support::store_core(root.path(), "admin").await;
    store.accounts_repository().initialize().await.unwrap();
    let mut ids = Vec::new();
    for name in ["ann", "bob"] {
        let account = store
            .create_user_account(name, &"h".repeat(20))
            .await
            .unwrap();
        let id = account["user_id"].as_str().unwrap();
        activate(&store, id, "free").await;
        ids.push(id.to_owned());
    }
    let bob = ids.pop().unwrap();
    Fixture {
        _root: root,
        store,
        ann: ids.pop().unwrap(),
        bob,
    }
}

/// Makes an account active on the plan `tier`, as an administrator would.
pub async fn activate(store: &StoreCore, id: &str, tier: &str) {
    let accounts = store.accounts_repository();
    let account = accounts.account_state(id).await.unwrap().unwrap();
    let mut change = accounts.begin_immediate().await.unwrap();
    accounts
        .apply_access_in(
            &mut change,
            id,
            AccessMutation {
                expected_revision: account["access_revision"].as_u64().unwrap(),
                status: AccountStatus::Active,
                role: "user",
                tier_id: tier,
                tier_until: None,
                sources: None,
                profile_is_admin: false,
            },
        )
        .await
        .unwrap();
    change.commit().await.unwrap();
}
