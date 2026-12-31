//! Statement reduction S2 item 2: one `live_access` reads the application and the agent database
//! with one statement each, and the accounts with one after the agent's record. The look before it
//! is the last one of an earlier check (`webagent_access::account_looks`), here the warm one.
use super::*;
use std::sync::atomic::Ordering;
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore};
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
    // In a file of their own the accounts have their own connections: counted together, so a
    // read added in either file is noticed.
    if app.store.accounts_place.cipher.is_some() {
        statement_trace::attach_pool(&app.store.accounts_pool, application)
            .await
            .unwrap();
    }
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
    // The directory owner with billing's rows, and the accounts once (in either file); the
    // agent row and the membership.
    assert_eq!(application.load(Ordering::Relaxed), 2);
    assert_eq!(agent.load(Ordering::Relaxed), 1);

    // An ordinary owner's agent: opening it first asks whether it was stopped (never for the
    // default agent). Somebody else's access needs no more: both accounts come together. Billing that
    // charges adds one read, of the oldest call it has not confirmed, and only where a catalog
    // call could start: the owner's models are allowed.
    let owner = crate::plus_tier_moved_tests::member(&app, "statement-owner", "free").await;
    let visitor = crate::plus_tier_moved_tests::member(&app, "statement-visitor", "free").await;
    let theirs = crate::plus_tier_moved_tests::owned_agent(&app, &owner).await;
    for (billing, allowed, more) in [
        ("switched_on=0", true, 0),
        (
            "switched_on=1,first_connected_at=1,state='charging'",
            false,
            0,
        ),
        (
            "switched_on=1,first_connected_at=1,state='waiting'",
            true,
            0,
        ),
        (
            "switched_on=1,first_connected_at=1,state='charging'",
            true,
            1,
        ),
    ] {
        app.store
            .set_catalog_models(&owner, Some(allowed))
            .await
            .unwrap();
        sqlx::query(&format!("UPDATE billing_link SET {billing}"))
            .execute(&app.store.app_pool)
            .await
            .unwrap();
        for (user, statements) in [(&owner, 3), (&visitor, 3)] {
            let _warm = app.store.live_access(user, &theirs).await.unwrap();
            application.store(0, Ordering::Relaxed);
            let _access = app.store.live_access(user, &theirs).await.unwrap();
            assert_eq!(
                application.load(Ordering::Relaxed),
                statements + more,
                "{billing} {allowed} {user}"
            );
        }
    }
}
