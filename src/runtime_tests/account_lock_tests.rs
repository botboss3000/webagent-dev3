//! Account-locks R1 test 0: one requester makes the same protected call at once in chats of
//! two owners. The repeat check reads the requester's ledger and then writes it
//! (`prepare_with`), so the step lock must cover the requester, not only the chat's owner:
//! with the real lock the second call waits and is then held as a repeat of the first; with
//! only the owners locked both would be inside the check at the same time.
use super::*;
use std::{sync::Arc, time::Duration};
use webagent_abilities::tool_definitions::{DuplicateProtection, Window};
#[allow(unused_imports)]
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore};
#[allow(unused_imports)]
use webagent_chat_host_storage::SharedChatStore;
use webagent_store_host::actions_ledger::prepare_with;

const TOOL: &str = "account_lock_test_tool";
const WAIT: Duration = Duration::from_millis(100);

/// A second account, on another stripe than the fixture's own (so owner-only locks would
/// not serialize them), and its chat with the shared agent.
async fn other_owner(app: &App) -> (String, App, String) {
    let own = webagent_gate::stripe(app.store.current_user_id());
    let mut user = String::new();
    for n in 0..20 {
        let created = app
            .store
            .create_user_account(&format!("lock_owner_{n}"), "fixture-only-password-hash")
            .await
            .unwrap();
        user = created["user_id"].as_str().unwrap().to_owned();
        if webagent_gate::stripe(&user) != own {
            break;
        }
    }
    assert_ne!(
        webagent_gate::stripe(&user),
        own,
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
    let sid = conversation(&other).await;
    (user, other, sid)
}

/// A run of `requester` in chat `sid` with one pending call.
fn call(sid: &str, requester: &str) -> Value {
    json!({"id": uuid(), "session_id": sid, "agent_id": "shared_default",
        "requester_user_id": requester, "pending": {"id": uuid()}})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_requesters_call_in_two_owners_chats_is_held_as_a_repeat() {
    let (_root, mut app) = fixture().await;
    app.gate = Arc::new(webagent_gate::Gate::with_step_parallelism(4));
    let requester = app.store.current_user_id().to_owned();
    let own_chat = conversation(&app).await;
    let (other_id, other, other_chat) = other_owner(&app).await;
    for window in [Window::Consecutive, Window::Seconds(3600)] {
        let args = json!({"target": format!("{window:?}")});
        // A saved run of `requester` in the other owner's chat: its step hold is worked out
        // by the runtime (`step_hold`), from the run's own requester.
        // A new chat each round: a chat queues one run at a time.
        let other_chat = if window == Window::Consecutive {
            other_chat.clone()
        } else {
            conversation(&other).await
        };
        let run_id = queued(&other, &other_chat).await;
        let mut other_run = other.run(&run_id).await.unwrap();
        other_run["requester_user_id"] = json!(requester);
        other_run["pending"] = json!({"id": uuid()});
        other.save(&mut other_run).await.unwrap();

        // Owner-only locking would let both calls into the check at once: this is the
        // overlap that let each miss the other.
        let held = app.gate.lock_step(&requester, &requester).await;
        let entered = {
            let gate = app.gate.clone();
            let other_id = other_id.clone();
            tokio::spawn(async move { drop(gate.lock_step(&other_id, &other_id).await) })
        };
        tokio::time::timeout(Duration::from_secs(5), entered)
            .await
            .expect("owner-only locks overlap")
            .unwrap();

        // The runtime's lock (owner and requester): the second call waits for the first.
        let first_run = call(&own_chat, &requester);
        let second = {
            let (other, args) = (other.clone(), args.clone());
            let (run_id, run) = (run_id.clone(), other_run.clone());
            tokio::spawn(async move {
                let engine = other.engine();
                let _hold = engine.step_hold(&run_id).await;
                let pending = run["pending"]["id"].as_str().unwrap().to_owned();
                prepare_with(
                    &other.store,
                    &run,
                    TOOL,
                    &args,
                    &pending,
                    &json!({}),
                    rule_of(window),
                )
                .await
                .unwrap()
                .unwrap()
            })
        };
        let mut second = std::pin::pin!(second);
        assert!(
            tokio::time::timeout(WAIT, &mut second).await.is_err(),
            "{window:?}: the second call entered while the first held the requester"
        );
        let pending = first_run["pending"]["id"].as_str().unwrap().to_owned();
        let first = prepare_with(
            &app.store,
            &first_run,
            TOOL,
            &args,
            &pending,
            &json!({}),
            rule_of(window),
        )
        .await
        .unwrap()
        .unwrap();
        drop(held);
        let second = second.await.unwrap();
        assert_eq!(second["kind"], "duplicate", "{window:?}: {second}");
        assert_eq!(second["action"]["id"], first["action"]["id"], "{window:?}");
    }
}

/// The test rule for `window`, owned by the spawned task.
fn rule_of(window: Window) -> Option<(Option<&'static DuplicateProtection>, bool)> {
    let protection: &'static DuplicateProtection = Box::leak(Box::new(DuplicateProtection {
        key: vec!["target".into()],
        window,
    }));
    Some((Some(protection), false))
}
