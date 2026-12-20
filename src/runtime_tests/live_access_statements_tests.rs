//! Statement reduction S2 item 2: one `live_access` reads each database with one statement.
use super::*;
use std::sync::atomic::Ordering;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_storage::statement_trace;

#[tokio::test]
async fn live_access_reads_each_database_with_one_statement() {
    let (_root, app) = fixture().await;
    // Warm: the first call may open pools or install policy files.
    assert!(app
        .store
        .live_access("admin", "shared_default")
        .await
        .unwrap()
        .admitted());
    let application = statement_trace::counter();
    let agent = statement_trace::counter();
    statement_trace::attach_pool(&app.store.app_pool, application)
        .await
        .unwrap();
    statement_trace::attach_pool(&app.store.agent_pool, agent)
        .await
        .unwrap();
    application.store(0, Ordering::Relaxed);
    agent.store(0, Ordering::Relaxed);
    let access = app
        .store
        .live_access("admin", "shared_default")
        .await
        .unwrap();
    assert!(access.admitted());
    // The account and the directory owner; the agent row and the membership.
    assert_eq!(application.load(Ordering::Relaxed), 1);
    assert_eq!(agent.load(Ordering::Relaxed), 1);
}
