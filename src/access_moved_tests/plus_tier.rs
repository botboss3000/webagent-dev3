//! Plus tier wiring: rank-inherited ability access for agent owners, Plus-only groups, tier
//! changes from another sign-in, and tier end dates driven by `account_due` rows.
use crate::access::capabilities::Exposure;
use crate::access::Permission;
#[allow(unused_imports)]
use crate::access_test_prelude::*;
use crate::model_selection::ModelSelectionStoreExt;
use crate::runtime_tests::fixture;
use crate::store::StoreRootExt;
#[allow(unused_imports)]
use crate::*;
use axum::body::Body;
use axum::http::Request;
use tower::ServiceExt;
use webagent_access::repository::{PaidResult, PaidSource};
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_access_host_storage::CapabilityStore;
#[allow(unused_imports)]
use webagent_app_access::phase3_api::*;
use webagent_notifications_host_storage::UserNotices;

/// A tier above Free (inserted just above it, as the Tiers page does), with every catalog
/// model and the Plus run limit.
pub(crate) async fn add_tier(app: &App, id: &str) {
    app.store
        .save_entitlement_tier(
            Tier {
                id: id.into(),
                revision: 0,
                model_policy: None,
                max_sessions: 100,
                max_active_runs: 25,
                daily_turns: None,
                owner_limits: Default::default(),
            },
            0,
        )
        .await
        .unwrap();
}

/// An active account on `tier`.
pub(crate) async fn member(app: &App, name: &str, tier: &str) -> String {
    let account = app
        .store
        .create_user_account(name, "fixture-long-password-hash")
        .await
        .unwrap();
    let id = account["user_id"].as_str().unwrap().to_owned();
    app.store
        .update_account_access(&id, 1, AccountStatus::Active, tier)
        .await
        .unwrap();
    id
}

/// An agent `owner` creates. Every capability level enables the Free `web_access` ability
/// and the Plus-only `github`, so tier checks apply to owners and members alike.
pub(crate) async fn owned_agent(app: &App, owner: &str) -> String {
    let Json(created) = crate::agents_api::create_agent(
        State(app.clone()),
        Extension(json!({"_user_id":owner})),
        Json(crate::agents_api::NewAgent {
            client_request_id: format!("{owner}-agent"),
            name: "Plus test agent".into(),
            description: None,
        }),
    )
    .await
    .unwrap();
    let agent = created["id"].as_str().unwrap().to_owned();
    let mut levels = app.store.capability_levels(&agent).await.unwrap();
    for id in ["operator", "member", "visitor"] {
        let mut level = levels.levels[id].clone();
        for ability in ["web_access", "github"] {
            level
                .ability_exposure
                .insert(ability.into(), Exposure::Loaded);
        }
        levels = app
            .store
            .save_capability_level(&agent, level, levels.revision)
            .await
            .unwrap();
    }
    agent
}

fn revision(account: &Value) -> u64 {
    account["access_revision"].as_u64().unwrap()
}

pub(crate) async fn account(app: &App, id: &str) -> Value {
    app.store.account_by_id(id).await.unwrap().unwrap()
}

/// A sign-in record for `user` at its current generation; returns the cookie value.
pub(crate) async fn sign_in_as(app: &App, user: &str) -> String {
    let token = crate::runtime_tests::new_cookie();
    let record = account(app, user).await;
    app.store
        .put_account_doc(
            &format!("auth:{}", crate::digest(&json!(token))),
            &json!({"id":crate::uuid(),"user_id":user,"csrf":"fixture-csrf",
                "generation":record["generation"],"expires":crate::now()+3600}),
        )
        .await
        .unwrap();
    token
}

/// One request with a sign-in cookie; returns the status and the JSON body.
pub(crate) async fn call(
    app: &App,
    method: &str,
    uri: &str,
    token: &str,
    body: Value,
) -> (StatusCode, Value) {
    let response = crate::router(app.clone())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("cookie", format!("v3_session={token}"))
                .header("x-csrf-token", "fixture-csrf")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// The administrator's tier change for `id` through `PUT /admin/access/accounts/{id}`.
pub(crate) async fn put_tier(
    app: &App,
    admin: &str,
    id: &str,
    tier: &str,
    until: Option<u64>,
) -> StatusCode {
    let current = account(app, id).await;
    call(
        app,
        "PUT",
        &format!("/api/v3/admin/access/accounts/{id}"),
        admin,
        json!({"expected_revision":revision(&current),"status":"active","tier_id":tier,
            "tier_until":until}),
    )
    .await
    .0
}

async fn epoch(app: &App, id: &str) -> i64 {
    app.store
        .accounts_repository()
        .auth_epoch(id)
        .await
        .unwrap()
        .unwrap()
}

async fn due_rows(app: &App, id: &str) -> Vec<u64> {
    webagent_engine::due::all(&app.store.app_pool)
        .await
        .unwrap()
        .into_iter()
        .filter(|(user, kind, _)| user == id && kind == TIER_END_DUE)
        .map(|(_, _, at)| at)
        .collect()
}

#[tokio::test]
async fn a_plus_owner_gets_free_and_plus_abilities_and_a_downgrade_pauses_them_only() {
    let (_root, app) = fixture().await;
    add_tier(&app, "plus").await;
    let owner = member(&app, "plus-owner", "plus").await;
    let agent = owned_agent(&app, &owner).await;
    let sid = crate::uuid();
    let owner_store = app.store.for_user(&owner).await.unwrap();
    owner_store
        .put(
            &crate::key("session", &sid),
            &json!({"id":sid,"agent_id":agent}),
        )
        .await
        .unwrap();

    // Allowed: a Plus owner has the Free ability, inherited, and the Plus-only one.
    let live = app.store.live_access(&owner, &agent).await.unwrap();
    assert_eq!(live.owner_tiers, ["plus", "free", "anonymous"]);
    assert_ne!(live.ability_permission("web_access"), Permission::Off);
    assert_ne!(live.ability_permission("github"), Permission::Off);
    assert_eq!(live.tier.max_active_runs, 25);
    // Refused: Plus never reaches an Administrator ability, nor an administrator route.
    assert_eq!(live.ability_permission("codebase_admin"), Permission::Off);
    assert!(!live.ability_offered("codebase_admin"));
    let plus_sign_in = sign_in_as(&app, &owner).await;
    for uri in ["/api/v3/admin/access/accounts", "/api/v3/status"] {
        assert_eq!(
            call(&app, "GET", uri, &plus_sign_in, Value::Null).await.0,
            StatusCode::FORBIDDEN,
            "{uri}"
        );
    }

    // Downgrade to Free: the Plus-only ability stops, the Free one stays.
    let admin = sign_in_as(&app, "admin").await;
    assert_eq!(
        put_tier(&app, &admin, &owner, "free", None).await,
        StatusCode::OK
    );
    let live = app.store.live_access(&owner, &agent).await.unwrap();
    assert_ne!(live.ability_permission("web_access"), Permission::Off);
    assert_eq!(live.ability_permission("github"), Permission::Off);
    // Paused, not removed: hidden from the agent, every setting and record kept.
    assert!(!live.ability_offered("github"));
    let levels = app.store.capability_levels(&agent).await.unwrap();
    assert_eq!(
        levels.levels["operator"].ability_exposure.get("github"),
        Some(&Exposure::Loaded)
    );
    assert!(owner_store
        .get(&crate::key("session", &sid))
        .await
        .unwrap()
        .is_some());
    // An upgrade brings it back with the same settings.
    assert_eq!(
        put_tier(&app, &admin, &owner, "plus", None).await,
        StatusCode::OK
    );
    let live = app.store.live_access(&owner, &agent).await.unwrap();
    assert_ne!(live.ability_permission("github"), Permission::Off);
}

#[tokio::test]
async fn an_unknown_owner_tier_gets_only_the_lowest_tier_and_never_plus() {
    let (_root, app) = fixture().await;
    add_tier(&app, "plus").await;
    add_tier(&app, "gold").await;
    let owner = member(&app, "gold-owner", "gold").await;
    let agent = owned_agent(&app, &owner).await;
    let caller = member(&app, "gold-caller", "plus").await;
    app.store
        .set_agent_membership(&caller, &agent, crate::access::Relationship::Member, 0)
        .await
        .unwrap();
    // A tier added later sits just above Free: it inherits Free's abilities, not Plus's.
    let live = app.store.live_access(&caller, &agent).await.unwrap();
    assert_eq!(live.owner_tiers, ["gold", "free", "anonymous"]);
    assert_ne!(live.ability_permission("web_access"), Permission::Off);
    assert_eq!(live.ability_permission("github"), Permission::Off);
    // The owner's tier leaves the policy: it is unknown from the next check on.
    let mut policy = app.store.read_access_policy().unwrap();
    policy["tiers"].as_object_mut().unwrap().remove("gold");
    policy["tier_order"] = json!(["administrator", "plus", "free", "anonymous"]);
    policy["revision"] = json!(policy["revision"].as_u64().unwrap() + 1);
    app.store.write_access_policy(&policy).unwrap();
    let live = app.store.live_access(&caller, &agent).await.unwrap();
    assert_eq!(live.owner_tiers, ["anonymous"]);
    for ability in ["web_access", "github", "codebase_admin"] {
        assert_eq!(
            live.ability_permission(ability),
            Permission::Off,
            "{ability}"
        );
    }
    // The owner on that tier is refused outright.
    assert!(app.store.live_access(&owner, &agent).await.is_err());
}

#[tokio::test]
async fn a_tier_change_from_another_sign_in_applies_on_the_next_request() {
    let (_root, app) = fixture().await;
    add_tier(&app, "plus").await;
    let user = member(&app, "second-sign-in", "free").await;
    let first = sign_in_as(&app, &user).await;
    let (status, me) = call(&app, "GET", "/api/v3/auth/me", &first, Value::Null).await;
    assert_eq!(
        (status, me["tier_id"].clone()),
        (StatusCode::OK, json!("free"))
    );
    let admin = sign_in_as(&app, "admin").await;
    let before = epoch(&app, &user).await;
    assert_eq!(
        put_tier(&app, &admin, &user, "plus", None).await,
        StatusCode::OK
    );
    assert!(epoch(&app, &user).await > before);
    let (status, me) = call(&app, "GET", "/api/v3/auth/me", &first, Value::Null).await;
    assert_eq!(
        (status, me["tier_id"].clone()),
        (StatusCode::OK, json!("plus"))
    );
    // Refused: the member cannot set its own tier.
    assert_eq!(
        put_tier(&app, &first, &user, "administrator", None).await,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn a_tier_end_date_returns_the_account_to_free_through_its_due_row() {
    let (_root, app) = fixture().await;
    add_tier(&app, "plus").await;
    let user = member(&app, "granted", "free").await;
    let admin = sign_in_as(&app, "admin").await;
    let now = crate::now();
    // Refused: an end in the past, and an end on a tier that cannot end.
    for (tier, until) in [
        ("plus", now - 1),
        ("free", now + 600),
        ("administrator", now + 600),
    ] {
        assert_eq!(
            put_tier(&app, &admin, &user, tier, Some(until)).await,
            StatusCode::BAD_REQUEST,
            "{tier}"
        );
    }
    assert!(due_rows(&app, &user).await.is_empty());
    // Allowed: Plus until a time, stored in the record and in one due row.
    let until = now + 600;
    assert_eq!(
        put_tier(&app, &admin, &user, "plus", Some(until)).await,
        StatusCode::OK
    );
    assert_eq!(account(&app, &user).await["tier_until"], json!(until));
    assert_eq!(due_rows(&app, &user).await, [until]);
    for mark in [
        "INSERT INTO billing_catalog_access VALUES(?,0,'used_up',1)",
        "INSERT INTO billing_purchases_blocked(user_id) VALUES(?)",
    ] {
        sqlx::query(mark)
            .bind(&user)
            .execute(&app.store.app_pool)
            .await
            .unwrap();
    }
    let (_, list) = call(
        &app,
        "GET",
        "/api/v3/admin/access/accounts",
        &admin,
        Value::Null,
    )
    .await;
    let listed = list["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["user_id"] == user.as_str())
        .unwrap()
        .clone();
    assert_eq!(listed["tier_until"], json!(until));
    // What billing says about the accounts, beside them.
    assert_eq!(
        list["billing"],
        json!({"catalog_access":{user.as_str():{"allowed":false,"reason":"used_up"}},
            "purchases_blocked":[user]})
    );
    // Before the end nothing changes; a due row ahead of the record only reschedules.
    assert_eq!(end_due_tiers(&app, until - 1).await.unwrap(), 0);
    webagent_engine::due::set(&app.store.app_pool, &user, TIER_END_DUE, Some(now))
        .await
        .unwrap();
    assert_eq!(end_due_tiers(&app, now + 1).await.unwrap(), 0);
    assert_eq!(due_rows(&app, &user).await, [until]);
    assert_eq!(account(&app, &user).await["tier_id"], "plus");
    // At the end: Free, through the account writer, and the row is gone.
    let before = epoch(&app, &user).await;
    assert_eq!(end_due_tiers(&app, until).await.unwrap(), 1);
    let ended = account(&app, &user).await;
    assert_eq!(ended["tier_id"], "free");
    assert!(ended.get("tier_until").is_none());
    assert!(epoch(&app, &user).await > before);
    assert!(due_rows(&app, &user).await.is_empty());
    // An end date removed before it passes leaves the tier as it is.
    assert_eq!(
        put_tier(&app, &admin, &user, "plus", Some(now + 900)).await,
        StatusCode::OK
    );
    assert_eq!(
        put_tier(&app, &admin, &user, "plus", None).await,
        StatusCode::OK
    );
    assert!(due_rows(&app, &user).await.is_empty());
    webagent_engine::due::set(&app.store.app_pool, &user, TIER_END_DUE, Some(now))
        .await
        .unwrap();
    assert_eq!(end_due_tiers(&app, now + 1000).await.unwrap(), 0);
    assert_eq!(account(&app, &user).await["tier_id"], "plus");
    assert!(due_rows(&app, &user).await.is_empty());
}

#[tokio::test]
async fn an_agent_browser_of_a_plus_account_stays_read_only() {
    let (_root, app) = fixture().await;
    add_tier(&app, "plus").await;
    let user = member(&app, "plus-browser", "plus").await;
    let generation = account(&app, &user).await["generation"]
        .as_str()
        .unwrap()
        .to_owned();
    let issued = app
        .store
        .accounts_repository()
        .issue_trusted_browser_session(
            &user,
            &generation,
            crate::now(),
            "Browser Control signed-in browser",
            600,
            webagent_accounts::AgentBrowserBinding {
                agent_id: "shared_default",
                allowed_session_ids: &[],
            },
        )
        .await
        .unwrap();
    let browser = |method: &'static str, uri: &'static str| {
        let app = app.clone();
        let (token, csrf) = (issued.token.clone(), issued.csrf.clone());
        async move {
            crate::router(app)
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(uri)
                        .header("cookie", format!("v3_session={token}"))
                        .header("x-csrf-token", csrf)
                        .header("content-type", "application/json")
                        .body(Body::from("{}"))
                        .unwrap(),
                )
                .await
                .unwrap()
                .status()
        }
    };
    assert_eq!(browser("GET", "/api/v3/auth/me").await, StatusCode::OK);
    assert_eq!(
        browser("POST", "/api/v3/sessions").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        browser("GET", "/api/v3/admin/access/accounts").await,
        StatusCode::FORBIDDEN
    );
    // Its own agent's models stay unchangeable from the agent browser.
    let agent = owned_agent(&app, &user).await;
    let uri: &'static str =
        Box::leak(format!("/api/v3/models/catalog?agent_id={agent}").into_boxed_str());
    assert_eq!(browser("PUT", uri).await, StatusCode::FORBIDDEN);
}

/// The agent's Models page as `token` sees it.
async fn models_page(app: &App, token: &str, agent: &str) -> (StatusCode, Value) {
    call(
        app,
        "GET",
        &format!("/api/v3/models/catalog?agent_id={agent}"),
        token,
        Value::Null,
    )
    .await
}

/// Save `page`'s catalog with `entry` as the agent's only (Standard) model.
async fn choose_model(
    app: &App,
    token: &str,
    agent: &str,
    owner: &str,
    page: &Value,
    entry: &str,
) -> StatusCode {
    let mut catalog = page["catalog"].clone();
    catalog["agent_models"][agent] = json!({"agent_id":agent,"owner_id":owner,"revision":1,
        "entry_ids":[entry],"roles":{"standard":{"entry_id":entry}}});
    call(
        app,
        "PUT",
        &format!("/api/v3/models/catalog?agent_id={agent}"),
        token,
        catalog,
    )
    .await
    .0
}

#[tokio::test]
async fn every_tier_runs_every_catalog_model_on_its_agents_for_every_caller() {
    let (_root, app) = fixture().await;
    crate::runtime_tests::selection_fixture(&app).await;
    add_tier(&app, "plus").await;
    let plus_owner = member(&app, "plus-owner", "plus").await;
    let free_owner = member(&app, "free-owner", "free").await;
    let plus_agent = owned_agent(&app, &plus_owner).await;
    let free_agent = owned_agent(&app, &free_owner).await;
    let free_caller = member(&app, "free-caller", "free").await;
    let plus_caller = member(&app, "plus-caller", "plus").await;
    for (caller, agent) in [(&free_caller, &plus_agent), (&plus_caller, &free_agent)] {
        app.store
            .set_agent_membership(caller, agent, crate::access::Relationship::Member, 0)
            .await
            .unwrap();
    }
    // A Free caller on a Plus owner's agent runs every catalog model: the owner pays.
    let live = app
        .store
        .live_access(&free_caller, &plus_agent)
        .await
        .unwrap();
    assert!(live.model_allowed("model-two", "admin"));
    // A Plus caller on a Free owner's agent also gets every catalog model: tiers list none ...
    let live = app
        .store
        .live_access(&plus_caller, &free_agent)
        .await
        .unwrap();
    assert!(live.model_allowed("model-one", "admin"));
    assert!(live.model_allowed("model-two", "admin"));
    // ... and any model the owner connected itself. Another account's models are refused
    // where an agent's models are chosen (see the next test), not by tier.
    assert!(live.model_allowed("any-own-model", &free_owner));

    // A downgrade from the administrator's sign-in moves the owner's epoch but keeps every
    // catalog model; an upgrade keeps them too.
    let admin = sign_in_as(&app, "admin").await;
    let before = epoch(&app, &plus_owner).await;
    assert_eq!(
        put_tier(&app, &admin, &plus_owner, "free", None).await,
        StatusCode::OK
    );
    assert!(epoch(&app, &plus_owner).await > before);
    let live = app
        .store
        .live_access(&free_caller, &plus_agent)
        .await
        .unwrap();
    assert!(live.model_allowed("model-two", "admin"));
    assert!(live.model_allowed("model-one", "admin"));
    assert_eq!(
        put_tier(&app, &admin, &plus_owner, "plus", None).await,
        StatusCode::OK
    );
    let live = app
        .store
        .live_access(&free_caller, &plus_agent)
        .await
        .unwrap();
    assert!(live.model_allowed("model-two", "admin"));
}

/// An agent's models are its owner's own or the Model Catalog's (owner decision 2026-12-04):
/// another account's models, even an administrator's, are neither offered nor accepted.
#[tokio::test]
async fn an_owner_cannot_choose_another_accounts_models_and_nobody_else_can_edit() {
    let (_root, app) = fixture().await;
    crate::runtime_tests::selection_fixture(&app).await;
    add_tier(&app, "plus").await;
    let plus_owner = member(&app, "plus-owner", "plus").await;
    let free_owner = member(&app, "free-owner", "free").await;
    let plus_agent = owned_agent(&app, &plus_owner).await;
    let visitor = member(&app, "agent-member", "plus").await;
    app.store
        .set_agent_membership(
            &visitor,
            &plus_agent,
            crate::access::Relationship::Member,
            0,
        )
        .await
        .unwrap();
    let plus_token = sign_in_as(&app, &plus_owner).await;
    let free_token = sign_in_as(&app, &free_owner).await;
    let member_token = sign_in_as(&app, &visitor).await;
    let before = app.store.model_catalog_of("admin").await.unwrap();

    // The owner's page offers none of the administrator's models; choosing one is refused.
    let (status, page) = models_page(&app, &plus_token, &plus_agent).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page["available_entries"].as_array().unwrap().is_empty());
    assert_ne!(
        choose_model(&app, &plus_token, &plus_agent, &plus_owner, &page, "two").await,
        StatusCode::OK
    );
    assert_eq!(app.store.model_catalog_of("admin").await.unwrap(), before);
    assert!(app
        .store
        .agent_model_catalog(&plus_agent)
        .await
        .unwrap()
        .agent_models
        .is_empty());

    // Refused: a member of the agent, and an owner on another owner's agent.
    assert_eq!(
        models_page(&app, &member_token, &plus_agent).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        choose_model(&app, &member_token, &plus_agent, &plus_owner, &page, "two").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        models_page(&app, &free_token, &plus_agent).await.0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn a_lower_tier_lets_runs_finish_and_disabling_the_account_stops_them() {
    let (_root, app) = fixture().await;
    add_tier(&app, "plus").await;
    let owner = member(&app, "plus-runner", "plus").await;
    let agent = owned_agent(&app, &owner).await;
    let owner_store = app.store.for_user(&owner).await.unwrap();
    let sid = crate::uuid();
    owner_store
        .put(
            &crate::key("session", &sid),
            &json!({"id":sid,"agent_id":agent}),
        )
        .await
        .unwrap();
    let rid = crate::uuid();
    let mut run = json!({"id":rid,"session_id":sid,"agent_id":agent,"status":"queued",
        "requester_user_id":owner,"run_revision":0,"lease_epoch":0,"generation":"fixture",
        "input":[]});
    owner_store
        .save_run(&mut run, "run_status", &json!({}))
        .await
        .unwrap();
    let status = |store: crate::Store, rid: String| async move {
        store.get(&format!("run:{rid}")).await.unwrap().unwrap()["status"].clone()
    };
    let admin = sign_in_as(&app, "admin").await;
    // Plus to Free: the queued run keeps going.
    assert_eq!(
        put_tier(&app, &admin, &owner, "free", None).await,
        StatusCode::OK
    );
    assert_eq!(status(owner_store.clone(), rid.clone()).await, "queued");
    // Disabled: stopped now.
    let current = account(&app, &owner).await;
    assert_eq!(
        call(
            &app,
            "PUT",
            &format!("/api/v3/admin/access/accounts/{owner}"),
            &admin,
            json!({"expected_revision":revision(&current),"status":"disabled","tier_id":"free"}),
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(status(owner_store, rid).await, "stopped");
}

#[tokio::test]
async fn auto_plus_follows_the_owners_plan_for_owners_and_added_members_only() {
    let (_root, app) = fixture().await;
    add_tier(&app, "plus").await;
    let owner = member(&app, "ap-owner", "plus").await;
    let agent = owned_agent(&app, &owner).await;
    let added = member(&app, "ap-added", "free").await;
    app.store
        .set_agent_membership(&added, &agent, crate::access::Relationship::Member, 0)
        .await
        .unwrap();
    let signed_in = member(&app, "ap-signed-in", "free").await;
    // Not in the owner's plan yet: nobody has it.
    let live = app.store.live_access(&owner, &agent).await.unwrap();
    assert_eq!(live.membership_origin.as_deref(), Some("owner"));
    assert!(!live.owner_auto_plus() && !live.auto_plus_eligible());
    // The plan key, read from the owner's tier at every use.
    let mut policy = app.store.read_access_policy().unwrap();
    policy["tiers"]["plus"]["owner_limits"]["auto_plus"] = json!(true);
    policy["revision"] = json!(policy["revision"].as_u64().unwrap() + 1);
    app.store.write_access_policy(&policy).unwrap();
    let live = app.store.live_access(&owner, &agent).await.unwrap();
    assert!(live.auto_plus_eligible());
    // A member the owner added gets it on the owner's plan, whatever their own tier.
    let live = app.store.live_access(&added, &agent).await.unwrap();
    assert_eq!(live.membership_origin.as_deref(), Some("explicit"));
    assert!(live.auto_plus_eligible());
    // A member only because every signed-in account may chat with the agent does not.
    let live = app.store.live_access(&signed_in, &agent).await.unwrap();
    assert_eq!(live.membership_origin.as_deref(), Some("app_login"));
    assert!(live.owner_auto_plus() && !live.auto_plus_eligible());
    // A Free owner's agent never has it.
    let free_owner = member(&app, "ap-free-owner", "free").await;
    let free_agent = owned_agent(&app, &free_owner).await;
    let live = app
        .store
        .live_access(&free_owner, &free_agent)
        .await
        .unwrap();
    assert!(!live.owner_auto_plus() && !live.auto_plus_eligible());
}

/// A paid grant and the administrator's own choice hold an account together: the higher one in
/// force counts, each ends on its own, and only the grant that is named can be ended.
#[tokio::test]
async fn a_paid_grant_and_the_administrators_choice_hold_an_account_together() {
    let (_root, app) = fixture().await;
    add_tier(&app, "plus").await;
    let payer = member(&app, "payer", "free").await;
    let until = crate::now() + 30 * 86_400;
    let before = epoch(&app, &payer).await;
    let now = crate::now();
    let grant = |tier: &str, until, reference: &str| PaidSource {
        tier: tier.into(),
        until,
        reference: reference.into(),
    };
    for (tier, end, refusal) in [
        ("administrator", until, PaidResult::TierNotGrantable),
        ("free", until, PaidResult::TierNotGrantable),
        ("gold", until, PaidResult::TierNotGrantable),
        ("plus", 1, PaidResult::BadUntil),
    ] {
        let refused = app
            .store
            .apply_paid_grant(&payer, &grant(tier, end, "grant:refused"), now)
            .await
            .unwrap();
        assert_eq!((refused.result, refused.paid), (refusal, None), "{tier}");
    }
    assert!(app
        .store
        .apply_paid_grant("nobody", &grant("plus", until, "grant:refused"), now)
        .await
        .is_err());
    assert_eq!(epoch(&app, &payer).await, before);

    let first = grant("plus", until, "grant:1");
    let given = app
        .store
        .apply_paid_grant(&payer, &first, now)
        .await
        .unwrap();
    assert_eq!(
        (given.result, given.tier.as_str()),
        (PaidResult::Applied, "plus")
    );
    let granted = epoch(&app, &payer).await;
    assert!(granted > before);
    // The same grant again changes nothing, not even the account's version.
    let again = app
        .store
        .apply_paid_grant(&payer, &first, now)
        .await
        .unwrap();
    assert_eq!(
        (again.result, again.paid),
        (PaidResult::Unchanged, Some(first.clone()))
    );
    let other = app
        .store
        .apply_paid_grant(&payer, &grant("plus", until - 1, "grant:1"), now)
        .await
        .unwrap();
    assert_eq!(other.result, PaidResult::ReferenceConflict);
    assert_eq!(epoch(&app, &payer).await, granted);

    // The administrator chooses Free: the paid grant still holds Plus. Then he grants Plus with
    // an end, and the end of the paid grant leaves that.
    let known = revision(&account(&app, &payer).await);
    app.store
        .update_account_tier(&payer, known, AccountStatus::Active, "free", None)
        .await
        .unwrap();
    assert_eq!(account(&app, &payer).await["tier_id"], "plus");
    let admin_end = crate::now() + 86_400;
    let known = revision(&account(&app, &payer).await);
    app.store
        .update_account_tier(
            &payer,
            known,
            AccountStatus::Active,
            "plus",
            Some(admin_end),
        )
        .await
        .unwrap();
    for (reference, result, left) in [
        ("grant:other", PaidResult::Unchanged, Some(first)),
        ("grant:1", PaidResult::Applied, None),
    ] {
        let ended = app
            .store
            .end_paid_grant(&payer, reference, crate::now())
            .await
            .unwrap();
        assert_eq!((ended.result, ended.tier.as_str()), (result, "plus"));
        assert_eq!(ended.paid, left);
    }
    assert!(app
        .store
        .end_passed_grants(&payer, admin_end + 1)
        .await
        .unwrap()
        .is_some());
    assert_eq!(account(&app, &payer).await["tier_id"], "free");
}

/// The administrator's switch for an owner's catalog models, read from the access a run already
/// builds: it stops new catalog calls on the owner's agents and takes no right away.
#[tokio::test]
async fn the_administrators_catalog_switch_stops_only_new_catalog_calls() {
    let (_root, app) = fixture().await;
    add_tier(&app, "plus").await;
    let owner = member(&app, "switched", "plus").await;
    let agent = owned_agent(&app, &owner).await;
    let live = app.store.live_access(&owner, &agent).await.unwrap();
    assert!(live.owner_catalog.allowed && live.owner_tier_allows_model("deepseek-flash", "admin"));
    let rights = live.revision.clone();
    let context = live.context_fingerprint();
    app.store
        .set_catalog_models(&owner, Some(false))
        .await
        .unwrap();
    let live = app.store.live_access(&owner, &agent).await.unwrap();
    assert_eq!(live.revision, rights);
    // The switch shapes no context, so skill results on their way are kept.
    assert_eq!(live.context_fingerprint(), context);
    assert!(!live.owner_catalog.allowed && !live.owner_catalog.included);
    assert!(!live.owner_tier_allows_model("deepseek-flash", "admin"));
    assert!(live.owner_tier_allows_model("my-own-model", &owner));
    app.store
        .set_catalog_models(&owner, Some(true))
        .await
        .unwrap();
    let live = app.store.live_access(&owner, &agent).await.unwrap();
    assert!(live.owner_tier_allows_model("deepseek-flash", "admin"));
    // Never on an administrator.
    assert!(app
        .store
        .set_catalog_models("admin", Some(false))
        .await
        .is_err());
}

/// Without a connection the Plan panel's routes say so, whatever the settings file holds, and
/// answer only people.
#[cfg(all(unix, feature = "server-bins"))]
#[tokio::test]
async fn the_billing_routes_say_that_billing_is_not_set_up() {
    let (_root, app) = fixture().await;
    let person = member(&app, "reader", "free").await;
    let token = sign_in_as(&app, &person).await;
    let (status, body) = call(&app, "GET", "/api/v3/billing", &token, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        json!({"configured":false,"connected":false,"test_mode":false,"offers":[],"summary":null})
    );
    for (method, path) in [("POST", "/billing/link"), ("GET", "/billing/rates")] {
        let buy = json!({"offer":"plus_month"});
        let (status, body) = call(&app, method, &format!("/api/v3{path}"), &token, buy).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["error"], "unavailable");
    }
}

#[tokio::test]
async fn a_run_paused_at_a_daily_limit_resumes_through_its_due_row_and_alerts_become_notices() {
    let (_root, app) = fixture().await;
    let first = crate::runtime_tests::conversation(&app).await;
    let second = crate::runtime_tests::conversation(&app).await;
    let limited = crate::runtime_tests::queued(&app, &first).await;
    let other = crate::runtime_tests::queued(&app, &second).await;
    for (id, error) in [
        (&limited, "Daily usage limit reached: your account level allows 2 model turns a day. It resets at 00:00 UTC."),
        (&other, "This run reached its limit of 50 steps"),
    ] {
        let mut run = app.run(id).await.unwrap();
        run["status"] = json!("paused");
        run["error"] = json!(error);
        app.save_override(&mut run).await.unwrap();
    }
    let pool = &app.store.app_pool;
    let user = app.store.current_user_id().to_owned();
    let midnight = webagent_engine::usage_ledger::next_reset(crate::now());
    webagent_engine::due::set(
        pool,
        &user,
        webagent_engine::due::LIMIT_RESUME,
        Some(midnight),
    )
    .await
    .unwrap();
    // Before the day turns nothing is visited.
    assert_eq!(
        crate::access_jobs::resume_limited_runs(&app, midnight - 1)
            .await
            .unwrap(),
        0
    );
    assert_eq!(app.run(&limited).await.unwrap()["status"], "paused");
    // At the next day: only the run paused by the daily limit resumes; the row is gone.
    assert_eq!(
        crate::access_jobs::resume_limited_runs(&app, midnight)
            .await
            .unwrap(),
        1
    );
    assert_ne!(app.run(&limited).await.unwrap()["status"], "paused");
    assert_eq!(app.run(&other).await.unwrap()["status"], "paused");
    assert!(
        webagent_engine::due::passed(pool, webagent_engine::due::LIMIT_RESUME, u64::MAX / 2)
            .await
            .unwrap()
            .is_empty()
    );

    // Owner alerts become one notice each for the owner, then nothing more.
    let owner = member(&app, "alerted-owner", "free").await;
    let day = webagent_engine::usage_ledger::day(crate::now());
    for level in [80, 100] {
        webagent_engine::usage_ledger::raise_owner_alert(
            pool,
            &owner,
            webagent_engine::usage_ledger::ALERT_COMPUTE,
            day,
            level,
            900,
        )
        .await
        .unwrap();
    }
    assert_eq!(
        crate::phase3_api::deliver_owner_alerts(&app, crate::now())
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        crate::phase3_api::deliver_owner_alerts(&app, crate::now())
            .await
            .unwrap(),
        0
    );
    let notices = app
        .store
        .for_user(&owner)
        .await
        .unwrap()
        .notices()
        .await
        .unwrap();
    let texts: Vec<&str> = notices["notices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|notice| notice["message"].as_str().unwrap())
        .collect();
    assert_eq!(texts.len(), 2);
    assert!(texts
        .iter()
        .any(|text| text.contains("all of your plan's 15 minutes")));
}
