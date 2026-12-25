//! Runtime acceptance tests: runs an outside agent started (`run.outside`), before the live
//! check that may allow one exists: every one is refused, and none reaches a model.
use super::*;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_actions_host_storage::ActionStore;

/// The guard fixture's queued run turned into an outside agent's run of `kind`, with its
/// critical call as the one to make.
async fn outside_turn(kind: &str) -> fixtures_tests::GuardedTurn {
    let turn = guarded_fixture("requested u1", None).await;
    let mut run = turn.app.run(&turn.id).await.unwrap();
    run["outside"] = json!({"kind":kind,"way":"mcp_tools","connection_id":"connection-1",
        "client_name":"Claude","client_host":"claude.ai"});
    run["phase"] = json!("tools");
    run["calls"] = json!([turn.call]);
    run["call_index"] = json!(0);
    run["input"].as_array_mut().unwrap().push(turn.call.clone());
    if kind == "call" {
        run["parked"] = json!(true);
        for plan in ["selection_plan", "system_selection_plan"] {
            run.as_object_mut().unwrap().remove(plan);
        }
    }
    turn.app.save(&mut run).await.unwrap();
    turn
}

async fn step(turn: &fixtures_tests::GuardedTurn, generation: &str) -> Value {
    running(&turn.app, &turn.id, generation).await;
    let done = execute_run(
        turn.app.clone(),
        turn.id.clone(),
        generation.into(),
        CancellationToken::new(),
    );
    tokio::time::timeout(TEST_TIMEOUT, done)
        .await
        .unwrap()
        .unwrap();
    turn.app.run(&turn.id).await.unwrap()
}

#[tokio::test]
async fn no_outside_run_is_allowed_without_the_live_check() {
    let turn = outside_turn("call").await;
    let run = turn.app.run(&turn.id).await.unwrap();
    let engine = turn.app.engine();
    for kind in ["call", "ask", "child"] {
        let mut asked = run.clone();
        asked["outside"]["kind"] = json!(kind);
        assert!(!engine.run_model_grant(&asked).await.unwrap(), "{kind}");
        assert!(!turn.app.run_model_authorized(&asked).await, "{kind}");
    }
    let run = step(&turn, "outside-refused").await;
    // Refused before its call: stopped means over, so nobody is offered to resume it.
    assert_eq!(run["status"], "cancelled");
    assert_eq!(run["error"], "Access changed; run stopped");
    assert_eq!(run["call_index"], 0);
    assert!(run["pending"].is_null());
    assert!(turn.requests.lock().await.is_empty());
    let refused = command(
        State(turn.app.clone()),
        Path((turn.id.clone(), "resume".into())),
        Json(json!({"client_request_id":uuid()})),
    )
    .await;
    assert!(refused.is_err());
    turn.server.abort();
}

#[tokio::test]
async fn a_direct_call_ends_without_a_model_step() {
    let turn = outside_turn("call").await;
    let mut run = turn.app.run(&turn.id).await.unwrap();
    run["call_index"] = json!(1);
    turn.app.save(&mut run).await.unwrap();
    let run = step(&turn, "outside-finish").await;
    assert_eq!(run["status"], "completed");
    assert_eq!(run["phase"], "tools");
    turn.server.abort();

    let turn = outside_turn("call").await;
    let mut run = turn.app.run(&turn.id).await.unwrap();
    run["phase"] = json!("model");
    turn.app.save(&mut run).await.unwrap();
    let run = step(&turn, "outside-model").await;
    assert_eq!(run["status"], "cancelled");
    assert_eq!(run["error"], "An outside agent's call has no model step");
    turn.server.abort();
}

/// The guard fixture's model would say the person asked for the call; it is never asked, the
/// call waits for the person, and the ledger names the outside agent.
#[tokio::test]
async fn a_critical_call_of_an_outside_agent_waits_without_asking_a_model() {
    let turn = outside_turn("ask").await;
    let (app, id) = (&turn.app, &turn.id);
    let mut run = app.run(id).await.unwrap();
    let time = json!({"type":"function_call","call_id":"time","name":"get_time",
        "arguments":"{}"});
    run["calls"].as_array_mut().unwrap().push(time.clone());
    run["input"].as_array_mut().unwrap().push(time);
    app.save(&mut run).await.unwrap();
    running(app, id, "outside-batch").await;
    let policy = current_workflow_policy(app).await.unwrap();
    let access = app
        .store
        .live_access(app.store.current_user_id(), "shared_default")
        .await
        .unwrap();
    let guard = app.gate.lock().await;
    let run = app.run(id).await.unwrap();
    parallel_batch::execute_parallel_batch(
        app,
        id,
        "outside-batch",
        &CancellationToken::new(),
        &policy,
        &access,
        run,
        guard,
    )
    .await
    .unwrap();
    assert!(turn.requests.lock().await.is_empty());
    let run = app.run(id).await.unwrap();
    assert_eq!(run["status"], "waiting_approval");
    assert_eq!(run["pending"]["guard_hold"], true);
    assert_eq!(run["pending"]["guard"]["passed"], false);
    assert_eq!(
        run["pending"]["guard"]["line"],
        "Asked for by the outside agent \"Claude\" (name not verified)."
    );
    let actions = app.store.action_list("agent:shared_default").await.unwrap();
    let action = actions
        .iter()
        .find(|a| a["tool"] == "save_own_skill")
        .expect("critical call recorded");
    assert_eq!(action["request_link"], "outside");
    assert_eq!(action["outside"]["connection_id"], "connection-1");
    assert_eq!(action["outside"]["client_name"], "Claude");
    turn.server.abort();
}

#[tokio::test]
async fn a_message_cannot_carry_the_outside_mark() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let sent = send(
        State(app.clone()),
        Path(sid),
        Json(json!({"client_message_id":uuid(),"text":"hello","outside":{"kind":"ask"}})),
    )
    .await;
    assert!(sent.is_err());
}
