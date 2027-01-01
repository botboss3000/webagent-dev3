//! Who has the Browser page.
#![allow(clippy::unwrap_used)]
use super::{available, ABILITY};
use webagent_access::{capabilities::Exposure, Permission};
use webagent_access_host_storage::{AccessPolicyStore, AccountsInit, CapabilityStore};
use webagent_accounts_host::AccountsStore;
use webagent_store_host::{store::StoreExt, Store};

const AGENT: &str = "shared_default";

#[tokio::test]
async fn only_people_with_browser_control_have_the_page() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    store
        .create_admin_account("admin", "fixture-hash", "generation")
        .await
        .unwrap();
    assert!(!available(&store, "admin", AGENT).await.unwrap());

    // The app installs these from the ability files; here every ability is for every plan.
    webagent_access::install_tier_access(|_, _, _| true, |_, _| true, |_| false);
    let levels = store.capability_levels(AGENT).await.unwrap();
    let mut level = levels.levels["operator"].clone();
    level
        .ability_exposure
        .insert(ABILITY.to_owned(), Exposure::Loaded);
    store
        .save_capability_level(AGENT, level, levels.revision)
        .await
        .unwrap();
    assert!(available(&store, "admin", AGENT).await.unwrap());
    assert!(!available(&store, "nobody", AGENT).await.unwrap_or(false));
    assert!(!available(&store, "admin", "no-agent")
        .await
        .unwrap_or(false));
    let guest = store.create_guest_account().await.unwrap();
    let guest = guest["user_id"].as_str().unwrap();
    // A visitor without a listed site; with one: src/runtime_tests/browser_visitors_tests.rs.
    assert!(!available(&store, guest, AGENT).await.unwrap_or(false));

    // Switched off for the agent: gone at the next request, for administrators too.
    let grants = store.agent_ability_permissions(AGENT).await.unwrap();
    let revision = grants["revision"].as_u64().unwrap();
    let off = [(ABILITY.to_owned(), Permission::Off)].into();
    store
        .set_agent_ability_permissions(AGENT, revision, off)
        .await
        .unwrap();
    assert!(!available(&store, "admin", AGENT).await.unwrap());
}
