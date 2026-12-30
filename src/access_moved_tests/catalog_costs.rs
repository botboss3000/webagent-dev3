//! What a catalog model costs is read by administrators only: every route that carries a cost, asked
//! by an agent's owner and by an administrator, over a chat that used a catalog model and an own one.
use crate::access_test_prelude::*;
use crate::plus_tier_moved_tests::{add_tier, call, member, owned_agent, sign_in_as};
use crate::runtime_tests::fixture;
use crate::store::StoreRootExt;
#[allow(unused_imports)]
use crate::*;
use webagent_engine::usage_ledger as ledger;

/// The own part of [`chat_with_costs`] in dollars; the whole is 1.237654.
const OWN: f64 = 0.25;
/// The digits of the catalog part and of the whole, in dollars and in millionths.
const SECRET: [&str; 2] = ["987654", "237654"];

/// The message `run` answered: the lists of chats leave out those without one.
async fn ask(app: &App, run: &Value) {
    sqlx::query(
        "INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,?,?,'user',?,?)",
    )
    .bind(crate::uuid())
    .bind(run["session_id"].as_str())
    .bind(run["id"].as_str())
    .bind(app.store.seal(&json!("What does it cost?")).unwrap())
    .bind(crate::now() as i64)
    .execute(&app.store.pool)
    .await
    .unwrap();
}

/// One chat of `user` on `agent` with a finished run: a reply by a catalog model, its summary by
/// an own one.
async fn chat_with_costs(app: &App, user: &str, agent: &str, token: &str) -> String {
    let body = json!({"client_request_id":crate::uuid(),"agent_id":agent});
    let (status, session) = call(app, "POST", "/api/v3/sessions", token, body).await;
    assert_eq!(status, StatusCode::OK, "{session}");
    let sid = session["id"].as_str().unwrap().to_owned();
    let mut run = json!({"id":crate::uuid(),"session_id":sid,"agent_id":agent,"status":"completed",
        "requester_user_id":user,"input":[],"batch":[],"turns":1,"generation":crate::uuid(),
        "created_at":crate::now(),"model":{"entry_id":"platform:shared","model":"shared-model"},
        "usage":{"input_tokens":30,"output_tokens":3,"reported_calls":2,"unreported_calls":0,
            "unknown_cost_calls":0,"known_cost_usd":1.237654,"own_cost_usd":OWN,
            "latest":{"input_tokens":20,"output_tokens":2,"cost_usd":0.987654}},
        "compaction_usage":{"byo:mine":{"entry_id":"byo:mine","model":"my-model","calls":1,
            "input_tokens":10,"output_tokens":1,"known_cost_usd":OWN}}});
    let mut theirs = app.clone();
    theirs.store = app.store.for_user(user).await.unwrap();
    theirs.save(&mut run).await.unwrap();
    ask(&theirs, &run).await;
    let day = ledger::day(crate::now());
    for (model, all, own) in [
        ("shared-model", 987_654, None),
        ("my-model", 250_000, Some(250_000)),
    ] {
        sqlx::query("INSERT INTO usage_agent(agent_id,period,number,model,calls,cost_micros,own_cost_micros) VALUES(?,'day',?,?,1,?,?)")
            .bind(agent)
            .bind(day)
            .bind(model)
            .bind(all)
            .bind(own)
            .execute(&app.store.app_pool)
            .await
            .unwrap();
    }
    sid
}

/// Every route that answers with a cost, for that chat and agent.
fn routes(sid: &str, agent: &str) -> Vec<String> {
    let row = |entry: &str, model: &str| {
        format!("/api/v3/usage/models/totals?agent_id={agent}&entry_id={entry}&model={model}")
    };
    vec![
        format!("/api/v3/sessions/{sid}"),
        format!("/api/v3/sessions/{sid}/usage"),
        "/api/v3/sessions/stats".into(),
        row("platform:shared", "shared-model"),
        format!("/api/v3/usage/models/analytics?agent_id={agent}&group_by=models"),
        format!("/api/v3/agents/{agent}/dashboard"),
        // These name none, whoever asks.
        "/api/v3/user/status".into(),
        row("byo:mine", "my-model"),
    ]
}

#[tokio::test]
async fn only_administrators_are_told_what_catalog_models_cost() {
    let (_root, app) = fixture().await;
    add_tier(&app, "plus").await;
    let owner = member(&app, "cost-owner", "free").await;
    let agent = owned_agent(&app, &owner).await;
    let token = sign_in_as(&app, &owner).await;
    let sid = chat_with_costs(&app, &owner, &agent, &token).await;
    let mut answers = Vec::new();
    for uri in routes(&sid, &agent) {
        let (status, answer) = call(&app, "GET", &uri, &token, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {answer}");
        for digits in SECRET {
            assert!(!answer.to_string().contains(digits), "{uri}: {answer}");
        }
        answers.push(answer);
    }
    let listed = answers[2]["sessions"].as_array().unwrap();
    let listed = listed.iter().find(|row| row["id"] == sid.as_str());
    // What their own models cost stays, and a sum that lacks a part says so.
    for (place, usage) in [
        &answers[0]["usage"],
        &answers[0]["runs"][0]["usage"],
        &answers[1]["usage"],
        &answers[1]["latest"]["usage"],
        &listed.unwrap()["usage"],
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(usage["known_cost_usd"], OWN, "{place}: {usage}");
        assert_eq!(usage["unknown_cost_calls"], 1, "{place}: {usage}");
        assert_eq!(usage["input_tokens"], 30, "{place}: {usage}");
    }
    assert_eq!(answers[3]["total_cost_usd"], 0.0);
    assert_eq!(answers[3]["total_input_tokens"], 20);
    assert!(answers[4].to_string().contains("0.25"), "{}", answers[4]);
    let today = answers[5]["usage"]["today"].as_array().unwrap();
    let cost = |model: &str| {
        let row = today.iter().find(|row| row["model"] == model);
        row.unwrap()["cost_micros"].clone()
    };
    assert_eq!(cost("my-model"), 250_000);
    assert!(cost("shared-model").is_null());
    assert_eq!(answers[7]["total_cost_usd"], OWN);

    // An administrator reads all of it, also on somebody else's agent.
    let admin = sign_in_as(&app, "admin").await;
    let sid = chat_with_costs(&app, "admin", "shared_default", &admin).await;
    for uri in routes(&sid, "shared_default").iter().take(5) {
        let (status, answer) = call(&app, "GET", uri, &admin, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {answer}");
        let told = SECRET
            .iter()
            .any(|digits| answer.to_string().contains(digits));
        assert!(told, "{uri}: {answer}");
    }
    let uri = format!("/api/v3/agents/{agent}/dashboard");
    let (_, page) = call(&app, "GET", &uri, &admin, Value::Null).await;
    assert!(page["usage"]["today"].to_string().contains(SECRET[0]));
}

/// A run a catalog model answered and an own model took over: `(own entry, its cost for others)`.
const MOVED: [(&str, f64); 3] = [
    // The own model never answered.
    ("byo:silent", 0.0),
    // It answered without saying what it used.
    ("byo:unreported", 0.0),
    // From before own costs were counted, so judged by the model it ended with.
    ("byo:before", CATALOG),
];
const CATALOG: f64 = 0.987654;

async fn moved_runs(app: &App, user: &str, agent: &str, token: &str) {
    let body = json!({"client_request_id":crate::uuid(),"agent_id":agent});
    let (status, session) = call(app, "POST", "/api/v3/sessions", token, body).await;
    assert_eq!(status, StatusCode::OK, "{session}");
    let mut theirs = app.clone();
    theirs.store = app.store.for_user(user).await.unwrap();
    let plan = |entry: &str| json!({"candidates":[{"entry_id":entry,"upstream_model":entry}]});
    for (entry, _) in MOVED {
        let mut run = json!({"id":crate::uuid(),"session_id":session["id"],"agent_id":agent,
            "status":"cancelled","requester_user_id":user,"input":[],"batch":[],"turns":1,
            "generation":crate::uuid(),"created_at":crate::now(),
            "selection_plan":plan("platform:shared")});
        let answer = json!({"usage":{"input_tokens":20,"output_tokens":2,"cost":CATALOG}});
        webagent_usage::record(&mut run, &answer);
        ledger::record_own_reply(&mut run);
        run["selection_plan"] = plan(entry);
        if entry == "byo:unreported" {
            webagent_usage::record(&mut run, &json!({}));
            ledger::record_own_reply(&mut run);
        }
        if entry == "byo:before" {
            let usage = run["usage"].as_object_mut().unwrap();
            usage.remove("own_cost_usd").unwrap();
        }
        theirs.save(&mut run).await.unwrap();
        ask(&theirs, &run).await;
    }
}

/// The model a run ended with says nothing of what the models before it cost.
#[tokio::test]
async fn a_run_that_moved_to_an_own_model_does_not_tell_the_catalog_cost() {
    let (_root, app) = fixture().await;
    add_tier(&app, "plus").await;
    let owner = member(&app, "moved-owner", "free").await;
    let agent = owned_agent(&app, &owner).await;
    let theirs = sign_in_as(&app, &owner).await;
    let admin = sign_in_as(&app, "admin").await;
    for (user, agent, token) in [
        (owner.as_str(), agent.as_str(), &theirs),
        ("admin", "shared_default", &admin),
    ] {
        moved_runs(&app, user, agent, token).await;
        let analytics = format!("/api/v3/usage/models/analytics?agent_id={agent}&group_by=models");
        let (status, chart) = call(&app, "GET", &analytics, token, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{chart}");
        for (entry, others) in MOVED {
            let uri = format!(
                "/api/v3/usage/models/totals?agent_id={agent}&entry_id={entry}&model={entry}"
            );
            let (status, row) = call(&app, "GET", &uri, token, Value::Null).await;
            assert_eq!(status, StatusCode::OK, "{row}");
            assert_eq!(row["total_input_tokens"], 20, "{entry}: {row}");
            let cost = if user == "admin" { CATALOG } else { others };
            assert_eq!(row["total_cost_usd"], cost, "{entry}, {user}: {row}");
            // The run may stand on the day before when midnight passes meanwhile.
            let charted: f64 = chart["days"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|day| day["models"][entry]["cost_usd"].as_f64())
                .sum();
            assert_eq!(charted, cost, "{entry}, {user}: {chart}");
        }
    }
}
