//! Runtime acceptance tests: runs an outside agent started (`run.outside`), and the live check
//! of its connection that every one of them goes through.
use super::*;
use base64::Engine as _;
use sha2::Digest as _;
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore, CapabilityStore};
use webagent_accounts_host::AccountsStore as _;
use webagent_actions_host_storage::ActionStore;
use webagent_outside_agents::{Approved, Basis, ClientFacts, Connection, EndReason, Standing, Way};
use webagent_outside_agents_host as outside_agents;

const AGENT: &str = "shared_default";

fn seconds() -> i64 {
    i64::try_from(now()).unwrap()
}

/// The app-wide switch, and the switch of `way` at the administrator's level.
pub(crate) async fn switches(app: &App, way: Way, enabled: bool, level_open: bool) {
    let mut policy = app.store.read_access_policy().unwrap();
    policy["outside_agents"] = json!({"enabled":enabled});
    app.store.write_access_policy(&policy).unwrap();
    let levels = app.store.capability_levels(AGENT).await.unwrap();
    let mut level = levels.levels["operator"].clone();
    match way {
        Way::A2a => level.outside_access.a2a = level_open,
        Way::McpAgent => level.outside_access.mcp_agent = level_open,
        Way::McpTools => level.outside_access.mcp_tools = level_open,
    }
    app.store
        .save_capability_level(AGENT, level, levels.revision)
        .await
        .unwrap();
}

/// A connection that the fixture's administrator allowed, with both switches on.
pub(crate) async fn connected(app: &App, way: Way) -> Connection {
    connected_with_token(app, way).await.0
}

/// The same with the token its client presents.
pub(crate) async fn connected_with_token(app: &App, way: Way) -> (Connection, String) {
    const VERIFIER: &str = "a-secret-only-the-outside-app-knows-0123456789";
    const BACK: &str = "https://client.example/back";
    let (store, user) = (&app.store, app.store.current_user_id().to_owned());
    outside_agents::schema(&store.app_pool).await.unwrap();
    switches(app, way, true, true).await;
    for set in [
        "UPDATE agent_short_names SET current=0 WHERE agent_id=?",
        "INSERT INTO agent_short_names(name,agent_id,current,created_at,random) VALUES('helper',?,1,1,1)
         ON CONFLICT(name) DO UPDATE SET current=1",
    ] {
        sqlx::query(set)
            .bind(AGENT)
            .execute(&store.app_pool)
            .await
            .unwrap();
    }
    let access = store.live_access(&user, AGENT).await.unwrap();
    let account = store.account_by_id(&user).await.unwrap().unwrap();
    let approved = Approved {
        user_id: user,
        agent_id: AGENT.into(),
        way,
        client: ClientFacts {
            client_id: "https://client.example/client.json".into(),
            name: "Claude".into(),
            host: "claude.ai".into(),
            return_host: "client.example".into(),
            checked: true,
        },
        basis: Basis {
            generation: account["generation"].as_str().unwrap().into(),
            level: access.capability_level.id.clone(),
            administrator: access.principal.administrator(),
        },
        redirect_uri: BACK.into(),
        code_challenge: base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(sha2::Sha256::digest(VERIFIER)),
        resource: match way {
            Way::A2a => "https://app.example/agent/helper/a2a".into(),
            Way::McpAgent | Way::McpTools => "https://app.example/agent/helper/mcp".into(),
        },
        visitor_proof: None,
    };
    let code = outside_agents::issue_code(store, &approved, seconds())
        .await
        .unwrap();
    let sent = outside_agents::Exchange {
        code: &code,
        client_id: &approved.client.client_id,
        redirect_uri: BACK,
        verifier: VERIFIER,
        resource: &approved.resource,
    };
    let Ok(tokens) = outside_agents::exchange(store, &sent, seconds())
        .await
        .unwrap()
    else {
        panic!("the fixture's connection was refused");
    };
    let standing =
        outside_agents::check(store, &tokens.access, &approved.resource, seconds()).await;
    match standing.unwrap() {
        Some(Standing::Open(connection)) => (*connection, tokens.access),
        other => panic!("not open: {other:?}"),
    }
}

/// Chat `sid` as the server makes one for `connection` (`field`: `outside_agent`) or as work of
/// it opens one (`outside_origin`). A later write never sets either, so the row is rewritten.
pub(crate) async fn label_chat(app: &App, sid: &str, field: &str, connection: &Connection) {
    let mut session = app.store.get(&key("session", sid)).await.unwrap().unwrap();
    session[field] = webagent_chat::session::outside_agent_label(
        &connection.client.name,
        connection.way.as_str(),
        &connection.id,
        &connection.line_id,
    );
    sqlx::query("UPDATE docs SET value=? WHERE key=?")
        .bind(app.store.seal(&session).unwrap())
        .bind(key("session", sid))
        .execute(&app.store.pool)
        .await
        .unwrap();
}

fn mark(kind: &str, connection: &Connection) -> Value {
    let mut mark = webagent_outside_agents::child_of(connection);
    mark["kind"] = json!(kind);
    mark
}

/// The guard fixture's queued run turned into an outside agent's run of `kind`, with its
/// critical call as the one to make.
async fn outside_turn(kind: &str) -> fixtures_tests::GuardedTurn {
    let turn = guarded_fixture("requested u1", None).await;
    outside_agents::schema(&turn.app.store.app_pool)
        .await
        .unwrap();
    let mut run = turn.app.run(&turn.id).await.unwrap();
    run["outside"] = json!({"kind":kind,"way":"mcp_tools","connection_id":"connection-1",
        "client_name":"Claude","client_host":"claude.ai"});
    run["phase"] = json!("tools");
    run["calls"] = json!([turn.call]);
    run["call_index"] = json!(0);
    run["input"].as_array_mut().unwrap().push(turn.call.clone());
    if kind == "call" {
        run["parked"] = json!(true);
        run.as_object_mut().unwrap().remove("selection_plan");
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
async fn a_run_of_an_unknown_connection_is_refused() {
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

/// Every kind and way is allowed while all of it stands, and refused as soon as one part does
/// not; what the run is must be what the connection was made for.
#[tokio::test]
async fn the_rights_of_an_outside_run_are_read_live() {
    for (kind, way) in [
        ("call", Way::McpTools),
        ("ask", Way::McpAgent),
        ("ask", Way::A2a),
        ("child", Way::McpTools),
        ("child", Way::A2a),
    ] {
        let turn = guarded_fixture("requested u1", None).await;
        let app = &turn.app;
        let connection = connected(app, way).await;
        let mut run = app.run(&turn.id).await.unwrap();
        let sid = run["session_id"].as_str().unwrap().to_owned();
        run["outside"] = mark(kind, &connection);
        let engine = app.engine();
        let allowed = |run: Value| {
            let engine = &engine;
            async move {
                let grant = engine.run_model_grant(&run).await.unwrap();
                assert_eq!(app.run_model_authorized(&run).await, grant, "{run}");
                grant
            }
        };
        // Only work caused elsewhere may run in a chat that is not the connection's.
        assert_eq!(allowed(run.clone()).await, kind == "child", "{kind}");
        label_chat(app, &sid, "outside_agent", &connection).await;
        assert!(allowed(run.clone()).await, "{kind} {way:?}");

        let mut other = run.clone();
        other["outside"]["way"] = json!("another");
        assert!(!allowed(other).await);
        let mut other = run.clone();
        other["outside"]["kind"] = json!("another");
        assert!(!allowed(other).await);
        let mut other = run.clone();
        other["requester_user_id"] = json!("somebody-else");
        assert!(!allowed(other).await);
        if kind != "child" {
            // An ask never runs on a connection for the tools alone, nor the other way round.
            let mut other = run.clone();
            other["outside"]["kind"] = json!(if kind == "ask" { "call" } else { "ask" });
            assert!(!allowed(other).await);
        }

        switches(app, way, false, true).await;
        assert!(!allowed(run.clone()).await, "app-wide switch");
        switches(app, way, true, false).await;
        assert!(!allowed(run.clone()).await, "level switch");
        switches(app, way, true, true).await;
        assert!(allowed(run.clone()).await, "a pause ends by itself");

        // A database that cannot be read says nothing about the rights.
        let rename = |from: &str, to: &str| {
            let sql = format!("ALTER TABLE {from} RENAME TO {to}");
            async move {
                sqlx::query(&sql)
                    .execute(&app.store.app_pool)
                    .await
                    .unwrap()
            }
        };
        rename("outside_connections", "set_aside").await;
        assert!(engine.run_model_grant(&run).await.is_err());
        rename("set_aside", "outside_connections").await;

        assert!(
            outside_agents::end(&app.store, &connection.id, EndReason::Person, seconds())
                .await
                .unwrap()
        );
        assert!(!allowed(run).await, "cancelled");
        turn.server.abort();
    }
}

/// Whether `call` has its result in chat `sid`: a finished run keeps no copy of its input.
async fn answered(app: &App, sid: &str, call: &str) -> bool {
    let history = app.store.context(sid).await.unwrap();
    history
        .iter()
        .any(|item| item["type"] == "function_call_output" && item["call_id"] == call)
}

/// A whole direct call through the loop: its tool runs, no model is asked, and the run ends.
#[tokio::test]
async fn a_direct_call_of_an_open_connection_runs_its_tool() {
    let turn = outside_turn("call").await;
    let app = &turn.app;
    let connection = connected(app, Way::McpTools).await;
    let mut run = app.run(&turn.id).await.unwrap();
    let sid = run["session_id"].as_str().unwrap().to_owned();
    label_chat(app, &sid, "outside_agent", &connection).await;
    run["outside"] = mark("call", &connection);
    let time = json!({"type":"function_call","call_id":"time","name":"get_time",
        "arguments":"{}"});
    run["input"] = json!([time.clone()]);
    run["calls"] = json!([time]);
    app.save(&mut run).await.unwrap();
    let run = step(&turn, "outside-time").await;
    assert_eq!(run["status"], "completed", "{}", run["error"]);
    assert_eq!(run["turns"], 0);
    assert!(answered(app, &sid, "time").await);
    turn.server.abort();
}

/// A critical direct call waits for the person. A restarted loop then runs the approved call,
/// unless its connection was cancelled meanwhile; no model is ever asked.
#[tokio::test]
async fn an_approved_direct_call_runs_after_a_restart_only_while_connected() {
    for cancelled in [false, true] {
        let turn = outside_turn("call").await;
        let app = &turn.app;
        let connection = connected(app, Way::McpTools).await;
        let mut run = app.run(&turn.id).await.unwrap();
        let sid = run["session_id"].as_str().unwrap().to_owned();
        label_chat(app, &sid, "outside_agent", &connection).await;
        run["outside"] = mark("call", &connection);
        app.save(&mut run).await.unwrap();
        let run = step(&turn, "outside-before").await;
        assert_eq!(run["status"], "waiting_approval", "{}", run["error"]);
        assert_eq!(run["pending"]["guard_hold"], true);
        let approved = approval(
            State(app.clone()),
            Path(run["pending"]["id"].as_str().unwrap().to_owned()),
            Json(json!({"client_request_id":uuid(),"decision":"approve"})),
        )
        .await;
        assert!(approved.is_ok());
        if cancelled {
            outside_agents::end(&app.store, &connection.id, EndReason::Person, seconds())
                .await
                .unwrap();
        }
        let run = step(&turn, "outside-after").await;
        let ran = answered(app, &sid, "skill-call").await;
        let expected = if cancelled { "cancelled" } else { "completed" };
        assert_eq!(
            (&run["status"], ran),
            (&json!(expected), !cancelled),
            "{run}"
        );
        assert!(turn.requests.lock().await.is_empty());
        turn.server.abort();
    }
}

/// A build of a direct call: the run waits for the broker job itself, over a restart, and the
/// job's end becomes the result of that call. No background task, notice or model takes part.
#[tokio::test]
#[cfg(feature = "administrator")]
#[cfg_attr(not(administrator_pack), ignore = "needs the Administrator pack")]
async fn a_build_result_lands_in_the_direct_call_that_waits_for_it() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let turn = outside_turn("call").await;
    let app = &turn.app;
    let mut run = app.run(&turn.id).await.unwrap();
    let sid = run["session_id"].as_str().unwrap().to_owned();
    activate_codebase(app, &sid).await;
    set_tool_permission(app, "build_work", access::Permission::Auto).await;
    grant_host_admin(app).await;
    let connection = connected(app, Way::McpTools).await;
    label_chat(app, &sid, "outside_agent", &connection).await;
    let args = json!({"action":"finish","task_id":"outside-build",
        "expected_inputs_sha256":"0".repeat(64)});
    let call = json!({"type":"function_call","call_id":"build","name":"build_work",
        "arguments":args.to_string()});
    run["outside"] = mark("call", &connection);
    run["loaded_abilities"] = json!(["codebase_admin"]);
    run["input"] = json!([call.clone()]);
    run["calls"] = json!([call]);
    app.save(&mut run).await.unwrap();
    // The broker double: it accepts the finish, and the job has failed when it is asked for.
    let listener = tokio::net::UnixListener::bind(&app.build_socket).unwrap();
    let broker = tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let call: Value = serde_json::from_str(&line).unwrap();
            let output = match call["name"].as_str() {
                Some("v3_worker_job") => json!({"status":"failed","reason":"BUILD_EVIDENCE"}),
                Some("v3_build_progress") => json!({}),
                _ => json!({"status":"closed","job_id":"job-1"}),
            };
            let reply = json!({"id":call["id"],"status":"success","output":output});
            let reply = test_rpc_reply(&call, reply);
            reader
                .get_mut()
                .write_all(format!("{reply}\n").as_bytes())
                .await
                .unwrap();
        }
    });
    let waiting = step(&turn, "outside-build").await;
    assert_eq!(waiting["status"], "waiting_external", "{waiting}");
    assert!(app
        .store
        .background_scan(None)
        .await
        .unwrap()
        .iter()
        .all(|task| task["run_id"] != turn.id.as_str()));

    recover(app, true).await.unwrap();
    broker.abort();
    let ended = step(&turn, "outside-build-ended").await;
    assert_eq!(ended["status"], "completed", "{}", ended["error"]);
    assert_eq!(ended["turns"], 0);
    let history = app.store.context(&sid).await.unwrap();
    let result = history
        .iter()
        .find(|item| item["type"] == "function_call_output" && item["call_id"] == "build")
        .expect("the call's result");
    assert!(result.to_string().contains("BUILD_EVIDENCE"), "{result}");
    assert!(app
        .store
        .list("background_notice:")
        .await
        .unwrap()
        .is_empty());
    assert!(turn.requests.lock().await.is_empty());
    turn.server.abort();
}

/// Every action of `build_work` that leaves a run waiting for its job takes the job's end as its
/// result, `decide` included.
#[tokio::test]
async fn each_waiting_build_action_takes_its_jobs_result() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    for action in ["finish", "check", "wait", "decide"] {
        let mut run = app.run(&id).await.unwrap();
        run["status"] = json!("waiting_external");
        run["pending"] = json!({"name":"build_work","state":"executing","call_id":"build",
            "arguments":{"action":action},"external_job":{"kind":"v3_build","job_id":"job-1"}});
        let result = json!({"status":"success","output":{"job_id":"job-1","status":"failed"}});
        agent_loop::attach_external_build_result(&mut run, &result).unwrap();
        assert_eq!(run["status"], "queued", "{action}");
        assert!(run["pending"].is_null(), "{action}");
    }
}

/// #703: an access check that cannot be read right before the model call repeats the step, and
/// the call that was never sent does not count as one of the step's attempts.
#[tokio::test]
async fn an_unsent_call_after_an_unreadable_check_is_no_attempt() {
    use webagent_engine::runtime::{step_counters::Part, window_probe};
    let turn = guarded_fixture("requested u1", None).await;
    let app = &turn.app;
    let connection = connected(app, Way::A2a).await;
    let mut run = app.run(&turn.id).await.unwrap();
    run["outside"] = mark("child", &connection);
    app.save(&mut run).await.unwrap();
    let mut windows = window_probe::watch(&turn.id);
    let break_check = async {
        // The last window before the call: only the check right before it reads this table.
        while let Some((part, go_on)) = windows.recv().await {
            if part == Part::Record {
                sqlx::query("ALTER TABLE outside_connections RENAME TO set_aside")
                    .execute(&app.store.app_pool)
                    .await
                    .unwrap();
                let counted = app.run(&turn.id).await.unwrap()["attempt"].clone();
                let _ = go_on.send(());
                return counted;
            }
        }
        unreachable!("the step never got to its model call")
    };
    let (run, counted) = tokio::join!(
        step(&turn, "unsent"),
        tokio::time::timeout(TEST_TIMEOUT, break_check)
    );
    assert_eq!(counted.unwrap(), 1, "counted before the check");
    assert_eq!(run["status"], "stopped", "{}", run["error"]);
    assert_eq!(run["attempt"], 0);
    turn.server.abort();
}
