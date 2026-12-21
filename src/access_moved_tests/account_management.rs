//! Tests of `webagent_app_access::account_management` that need the whole app (root split AA1 kept them in the root).
#[allow(unused_imports)]
use crate::access_test_prelude::*;
#[allow(unused_imports)]
use crate::*;
#[allow(unused_imports)]
use webagent_app_access::account_management::*;
#[cfg(test)]
mod accounts_host_tests {
    use super::*;

    #[tokio::test]
    async fn the_accounts_host_is_the_same_app() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let view = AccountsHost::of(&app);
        assert!(std::ptr::eq(&view.0, &app));
        assert!(std::ptr::eq(&**view, &app));
        // One real call through the Host trait reads the same store.
        let policy = webagent_accounts::api::Host::registration_policy(view).unwrap();
        assert_eq!(policy, app.store.read_access_policy().unwrap());
    }
}
