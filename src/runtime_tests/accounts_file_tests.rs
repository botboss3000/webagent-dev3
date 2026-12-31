//! The app with its accounts in a file of their own, as they will be stored later: a statement on
//! the wrong connection finds no table here, while the other fixtures keep everything in app.db.
use super::*;
use crate::plus_tier_moved_tests::member;
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore};

/// Moves the fixture's accounts to `accounts.db`; app.db loses them and the other file loses the
/// application's own records.
async fn separate_accounts(app: &mut App) {
    // Once a start moves the accounts, the fixture's have their real file already.
    if app.store.accounts_place.cipher.is_some() {
        return;
    }
    let path = app.store.root.join("accounts-fixture.db");
    sqlx::query("VACUUM INTO ?")
        .bind(path.to_str().unwrap())
        .execute(&app.store.app_pool)
        .await
        .unwrap();
    let accounts = webagent_storage::pool::open_pool(&path, true, false)
        .await
        .unwrap();
    for table in [
        "user_profiles",
        "account_instance",
        "account_tokens",
        "account_factors",
        "account_passkeys",
        "auth_ceremonies",
        "password_reset_requests",
        "mail_stage",
        "guest_details",
        "account_tiers",
        "tier_changes",
        "tier_change_counter",
        "user_accounts",
    ] {
        sqlx::query(&format!("DROP TABLE IF EXISTS {table}"))
            .execute(&app.store.app_pool)
            .await
            .unwrap();
    }
    sqlx::query("DELETE FROM docs WHERE key='admin' OR key GLOB 'auth:*'")
        .execute(&app.store.app_pool)
        .await
        .unwrap();
    for table in ["agent_memberships", "agent_directory", "billing_link"] {
        sqlx::query(&format!("DROP TABLE IF EXISTS {table}"))
            .execute(&accounts)
            .await
            .unwrap();
    }
    app.store.accounts_pool = accounts;
}

/// Takes the accounts out of reach, or brings them back.
async fn accounts_in_reach(app: &App, reachable: bool) {
    let (from, to) = if reachable {
        ("out_of_reach", "user_accounts")
    } else {
        ("user_accounts", "out_of_reach")
    };
    sqlx::query(&format!("ALTER TABLE {from} RENAME TO {to}"))
        .execute(&app.store.accounts_pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn accounts_in_a_file_of_their_own_serve_sign_in_access_and_chats() {
    let (_root, mut app) = fixture().await;
    separate_accounts(&mut app).await;
    let get = axum::http::Method::GET;
    let page = "/api/v3/auth/ui-config";
    let refused = ability_request(&app, get.clone(), page, None, None, None).await;
    assert_eq!(refused.0, StatusCode::UNAUTHORIZED);
    let cookie = ability_auth(&app).await;
    let answer = ability_request(&app, get, page, None, Some(&cookie), None).await;
    assert_eq!(answer.0, StatusCode::OK);

    // A new account, its level and its access, beside the administrator's.
    let person = member(&app, "own-file-member", "free").await;
    for user in ["admin", person.as_str()] {
        let access = app.store.live_access(user, "shared_default").await.unwrap();
        assert!(access.admitted(), "{user}");
        let authority = app
            .store
            .agent_authority(user, "shared_default")
            .await
            .unwrap();
        assert_eq!(authority["can_manage"], user == "admin");
    }
    let changes = app.store.access_audit(50).await.unwrap();
    assert!(changes
        .iter()
        .any(|change| change["kind"] == "account_created"));

    let Json(chat) = crate::create_session(
        State(app.clone()),
        Json(json!({"client_request_id":"own-file","title":"Own file"})),
    )
    .await
    .unwrap();
    let sid = chat["id"].as_str().unwrap();
    let engine = app.engine();
    let vector = || engine.revision_vector("admin", sid, "shared_default");
    let before = vector().await;
    let moved = before.moved(&vector().await);
    assert!(moved.is_empty(), "every part is readable: {moved:?}");
    // Every save of an account raises this number.
    sqlx::query("UPDATE user_accounts SET auth_epoch=auth_epoch+1 WHERE user_id='admin'")
        .execute(&app.store.accounts_pool)
        .await
        .unwrap();
    assert!(before.moved(&vector().await).contains(&"accounts"));
}

#[tokio::test]
async fn unreadable_accounts_refuse_a_titled_chat_and_keep_plan_notices() {
    let (_root, mut app) = fixture().await;
    separate_accounts(&mut app).await;
    let owner = member(&app, "own-file-owner", "free").await;
    let pool = app.store.app_pool.clone();
    webagent_engine::usage_ledger::raise_owner_alert(
        &pool,
        &owner,
        webagent_engine::usage_ledger::ALERT_COMPUTE,
        webagent_engine::usage_ledger::day(crate::now()),
        80,
        900,
    )
    .await
    .unwrap();
    accounts_in_reach(&app, false).await;
    // The title is read by the agent later: without an access check there is no chat.
    let refused = crate::create_session(
        State(app.clone()),
        Json(json!({"client_request_id":"no-accounts","title":"Not checked"})),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(refused.0, StatusCode::FORBIDDEN);
    // The notice waits for the next round instead of getting lost.
    let deliver = || crate::phase3_api::deliver_owner_alerts(&app, crate::now());
    assert_eq!(deliver().await.unwrap(), 0);
    accounts_in_reach(&app, true).await;
    assert_eq!(deliver().await.unwrap(), 1);
    assert_eq!(deliver().await.unwrap(), 0);
}
