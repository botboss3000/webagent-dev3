use super::*;
use crate::agent_storage::AgentStorageStoreExt as _;
use webagent_access_host_storage::{
    AccessPolicyStore as _, AccessRepositoryStore as _, AccountsInit as _,
};

const AGENT: &str = "shared_default";

/// Tool `name` called in chat `sid` of agent `agent` as the person of `app`.
async fn call_on(app: &App, agent: &str, sid: &str, name: &str, args: Value) -> Result<Value> {
    let (rid, pending) = (crate::uuid(), crate::uuid());
    let mut run = json!({"id": rid, "session_id": sid, "agent_id": agent, "status": "running",
        "generation": "fixture", "loaded_abilities": ["account"],
        "pending": {"id": pending, "name": name, "state": "executing", "arguments": args,
            "human_approved": true}});
    app.save_override(&mut run).await?;
    let cancel = CancellationToken::new();
    execute(app, sid, &rid, "fixture", &pending, name, &args, cancel).await
}

async fn call(app: &App, sid: &str, name: &str, args: Value) -> Value {
    call_on(app, AGENT, sid, name, args).await.unwrap()
}

/// A registered person with the app's own agent, and the app as they see it.
async fn member(app: &App, name: &str) -> App {
    let hash = "a-fixture-hash-of-enough-length";
    let account = app.store.create_user_account(name, hash).await.unwrap();
    let user = account["user_id"].as_str().unwrap().to_owned();
    let active = crate::access::AccountStatus::Active;
    app.store
        .update_account_access(&user, 1, active, "free")
        .await
        .unwrap();
    let member = crate::access::Relationship::Member;
    app.store
        .set_agent_membership(&user, AGENT, member, 0)
        .await
        .unwrap();
    let mut theirs = app.clone();
    theirs.store = app.store.for_user(&user).await.unwrap();
    theirs
}

#[tokio::test]
async fn a_member_reads_and_changes_only_their_own_account() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    app.store.set_registration_policy("open").unwrap();
    let ann = member(&app, "ann").await;
    let ben = member(&app, "ben").await;
    let sid = crate::runtime_tests::conversation(&ann).await;

    let args = json!({"display_name": "Ann A", "time_zone": "Europe/Berlin"});
    let changed = call(&ann, &sid, "change_account", args).await;
    assert_eq!(changed["output"]["display_name"], "Ann A", "{changed}");
    assert_eq!(changed["output"]["time_zone"], "Europe/Berlin");
    assert_eq!(changed["output"]["username"], "ann");
    let other = Person::of(&ben)
        .await
        .unwrap()
        .details()
        .await
        .unwrap_or_default();
    assert_ne!(other["display_name"], "Ann A");

    // One bad value: the other is not saved either.
    let args = json!({"display_name": "Someone", "time_zone": "Mars/Base"});
    let refused = call(&ann, &sid, "change_account", args).await;
    assert_eq!(refused["no_effect"], true, "{refused}");
    let details = call(&ann, &sid, "read_account", json!({"about": "details"})).await;
    assert_eq!(details["output"]["display_name"], "Ann A");

    let plan = call(&ann, &sid, "read_account", json!({"about": "plan"})).await;
    assert_eq!(plan["output"]["plan"]["tier"], "free", "{plan}");
    let usage = call(
        &ann,
        &sid,
        "read_account",
        json!({"about": "usage", "days": 7}),
    )
    .await;
    assert_eq!(usage["output"]["tokens"], 0, "{usage}");
    assert_eq!(usage["output"]["days"], 7);
}

#[tokio::test]
async fn sign_ins_are_listed_and_ended_for_their_own_person_only() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    app.store.set_registration_policy("open").unwrap();
    let ann = member(&app, "ann").await;
    let ben = member(&app, "ben").await;
    let user = ann.store.current_user_id().to_owned();
    let accounts = ann.store.accounts_repository();
    let generation = accounts.account_state(&user).await.unwrap().unwrap()["generation"].clone();
    let now = crate::now();
    let record = json!({"id": "phone", "user_id": user, "generation": generation,
        "user_agent": "Phone", "created_at": now, "expires": now + 600});
    app.store
        .put_account_doc("auth:phone-key", &record)
        .await
        .unwrap();
    let sid = crate::runtime_tests::conversation(&ann).await;
    let theirs = crate::runtime_tests::conversation(&ben).await;

    let listed = call(&ann, &sid, "read_account", json!({"about": "sign_ins"})).await;
    assert_eq!(listed["output"]["sessions"][0]["id"], "phone", "{listed}");
    assert!(listed["output"]["sessions"][0].get("current").is_none());

    let end = json!({"kind": "sign_in", "id": "phone"});
    let refused = call(&ben, &theirs, "end_account_access", end.clone()).await;
    assert_eq!(refused["status"], "error", "{refused}");
    let ended = call(&ann, &sid, "end_account_access", end).await;
    assert_eq!(ended["output"]["ended"], true, "{ended}");
    let listed = call(&ann, &sid, "read_account", json!({"about": "sign_ins"})).await;
    assert_eq!(listed["output"]["sessions"], json!([]));
}

#[tokio::test]
async fn a_chat_of_somebody_else_is_never_named_or_changed() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    app.store.set_registration_policy("open").unwrap();
    let ann = member(&app, "ann").await;
    let ben = member(&app, "ben").await;
    let sid = crate::runtime_tests::conversation(&ann).await;
    let theirs = crate::runtime_tests::conversation(&ben).await;
    let here = call(&ann, &sid, "list_models", json!({})).await;
    assert_eq!(here["output"]["session"], json!(sid), "{here}");
    for (name, args) in [
        ("list_models", json!({"session": theirs})),
        (
            "change_model",
            json!({"session": theirs, "model": "default"}),
        ),
        ("list_models", json!({"agent": AGENT})),
        ("change_model", json!({"agent": AGENT, "model": "any"})),
    ] {
        let refused = call(&ann, &sid, name, args).await;
        assert_eq!(refused["status"], "error", "{name}: {refused}");
    }
}

/// `agent_access`: the app's own agent and the person's own agents; nobody else's, whatever their
/// level there is.
#[tokio::test]
async fn the_ability_works_only_on_the_apps_agent_and_the_persons_own() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    app.store.set_registration_policy("open").unwrap();
    let ann = member(&app, "ann").await;
    let ben = member(&app, "ben").await;
    let (owner, invited) = (ann.store.current_user_id(), ben.store.current_user_id());
    let Json(created) = crate::agents_api::create_agent(
        State(ann.clone()),
        Extension(json!({"_user_id": owner})),
        Json(crate::agents_api::NewAgent {
            client_request_id: "agent-of-ann".into(),
            name: "Ann's agent".into(),
            description: None,
        }),
    )
    .await
    .unwrap();
    let agent = created["id"].as_str().unwrap();
    // An invited person with the Operator level.
    let joined = crate::access::Relationship::Member;
    app.store
        .assign_agent_membership(owner, invited, agent, joined, true, 0)
        .await
        .unwrap();
    let may = |live: webagent_access::authority::LiveAccess| live.ability_role_allowed("account");
    assert!(may(app.store.live_access(owner, agent).await.unwrap()));
    assert!(!may(app.store.live_access(invited, agent).await.unwrap()));
    assert!(!may(app.store.live_access("admin", agent).await.unwrap()));
    for user in [owner, invited, "admin"] {
        assert!(
            may(app.store.live_access(user, AGENT).await.unwrap()),
            "{user}"
        );
    }
    // The build agents belong to the platform owner on record only.
    for agent in &webagent_agents::build_agents::ALL {
        app.store.ensure_build_agent(agent).await.unwrap();
        assert!(!may(app
            .store
            .live_access("admin", agent.id)
            .await
            .unwrap()));
    }
}

#[test]
fn usage_adds_up_the_days_asked_for() {
    let day = |tokens: u64| {
        json!({"models": {"m": {"usage_tokens": tokens, "cost_usd": 0.5},
        "small": {"usage_tokens": 1}}})
    };
    let report = json!({"days": [day(100), day(20), day(3)], "series_labels": {"m": "Model M"}});
    let rows = usage_rows(&report, 2, "models");
    assert_eq!(rows["tokens"], 25);
    assert_eq!(rows["cost_usd"], 1.0);
    assert_eq!(
        rows["rows"][0],
        json!({"id": "m", "name": "Model M", "tokens": 23, "cost_usd": 1.0})
    );
    assert_eq!(rows["rows"][1]["name"], "small");
}

/// The agents a person manages are listed with their short names, which the model tools take.
#[tokio::test]
async fn the_persons_agents_are_found_by_short_name_and_words() {
    let (_root, app) = crate::runtime_tests::fixture().await;
    app.store.set_registration_policy("open").unwrap();
    let ann = member(&app, "ann").await;
    let user = ann.store.current_user_id().to_owned();
    let sid = crate::runtime_tests::conversation(&ann).await;
    let own = crate::agents_api::ensure_test_agent(&app, &user)
        .await
        .unwrap();
    let list = |args: Value| call(&ann, &sid, "read_account", args);
    let all = list(json!({"about": "agents"})).await;
    let rows = all["output"]["agents"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "only the agents they manage: {all}");
    let short = rows[0]["short_name"].as_str().unwrap().to_owned();
    let person = Person::of(&ann).await.unwrap();
    for wanted in [short.as_str(), rows[0]["name"].as_str().unwrap(), &own] {
        assert_eq!(person.agent(wanted).await.unwrap_or_default(), own);
    }
    assert!(person.agent("nobody").await.is_err());
    let none = list(json!({"about": "agents", "find": "no-such-words"})).await;
    assert_eq!(none["output"]["agents"], json!([]));
}
