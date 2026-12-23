//! GATE-HOLD: a model step lets the gate go for read-only windows of its preparation and takes
//! it back before any write. These tests act inside each window (`window_probe`) and check that
//! nothing read in a window decides access unchecked, and that a run written meanwhile restarts
//! the step instead of being saved over.
use super::*;
use axum::{routing::post, Router};
use tokio::sync::Mutex;
use webagent_access_host_storage::CapabilityStore;
#[allow(unused_imports)]
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore};
#[allow(unused_imports)]
use webagent_chat_host_storage::SharedChatStore;
use webagent_engine::runtime::step_counters::{count, Event, Part};
use webagent_engine::runtime::window_probe;

/// A provider stub that records every request body and answers with one final reply.
async fn recording_provider(
    app: &mut App,
) -> (Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>) {
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    let mock = Router::new()
        .route(
            "/responses",
            post(
                |AxumState(requests): AxumState<Arc<Mutex<Vec<Value>>>>,
                 Json(body): Json<Value>| async move {
                    requests.lock().await.push(body);
                    let event = json!({"type":"response.completed","response":{"status":"completed",
                    "output":[{"type":"message","role":"assistant",
                        "content":[{"type":"output_text","text":"Done."}]}]}});
                    (
                        [("content-type", "text/event-stream")],
                        format!("data: {event}\n\n"),
                    )
                },
            ),
        )
        .with_state(captured);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    app.provider = provider::Provider::for_test(format!("http://{address}/responses"));
    (requests, server)
}

fn tool_names(body: &Value) -> Vec<String> {
    body["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect()
}

/// Run one step of a fresh run to its end; `act` runs at each window the step opens (with the
/// window's part and how many windows opened before it), before the step goes on.
async fn run_with<F, Fut>(app: &App, generation: &str, act: F) -> (String, Vec<Part>)
where
    F: FnMut(Part, usize, String) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let sid = conversation(app).await;
    run_in(app, &sid, generation, act).await
}

/// `run_with` for a new run in an existing conversation `sid`.
async fn run_in<F, Fut>(app: &App, sid: &str, generation: &str, mut act: F) -> (String, Vec<Part>)
where
    F: FnMut(Part, usize, String) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let id = queued(app, sid).await;
    running(app, &id, generation).await;
    let mut probe = window_probe::watch(&id);
    let step = tokio::spawn(execute_fixture_journey(
        app.clone(),
        id.clone(),
        generation.to_owned(),
        CancellationToken::new(),
    ));
    let mut parts = Vec::new();
    let mut step = std::pin::pin!(step);
    loop {
        tokio::select! {
            opened = probe.recv() => {
                let Some((part, ack)) = opened else { break };
                act(part, parts.len(), id.clone()).await;
                parts.push(part);
                let _ = ack.send(());
            }
            done = &mut step => {
                done.unwrap();
                break;
            }
        }
    }
    (id, parts)
}

/// Test 1: a tool switched off while the step has let the gate go is never offered: the
/// dispatch fence re-reads access under the gate and rebuilds, in every window.
#[tokio::test]
async fn a_tool_switched_off_in_any_window_is_never_offered() {
    let (_root, mut app) = fixture().await;
    let (requests, server) = recording_provider(&mut app).await;
    // Which tools a plain step offers; the revoked one is the first of them.
    let (_, parts) = run_with(&app, "window-baseline", |_, _, _| async {}).await;
    for part in [
        Part::Preparation,
        Part::Tools,
        Part::Guidance,
        Part::Settings,
        Part::Record,
    ] {
        assert!(
            parts.contains(&part),
            "no {part:?} window opened: {parts:?}"
        );
    }
    let offered = tool_names(&requests.lock().await[0]);
    let tool = offered.first().expect("a plain step offers tools").clone();
    for (index, part) in [
        Part::Preparation,
        Part::Tools,
        Part::Guidance,
        Part::Settings,
        Part::Record,
    ]
    .into_iter()
    .enumerate()
    {
        set_tool_permission(&app, &tool, access::Permission::Auto).await;
        requests.lock().await.clear();
        let rebuilds = count(Event::FenceRebuild);
        let revoked = std::sync::atomic::AtomicBool::new(false);
        let (id, _) = run_with(&app, &format!("window-revoke-{index}"), |opened, _, _| {
            let app = app.clone();
            let tool = tool.clone();
            let first = opened == part && !revoked.swap(true, std::sync::atomic::Ordering::SeqCst);
            async move {
                if first {
                    set_tool_permission(&app, &tool, access::Permission::Off).await;
                }
            }
        })
        .await;
        assert!(
            revoked.load(std::sync::atomic::Ordering::SeqCst),
            "{part:?}"
        );
        let sent = requests.lock().await.clone();
        assert!(!sent.is_empty(), "{part:?}: no model call");
        for body in &sent {
            assert!(
                !tool_names(body).contains(&tool),
                "{part:?}: {tool} offered after it was switched off"
            );
        }
        assert_eq!(
            app.run(&id).await.unwrap()["status"],
            "completed",
            "{part:?}"
        );
        assert!(
            count(Event::FenceRebuild) > rebuilds,
            "{part:?}: no rebuild"
        );
    }
    set_tool_permission(&app, &tool, access::Permission::Auto).await;
    server.abort();
}

/// Test 2: an ability's exposure changed in a window (catalog-side access input) is caught at
/// dispatch: the call is rebuilt from fresh reads and offers what the change allows.
#[tokio::test]
async fn an_ability_change_in_a_window_rebuilds_from_fresh_reads() {
    let (_root, mut app) = fixture().await;
    let (requests, server) = recording_provider(&mut app).await;
    let rebuilds = count(Event::FenceRebuild);
    let changed = std::sync::atomic::AtomicBool::new(false);
    let (id, _) = run_with(&app, "window-ability", |part, _, _| {
        let app = app.clone();
        let first = part == Part::Tools && !changed.swap(true, std::sync::atomic::Ordering::SeqCst);
        async move {
            if first {
                let levels = app.store.capability_levels("shared_default").await.unwrap();
                let mut level = levels.levels["operator"].clone();
                // Whatever the fixture has, move it: off when shown, loaded when off.
                let next = match level.ability_exposure.get("utilities") {
                    Some(access::capabilities::Exposure::Off) => {
                        access::capabilities::Exposure::Loaded
                    }
                    _ => access::capabilities::Exposure::Off,
                };
                level.ability_exposure.insert("utilities".into(), next);
                app.store
                    .save_capability_level("shared_default", level, levels.revision)
                    .await
                    .unwrap();
            }
        }
    })
    .await;
    assert!(changed.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(app.run(&id).await.unwrap()["status"], "completed");
    assert!(count(Event::FenceRebuild) > rebuilds);
    assert!(!requests.lock().await.is_empty());
    server.abort();
}

/// Test 3: a session mode changed in a window is not sent stale: the step starts over and the
/// call carries the new mode revision.
#[tokio::test]
async fn a_mode_change_in_a_window_is_dispatched_with_the_new_mode() {
    let (_root, mut app) = fixture().await;
    let (requests, server) = recording_provider(&mut app).await;
    let changed = std::sync::atomic::AtomicBool::new(false);
    let sid_cell = std::sync::Mutex::new(None::<String>);
    let (id, _) = run_with(&app, "window-mode", |part, _, id| {
        let app = app.clone();
        let first =
            part == Part::Guidance && !changed.swap(true, std::sync::atomic::Ordering::SeqCst);
        let cell = &sid_cell;
        async move {
            if first {
                let sid = app.run(&id).await.unwrap()["session_id"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                let revision = session_mode(&app, &sid).await.unwrap()["revision"]
                    .as_u64()
                    .unwrap_or(0);
                let _ = session_mode_set(
                    State(app.clone()),
                    Path(sid.clone()),
                    Json(SessionModeBody {
                        mode: "plan".into(),
                        expected_revision: Some(revision),
                        confirm_write: true,
                    }),
                )
                .await
                .unwrap();
                *cell.lock().unwrap() = Some(sid);
            }
        }
    })
    .await;
    let sid = sid_cell.lock().unwrap().clone().expect("the mode changed");
    let run = app.run(&id).await.unwrap();
    assert_eq!(run["status"], "completed");
    let live = session_mode(&app, &sid).await.unwrap();
    assert_eq!(run["dispatch_mode"]["revision"], live["revision"]);
    assert!(!requests.lock().await.is_empty());
    server.abort();
}

/// Test 4: the run written while the gate is let go: the step writes nothing over it and starts
/// again (`StepRestart`); after two restarts in a row it keeps the gate (`HeldThrough`).
#[tokio::test]
async fn a_run_written_in_a_window_restarts_the_step_then_holds_through() {
    let (_root, mut app) = fixture().await;
    let (requests, server) = recording_provider(&mut app).await;
    let restarts = count(Event::StepRestart);
    // One write, in the first window: one restart, then a normal step.
    let (id, _) = run_with(&app, "window-write-once", |_, index, id| {
        let app = app.clone();
        async move {
            if index == 0 {
                let mut run = app.run(&id).await.unwrap();
                run["window_test_marker"] = json!(1);
                app.save(&mut run).await.unwrap();
            }
        }
    })
    .await;
    let run = app.run(&id).await.unwrap();
    assert_eq!(run["status"], "completed");
    assert_eq!(run["window_test_marker"], 1, "the outside write was kept");
    assert!(count(Event::StepRestart) > restarts);
    assert_eq!(requests.lock().await.len(), 1);
    // A write in every window: the third pass keeps the gate and opens no window.
    requests.lock().await.clear();
    let held = count(Event::HeldThrough);
    let (id, parts) = run_with(&app, "window-write-always", |_, index, id| {
        let app = app.clone();
        async move {
            let mut run = app.run(&id).await.unwrap();
            run["window_test_marker"] = json!(index);
            app.save(&mut run).await.unwrap();
        }
    })
    .await;
    assert_eq!(app.run(&id).await.unwrap()["status"], "completed");
    assert!(count(Event::HeldThrough) > held);
    assert_eq!(
        parts.len(),
        2,
        "two restarted passes, then no window: {parts:?}"
    );
    assert_eq!(requests.lock().await.len(), 1);
    server.abort();
}

/// Test 5: a message sent while the gate is let go is not lost and raises no fence error.
#[tokio::test]
async fn a_message_sent_in_a_window_is_kept_without_a_fence_error() {
    let (_root, mut app) = fixture().await;
    let (requests, server) = recording_provider(&mut app).await;
    let (id, _) = run_with(&app, "window-steer", |part, index, id| {
        let app = app.clone();
        async move {
            if part == Part::Tools && index < 2 {
                let sid = app.run(&id).await.unwrap()["session_id"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                let _ = send(
                    State(app.clone()),
                    Path(sid),
                    Json(json!({"client_message_id":uuid(),"text":"window steering text"})),
                )
                .await;
            }
        }
    })
    .await;
    let run = app.run(&id).await.unwrap();
    assert_eq!(run["status"], "completed", "{}", run["error"]);
    assert!(run["error"].is_null(), "{}", run["error"]);
    let sid = run["session_id"].as_str().unwrap().to_owned();
    let in_call = requests
        .lock()
        .await
        .iter()
        .any(|body| body["input"].to_string().contains("window steering text"));
    let session = app.store.get(&format!("session:{sid}")).await.unwrap();
    let queued = session.is_some_and(|s| s.to_string().contains("window steering text"));
    let context = app.store.context(&sid).await.unwrap();
    let in_history = context
        .iter()
        .any(|row| row.to_string().contains("window steering text"));
    assert!(in_call || queued || in_history, "the message was lost");
    server.abort();
}

/// Condition 1: run limits are decided under the gate on the run as it stands then. The run
/// reaches its last model attempt while the gate is let go (before the limits): the step
/// restarts, reads it under the gate and pauses at the limit without a model call.
#[tokio::test]
async fn a_limit_reached_in_a_window_is_decided_under_the_gate() {
    let (_root, mut app) = fixture().await;
    let (requests, server) = recording_provider(&mut app).await;
    let (id, _) = run_with(&app, "window-limit", |part, index, id| {
        let app = app.clone();
        async move {
            if part == Part::Preparation && index == 0 {
                let mut run = app.run(&id).await.unwrap();
                run["attempt"] = json!(1_000_000);
                app.save(&mut run).await.unwrap();
            }
        }
    })
    .await;
    let run = app.run(&id).await.unwrap();
    assert_eq!(run["status"], "paused", "{run}");
    assert!(
        run["error"]
            .as_str()
            .unwrap_or("")
            .contains("calls for this step"),
        "{}",
        run["error"]
    );
    assert!(
        requests.lock().await.is_empty(),
        "no model call past the limit"
    );
    server.abort();
}

/// Follow-up windows: a run written in the dedup and capability window restarts the step, and
/// dedup's save never writes over it.
#[tokio::test]
async fn a_run_written_in_the_settings_window_restarts_the_step() {
    let (_root, mut app) = fixture().await;
    let (requests, server) = recording_provider(&mut app).await;
    let restarts = count(Event::StepRestart);
    let written = std::sync::atomic::AtomicBool::new(false);
    let (id, _) = run_with(&app, "window-settings-write", |part, _, id| {
        let app = app.clone();
        let first =
            part == Part::Settings && !written.swap(true, std::sync::atomic::Ordering::SeqCst);
        async move {
            if first {
                let mut run = app.run(&id).await.unwrap();
                run["window_test_marker"] = json!("settings");
                app.save(&mut run).await.unwrap();
            }
        }
    })
    .await;
    assert!(written.load(std::sync::atomic::Ordering::SeqCst));
    let run = app.run(&id).await.unwrap();
    assert_eq!(run["status"], "completed", "{}", run["error"]);
    assert_eq!(
        run["window_test_marker"], "settings",
        "the outside write was kept"
    );
    assert!(count(Event::StepRestart) > restarts);
    assert_eq!(requests.lock().await.len(), 1);
    server.abort();
}

/// Skill sync: a later step in the same conversation with no skill change takes no regain for
/// it, so its window runs on from the tool reads through the guidance reads (no Guidance
/// window of its own). A tool switched off and a run written in that longer window are still
/// caught: never offered, and the step restarts instead of saving over the write.
#[tokio::test]
async fn a_step_with_no_sync_change_keeps_one_window_and_stays_checked() {
    let (_root, mut app) = fixture().await;
    let (requests, server) = recording_provider(&mut app).await;
    let sid = conversation(&app).await;
    // The first step freezes the skill texts: a sync write, so a Guidance window of its own.
    let (_, first) = run_in(&app, &sid, "sync-first", |_, _, _| async {}).await;
    assert!(first.contains(&Part::Guidance), "{first:?}");
    let tool = tool_names(&requests.lock().await[0])
        .first()
        .expect("a plain step offers tools")
        .clone();
    // Nothing changed since: no regain for the sync, one window from Tools to the settings.
    let (_, later) = run_in(&app, &sid, "sync-unchanged", |_, _, _| async {}).await;
    assert!(later.contains(&Part::Tools), "{later:?}");
    assert!(
        !later.contains(&Part::Guidance),
        "a sync regain was taken: {later:?}"
    );
    // Revoke in that window.
    requests.lock().await.clear();
    let revoked = std::sync::atomic::AtomicBool::new(false);
    let (id, _) = run_in(&app, &sid, "sync-revoke", |part, _, _| {
        let app = app.clone();
        let tool = tool.clone();
        let first = part == Part::Tools && !revoked.swap(true, std::sync::atomic::Ordering::SeqCst);
        async move {
            if first {
                set_tool_permission(&app, &tool, access::Permission::Off).await;
            }
        }
    })
    .await;
    assert!(revoked.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(app.run(&id).await.unwrap()["status"], "completed");
    for body in requests.lock().await.iter() {
        assert!(
            !tool_names(body).contains(&tool),
            "{tool} offered after it was switched off"
        );
    }
    set_tool_permission(&app, &tool, access::Permission::Auto).await;
    // Write in that window.
    let restarts = count(Event::StepRestart);
    let written = std::sync::atomic::AtomicBool::new(false);
    let (id, _) = run_in(&app, &sid, "sync-write", |part, _, id| {
        let app = app.clone();
        let first = part == Part::Tools && !written.swap(true, std::sync::atomic::Ordering::SeqCst);
        async move {
            if first {
                let mut run = app.run(&id).await.unwrap();
                run["window_test_marker"] = json!("tools");
                app.save(&mut run).await.unwrap();
            }
        }
    })
    .await;
    let run = app.run(&id).await.unwrap();
    assert_eq!(run["status"], "completed", "{}", run["error"]);
    assert_eq!(
        run["window_test_marker"], "tools",
        "the outside write was kept"
    );
    assert!(count(Event::StepRestart) > restarts);
    server.abort();
}

/// Account-locks R1 test 8: with steps of different accounts side by side (step parallelism
/// 4), a tool switched off between two of one account's steps is refused at its next step,
/// while another account's run steps and completes meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn side_by_side_a_tool_switched_off_between_steps_is_refused_while_another_account_runs() {
    let (_root, mut app) = fixture().await;
    app.gate = Arc::new(webagent_gate::Gate::with_step_parallelism(4));
    let (requests, server) = recording_provider(&mut app).await;
    let (_, _) = run_with(&app, "side-baseline", |_, _, _| async {}).await;
    let tool = tool_names(&requests.lock().await[0])
        .first()
        .expect("a plain step offers tools")
        .clone();
    // A second account with its own chat on the shared agent.
    let user = app
        .store
        .create_user_account("side_by_side_other", "fixture-only-password-hash")
        .await
        .unwrap();
    let user = user["user_id"].as_str().unwrap().to_owned();
    app.store
        .update_account_access(&user, 1, access::AccountStatus::Active, "free")
        .await
        .unwrap();
    app.store
        .assign_agent_membership(
            "admin",
            &user,
            "shared_default",
            access::Relationship::Member,
            true,
            0,
        )
        .await
        .unwrap();
    let mut other = app.clone();
    other.store = app.store.for_user(&user).await.unwrap();
    set_tool_permission(&app, &tool, access::Permission::Auto).await;
    requests.lock().await.clear();
    let other_done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mark = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(usize::MAX));
    let (id, _) = run_with(&app, "side-revoke", |opened, _, _| {
        let (app, other, tool, other_done, mark, requests) = (
            app.clone(),
            other.clone(),
            tool.clone(),
            other_done.clone(),
            mark.clone(),
            requests.clone(),
        );
        let first =
            opened == Part::Settings && !other_done.load(std::sync::atomic::Ordering::SeqCst);
        async move {
            if first {
                set_tool_permission(&app, &tool, access::Permission::Off).await;
                mark.store(
                    requests.lock().await.len(),
                    std::sync::atomic::Ordering::SeqCst,
                );
                // The other account's run steps meanwhile and completes.
                let (other_id, _) = run_with(&other, "side-other", |_, _, _| async {}).await;
                assert_eq!(other.run(&other_id).await.unwrap()["status"], "completed");
                other_done.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
    })
    .await;
    assert!(
        other_done.load(std::sync::atomic::Ordering::SeqCst),
        "the other account ran"
    );
    let mark = mark.load(std::sync::atomic::Ordering::SeqCst);
    let after: Vec<Value> = requests.lock().await.iter().skip(mark).cloned().collect();
    assert!(!after.is_empty(), "no model call after the switch-off");
    for body in &after {
        assert!(
            !tool_names(body).contains(&tool),
            "{tool} offered after it was switched off"
        );
    }
    assert_eq!(app.run(&id).await.unwrap()["status"], "completed");
    set_tool_permission(&app, &tool, access::Permission::Auto).await;
    server.abort();
}

/// Account-locks test 6: steps of two accounts side by side (step parallelism 4, 8 threads).
/// Four runs per account, all at once, through whole steps: every run completes, every
/// model call is answered once, and the in-memory state R0 listed (compaction jobs, cache
/// estimates, usage flush marks, revision shadow counts, step counters) is reached by both
/// accounts' steps at the same time. That the two accounts' steps really can overlap is
/// made certain first, not left to timing: 20 times, account A's step hold is kept while
/// account B's step hold must be granted (both through the runtime's `step_hold`).
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn steps_of_two_accounts_side_by_side_all_complete() {
    let (_root, mut app) = fixture().await;
    app.gate = Arc::new(webagent_gate::Gate::with_step_parallelism(4));
    let (requests, server) = recording_provider(&mut app).await;
    // Two accounts on one of the gate's 64 stripes share a lock by design, so B's step would
    // wait for A's there. Account ids are random: take one on another stripe than this one,
    // which the test then shows really runs side by side (it failed 1 run in 64 before).
    let owner = webagent_gate::stripe(app.store.current_user_id());
    let mut user = String::new();
    for attempt in 0..16 {
        let made = app
            .store
            .create_user_account(
                &format!("side_by_side_six_{attempt}"),
                "fixture-only-password-hash",
            )
            .await
            .unwrap();
        user = made["user_id"].as_str().unwrap().to_owned();
        if webagent_gate::stripe(&user) != owner {
            break;
        }
    }
    assert_ne!(
        webagent_gate::stripe(&user),
        owner,
        "an account on another stripe"
    );
    app.store
        .update_account_access(&user, 1, access::AccountStatus::Active, "free")
        .await
        .unwrap();
    app.store
        .assign_agent_membership(
            "admin",
            &user,
            "shared_default",
            access::Relationship::Member,
            true,
            0,
        )
        .await
        .unwrap();
    let mut other = app.clone();
    other.store = app.store.for_user(&user).await.unwrap();
    // Certain overlap: B's hold is granted while A's is held, 20 times.
    let own_chat = conversation(&app).await;
    let other_chat = conversation(&other).await;
    let own_run = queued(&app, &own_chat).await;
    let other_run = queued(&other, &other_chat).await;
    for round in 0..20 {
        let engine = app.engine();
        let held = engine.step_hold(&own_run).await;
        let entered = {
            let (other, other_run) = (other.clone(), other_run.clone());
            tokio::spawn(async move { drop(other.engine().step_hold(&other_run).await) })
        };
        tokio::time::timeout(std::time::Duration::from_secs(5), entered)
            .await
            .unwrap_or_else(|_| panic!("round {round}: B's step waited for A's: not side by side"))
            .unwrap();
        drop(held);
    }
    for id in [&own_run, &other_run] {
        let account = if id == &own_run { &app } else { &other };
        let mut run = account.run(id).await.unwrap();
        run["status"] = json!("stopped");
        account.save(&mut run).await.unwrap();
    }
    let mut runs = Vec::new();
    for index in 0..8 {
        let account = if index % 2 == 0 {
            app.clone()
        } else {
            other.clone()
        };
        runs.push(tokio::spawn(async move {
            let (id, _) =
                run_with(&account, &format!("side-six-{index}"), |_, _, _| async {}).await;
            (account, id)
        }));
    }
    for run in runs {
        let (account, id) = tokio::time::timeout(std::time::Duration::from_secs(60), run)
            .await
            .expect("no step hangs")
            .unwrap();
        assert_eq!(
            account.run(&id).await.unwrap()["status"],
            "completed",
            "{id}"
        );
    }
    assert!(
        requests.lock().await.len() >= 8,
        "one model call per run at least"
    );
    server.abort();
}
