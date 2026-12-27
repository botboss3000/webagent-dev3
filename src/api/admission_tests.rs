//! Message admissions under the shared gate (admission-lock design G1-G3, tests 1-7 and 9):
//! the limits hold when several accounts' admissions run at once, admissions of one account
//! stay one at a time and in order, an exclusive holder keeps them out, a slot left by a
//! failed admission is reused or given back, and an admission takes no exclusive hold of its
//! own. Admissions at once go through the real router with signed-in accounts. Each test has
//! its own app (and so its own gate and stripes); waits are only ever asserted to block,
//! never to finish in time.
use super::*;
use crate::runtime_tests::fixture;
use crate::store::participation::ParticipationStoreExt;
use crate::store::session::FollowupQueueStoreExt;
use crate::store::StoreRootExt;
use axum::{body::Body, http::Request};
use std::time::Duration;
use tower::ServiceExt;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_access_host_storage::CapabilityStore;

const SHORT: Duration = Duration::from_millis(20);

/// A new named chat (an unnamed creation would return the caller's untouched draft).
async fn session(app: &App) -> String {
    create_session(
        State(app.clone()),
        Json(json!({"client_request_id":uuid(),"title":"Test chat"})),
    )
    .await
    .unwrap()
    .0["id"]
        .as_str()
        .unwrap()
        .into()
}

fn message(text: &str) -> Value {
    json!({"text":text,"client_message_id":uuid()})
}

/// Admits one message to each of `chats` new chats, all at once when `together`, else one
/// after another; returns how many were admitted and every refusal's reason.
async fn admit_to_new_chats(chats: usize, together: bool) -> (usize, Vec<String>) {
    let (_root, app) = fixture().await;
    app.runtime.write().await.scheduler.max_unresolved_runs = 2;
    let mut sids = Vec::new();
    for _ in 0..chats {
        sids.push(session(&app).await);
    }
    let sends = sids
        .iter()
        .map(|sid| chat::send_message(app.clone(), sid.clone(), message("Hello")));
    let results = if together {
        futures_util::future::join_all(sends).await
    } else {
        let mut results = Vec::new();
        for send in sends {
            results.push(send.await);
        }
        results
    };
    let admitted = results.iter().filter(|result| result.is_ok()).count();
    let refused = results
        .into_iter()
        .filter_map(Result::err)
        .map(|error| error.1)
        .collect();
    (admitted, refused)
}

/// Test 2: "Run queue is full" counts the owner account's runs and then admits; admissions of
/// one account at once still admit exactly as many as one after another.
#[tokio::test]
async fn the_run_queue_limit_holds_for_admissions_at_once() {
    let (alone, refused_alone) = admit_to_new_chats(4, false).await;
    let (together, refused_together) = admit_to_new_chats(4, true).await;
    assert!(alone <= 2, "{alone} admitted past a queue of 2");
    assert_eq!(together, alone, "{refused_together:?}");
    assert_eq!(refused_together.len(), refused_alone.len());
    for reason in &refused_together {
        assert!(
            ["Run queue is full", "Account run limit reached"].contains(&reason.as_str()),
            "{reason}"
        );
    }
}

/// Test 5: two messages to one chat keep their arrival order: the first takes the run, the
/// second queues behind it.
#[tokio::test]
async fn two_messages_to_one_chat_keep_their_order() {
    let (_root, app) = fixture().await;
    let sid = session(&app).await;
    let owner = app.store.current_user_id().to_owned();
    let held = app.gate.accounts(&owner, &owner).await;
    let mut first = Box::pin(chat::send_message(
        app.clone(),
        sid.clone(),
        message("first"),
    ));
    while app.gate.accounts_waiting() < 1 {
        assert!(tokio::time::timeout(SHORT, &mut first).await.is_err());
    }
    let mut second = Box::pin(chat::send_message(
        app.clone(),
        sid.clone(),
        message("second"),
    ));
    while app.gate.accounts_waiting() < 2 {
        assert!(tokio::time::timeout(SHORT, &mut second).await.is_err());
    }
    drop(held);
    let (first, second) = tokio::join!(first, second);
    let (_, Json(first)) = first.unwrap();
    let (_, Json(second)) = second.unwrap();
    assert!(first["run_id"].is_string(), "{first}");
    assert!(second["run_id"].is_null(), "{second}");
}

/// Test 6: while an exclusive holder (as chat deletion or a settings writer) holds the gate,
/// an admission waits, and it decides on what the holder wrote.
#[tokio::test]
async fn an_exclusive_holder_keeps_admissions_out() {
    let (_root, app) = fixture().await;
    let sid = session(&app).await;
    let held = app.gate.lock().await;
    let mut sent = Box::pin(chat::send_message(app.clone(), sid, message("Hello")));
    assert!(tokio::time::timeout(SHORT, &mut sent).await.is_err());
    app.store
        .put("control", &json!({"shutoff":true}))
        .await
        .unwrap();
    drop(held);
    let error = sent.await.unwrap_err();
    assert_eq!(error.1, "Global shutoff is active");
}

/// Test 9: an admission, a queued follow-up and a panel-free resend take no exclusive hold of
/// the gate they hold shared (one would wait for itself).
#[tokio::test]
async fn admissions_take_no_exclusive_hold() {
    let (_root, app) = fixture().await;
    let sid = session(&app).await;
    let before = app.gate.exclusive_count();
    let text = message("first");
    let _ = chat::send_message(app.clone(), sid.clone(), text.clone())
        .await
        .unwrap();
    // The same message again (its receipt) and a second one behind the first's run.
    let _ = chat::send_message(app.clone(), sid.clone(), text)
        .await
        .unwrap();
    let _ = chat::send_message(app.clone(), sid, message("second"))
        .await
        .unwrap();
    assert_eq!(app.gate.exclusive_count(), before);
}

/// A signed-in caller of the router.
struct Caller {
    id: String,
    token: String,
    csrf: String,
}

async fn sign_in(app: &App, id: &str, generation: Value) -> Caller {
    let (token, csrf) = (uuid(), uuid());
    app.store
        .put(
            &format!("auth:{}", crate::digest(&json!(token))),
            &json!({"user_id":id,"generation":generation,"csrf":csrf,"expires":crate::now()+3600}),
        )
        .await
        .unwrap();
    Caller {
        id: id.to_owned(),
        token,
        csrf,
    }
}

async fn administrator(app: &App) -> Caller {
    sign_in(app, "admin", json!("fixture-generation")).await
}

/// A new ordinary account on the full tier, a member of the default agent.
async fn member(app: &App, name: &str) -> Caller {
    let account = app
        .store
        .create_user_account(name, "fixture-only-password-hash")
        .await
        .unwrap();
    let id = account["user_id"].as_str().unwrap().to_owned();
    app.store
        .update_account_access(
            &id,
            1,
            crate::access::AccountStatus::Active,
            app.store.full_user_tier().await,
        )
        .await
        .unwrap();
    app.store
        .set_agent_membership(
            &id,
            "shared_default",
            crate::access::Relationship::Member,
            0,
        )
        .await
        .unwrap();
    let generation = app.store.account_by_id(&id).await.unwrap().unwrap()["generation"].clone();
    sign_in(app, &id, generation).await
}

async fn call(
    app: &App,
    caller: &Caller,
    method: &str,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .header("cookie", format!("v3_session={}", caller.token))
        .header("x-csrf-token", &caller.csrf)
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = crate::router(app.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn new_chat(app: &App, caller: &Caller) -> String {
    let (status, chat) = call(
        app,
        caller,
        "POST",
        "/api/v3/sessions",
        json!({"client_request_id":uuid(),"agent_id":"shared_default","title":"Test chat"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{chat}");
    chat["id"].as_str().unwrap().to_owned()
}

async fn say(
    app: &App,
    caller: &Caller,
    sid: &str,
    client_message_id: &str,
) -> (StatusCode, Value) {
    call(
        app,
        caller,
        "POST",
        &format!("/api/v3/sessions/{sid}/messages"),
        json!({"client_message_id":client_message_id,"text":"Hello"}),
    )
    .await
}

/// Room for the runs and chats a test makes on every tier, so only the limit under test binds.
fn roomy_tiers(app: &App, run_limits: Option<Value>) {
    let mut policy = app.store.read_access_policy().unwrap();
    for tier in policy["tiers"].as_object_mut().unwrap().values_mut() {
        tier["max_active_runs"] = json!(20);
        tier["max_sessions"] = json!(50);
    }
    if let Some(limits) = run_limits {
        policy["run_limits"] = limits;
    }
    policy["revision"] = json!(policy["revision"].as_u64().unwrap_or(0) + 1);
    app.store.write_access_policy(&policy).unwrap();
}

/// The run record `rid` in `caller`'s account.
async fn run_of(app: &App, caller: &Caller, rid: &str) -> Value {
    app.store
        .for_user(&caller.id)
        .await
        .unwrap()
        .get(&format!("run:{rid}"))
        .await
        .unwrap()
        .unwrap()
}

/// Slots `owner` holds now.
async fn held(app: &App, owner: &Caller) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM requester_run_slots WHERE owner_id=? AND released=0")
        .bind(&owner.id)
        .fetch_one(&app.store.app_pool)
        .await
        .unwrap()
}

fn capacity(ceiling: usize) -> webagent_engine::ports::Capacity {
    webagent_engine::ports::Capacity { ceiling }
}

/// Test 1: six ordinary accounts send at once to an agent that runs at most five at once (the
/// built-in cap, half the ceiling of 10): all six are admitted (the cap queues, it does not
/// refuse), five start, and the sixth starts once one of them ends.
#[tokio::test]
async fn the_sixth_of_six_admitted_at_once_waits_for_a_place() {
    let (_root, app) = fixture().await;
    roomy_tiers(&app, None);
    let mut people = Vec::new();
    for n in 0..6 {
        let caller = member(&app, &format!("six-{n}")).await;
        let sid = new_chat(&app, &caller).await;
        people.push((caller, sid));
    }
    let sent = futures_util::future::join_all(
        people
            .iter()
            .map(|(caller, sid)| say(&app, caller, sid, "at-once")),
    )
    .await;
    let mut runs = Vec::new();
    for ((caller, _), (status, body)) in people.iter().zip(&sent) {
        assert_eq!(*status, StatusCode::ACCEPTED, "{body}");
        let rid = body["run_id"].as_str().unwrap().to_owned();
        runs.push((caller, run_of(&app, caller, &rid).await, rid));
    }
    let mut started = Vec::new();
    let mut waiting = Vec::new();
    for (caller, run, rid) in &runs {
        let owner = app.store.for_user(&caller.id).await.unwrap();
        if owner
            .requester_claim_ready_within(run, "loop-test", capacity(10))
            .await
            .unwrap()
        {
            started.push((owner, run.clone(), rid.clone()));
        } else {
            waiting.push((owner, run.clone()));
        }
    }
    assert_eq!(started.len(), 5);
    assert_eq!(waiting.len(), 1);
    // One of the five ends: its run finishes and its loop gives its place back.
    let (ended_owner, ended_run, ended) = &started[0];
    let mut finished = ended_run.clone();
    finished["status"] = json!("completed");
    ended_owner
        .put(&format!("run:{ended}"), &finished)
        .await
        .unwrap();
    app.store.release_run_place(ended).await.unwrap();
    // The loop's writer runs a full pass after a run finishes (admission-lock R5: a claim no
    // longer runs one itself).
    app.store.reconcile_requester_slots().await.unwrap();
    let (owner, run) = &waiting[0];
    assert!(owner
        .requester_claim_ready_within(run, "loop-test", capacity(10))
        .await
        .unwrap());
}

/// Test 3: with 9 of 10 places taken by ordinary runs, an ordinary and an administrator's
/// message admitted at once: the administrator's run takes the reserved place, the ordinary
/// one waits.
#[tokio::test]
async fn the_administrators_reserved_place_holds_for_admissions_at_once() {
    let (_root, app) = fixture().await;
    roomy_tiers(&app, Some(json!({"max_active_runs_per_agent":100})));
    let admin = administrator(&app).await;
    let person = member(&app, "ordinary").await;
    let (admin_chat, person_chat) = (new_chat(&app, &admin).await, new_chat(&app, &person).await);
    let ((admin_status, admin_sent), (person_status, person_sent)) = tokio::join!(
        say(&app, &admin, &admin_chat, "admin-at-once"),
        say(&app, &person, &person_chat, "person-at-once")
    );
    assert_eq!(admin_status, StatusCode::ACCEPTED, "{admin_sent}");
    assert_eq!(person_status, StatusCode::ACCEPTED, "{person_sent}");
    for i in 0..9 {
        sqlx::query("INSERT OR REPLACE INTO running_runs VALUES(?,1,'other-loop',0,0)")
            .bind(format!("going-{i}"))
            .execute(&app.store.app_pool)
            .await
            .unwrap();
    }
    let person_run = run_of(&app, &person, person_sent["run_id"].as_str().unwrap()).await;
    let admin_run = run_of(&app, &admin, admin_sent["run_id"].as_str().unwrap()).await;
    assert!(!app
        .store
        .for_user(&person.id)
        .await
        .unwrap()
        .requester_claim_ready_within(&person_run, "loop-test", capacity(10))
        .await
        .unwrap());
    assert!(app
        .store
        .requester_claim_ready_within(&admin_run, "loop-test", capacity(10))
        .await
        .unwrap());
}

/// Test 4: a member whose level allows 3 messages a day sends 6 at once to 6 chats: exactly 3
/// are admitted and recorded, the other 3 are refused.
#[tokio::test]
async fn a_members_daily_messages_hold_for_messages_at_once() {
    let (_root, app) = fixture().await;
    roomy_tiers(&app, None);
    app.runtime.write().await.scheduler.max_unresolved_runs = 50;
    let levels = app.store.capability_levels("shared_default").await.unwrap();
    let mut level = levels.levels["member"].clone();
    level.daily_turns = Some(3);
    level.runs_at_once = Some(10);
    app.store
        .save_capability_level("shared_default", level, levels.revision)
        .await
        .unwrap();
    let person = member(&app, "daily").await;
    let mut chats = Vec::new();
    for _ in 0..6 {
        chats.push(new_chat(&app, &person).await);
    }
    let sent = futures_util::future::join_all(
        chats
            .iter()
            .map(|sid| say(&app, &person, sid, "daily-at-once")),
    )
    .await;
    let admitted = sent
        .iter()
        .filter(|(status, _)| *status == StatusCode::ACCEPTED)
        .count();
    let refused = sent
        .iter()
        .filter(|(status, _)| *status == StatusCode::FORBIDDEN)
        .count();
    assert_eq!((admitted, refused), (3, 3), "{sent:?}");
    let turns: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key>='turn:shared_default:' AND key<'turn:shared_default;'")
            .fetch_one(&app.store.for_user(&person.id).await.unwrap().pool)
            .await
            .unwrap();
    assert_eq!(turns, 3);
}

/// The person's answer to a request of the agent reaches it when they have no messages left,
/// without counting as one; another background notice waits, as before.
#[tokio::test]
async fn an_answered_request_is_delivered_without_messages_left() {
    let (_root, app) = fixture().await;
    roomy_tiers(&app, None);
    let levels = app.store.capability_levels("shared_default").await.unwrap();
    let mut level = levels.levels["member"].clone();
    level.daily_turns = Some(1);
    app.store
        .save_capability_level("shared_default", level, levels.revision)
        .await
        .unwrap();
    let person = member(&app, "answers").await;
    let sid = new_chat(&app, &person).await;
    let mut view = app.clone();
    view.store = app.store.for_user(&person.id).await.unwrap();
    view.chat_actor = Some(person.id.clone());
    view.chat_access = None;
    crate::api::agent_members::record_turn(&view, "shared_default", "used-up")
        .await
        .unwrap();
    let other = format!("background_notice:{sid}:other");
    view.store
        .put(
            &other,
            &json!({"source":"tool","title":"python","status":"success","task_id":"bg_1",
                "reply":"ok","key":other,"event_key":"other","session_id":sid,"created_at":1}),
        )
        .await
        .unwrap();
    crate::session_messaging::deliver_notices(&view)
        .await
        .unwrap();
    assert!(view.store.get(&other).await.unwrap().is_some());

    let state = json!({"destination":"credential","request_id":"a","credential_name":"example",
        "run_id":"run-a","actor_id":person.id});
    webagent_person_requests::open_panel(&view.store, &sid, &state)
        .await
        .unwrap();
    let outcome = webagent_person_requests::Outcome::Closed;
    assert!(
        webagent_person_requests::close_panel(&view.store, &sid, "a", &outcome)
            .await
            .unwrap()
    );
    for _ in 0..2 {
        crate::session_messaging::deliver_notices(&view)
            .await
            .unwrap();
    }
    let queue = view.store.followup_queue(&sid).await.unwrap();
    let entries = queue["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{queue}");
    assert_eq!(entries[0]["asked_by_runs"], json!(["run-a"]));
    assert!(entries[0]["resumes_run"].is_null());
    // The other notice still waits: the answer does not take it past the limit.
    assert!(view.store.get(&other).await.unwrap().is_some());
    let text = entries[0]["context_content"].as_str().unwrap();
    assert!(!text.contains("answer to your request"));
    assert!(text.contains("closed the request for credential example"));
    let turns = view.store.count("turn:shared_default:").await.unwrap();
    assert_eq!(turns, 1, "the answer is not a message");
}

/// Test 7: one of four admissions at once fails after its slot is reserved (the account write
/// rolls back, the slot stays): a retry with the same message id reuses that slot, and a slot
/// never retried is given back by the left-behind sweep, only that one.
#[tokio::test]
async fn a_slot_left_by_a_failed_admission_is_reused_or_given_back() {
    let (_root, app) = fixture().await;
    roomy_tiers(&app, None);
    app.runtime.write().await.scheduler.max_unresolved_runs = 50;
    let admin = administrator(&app).await;
    let mut chats = Vec::new();
    for _ in 0..4 {
        chats.push(new_chat(&app, &admin).await);
    }
    // Chat 1 is retried, chat 2 is left behind.
    for sid in &chats[1..3] {
        crate::store::participation::FAIL_AFTER_RESERVE
            .lock()
            .unwrap()
            .insert(sid.clone());
    }
    let sent =
        futures_util::future::join_all(chats.iter().map(|sid| say(&app, &admin, sid, "w2"))).await;
    let statuses: Vec<_> = sent.iter().map(|(status, _)| *status).collect();
    assert_eq!(statuses[0], StatusCode::ACCEPTED);
    assert_ne!(statuses[1], StatusCode::ACCEPTED);
    assert_ne!(statuses[2], StatusCode::ACCEPTED);
    assert_eq!(statuses[3], StatusCode::ACCEPTED);
    assert_eq!(
        held(&app, &admin).await,
        4,
        "the failed admissions' slots stay held"
    );
    let (status, retried) = say(&app, &admin, &chats[1], "w2").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{retried}");
    assert_eq!(held(&app, &admin).await, 4, "the retry reused its slot");
    let freed = app
        .store
        .release_left_behind_slots(crate::now() as i64 + 601)
        .await
        .unwrap();
    assert_eq!(freed, 1);
    assert_eq!(held(&app, &admin).await, 3);
}

/// Turn records of the default agent in the administrator's own database.
async fn admin_turns(app: &App) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT key FROM docs WHERE key>='turn:shared_default:' AND key<'turn:shared_default;'",
    )
    .fetch_all(&app.store.pool)
    .await
    .unwrap()
}

/// R3 (design G5): an answer whose panel changed after the admission read it is refused in
/// the admission's own transaction, and nothing of it is written; the turn record written
/// with a message commits or rolls back with it.
#[tokio::test]
async fn a_panel_answer_is_checked_again_in_the_admission_transaction() {
    let (_root, app) = fixture().await;
    let sid = session(&app).await;
    let key = format!("base_component:{sid}:panel-1");
    let open = |revision: u64| {
        json!({"session_id":sid,"revision":revision,
            "artifact":{"authority":"user_reply","lifecycle":{}}})
    };
    let answered = |revision: u64| {
        json!({"session_id":sid,"revision":revision,
            "artifact":{"authority":"user_reply","lifecycle":{"user_state":"answered"}}})
    };
    let admit = |turn: &str| {
        let message = json!({"role":"user","content":"Yes","run_id":uuid(),"author_id":"admin"});
        let docs = vec![
            (key.clone(), answered(2)),
            agent_members::turn_record("shared_default", turn),
        ];
        let store = app.store.clone();
        let sid = sid.clone();
        async move {
            store
                .admit_shared_message(docs, &sid, "human_message", &message)
                .await
        }
    };
    // Redrawn by the loop after the admission read revision 1: refused, nothing written.
    app.store.put(&key, &open(2)).await.unwrap();
    let error = admit("redrawn").await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "Panel changed; reload it before answering"
    );
    // Answered meanwhile: refused.
    app.store.put(&key, &answered(2)).await.unwrap();
    let error = admit("answered").await.unwrap_err();
    assert_eq!(error.to_string(), "Panel already answered");
    assert!(
        admin_turns(&app).await.is_empty(),
        "refused answers record no turn"
    );
    // Unchanged since the read: the answer and its turn record commit together.
    app.store.put(&key, &open(1)).await.unwrap();
    admit("kept").await.unwrap();
    let stored = app.store.get(&key).await.unwrap().unwrap();
    assert_eq!(stored["artifact"]["lifecycle"]["user_state"], "answered");
    assert_eq!(admin_turns(&app).await.len(), 1);
}

/// R3 (design G5): a message sent by the chat's owner is counted once (recorded in its
/// transaction, found again after it), and recording still prunes records past 31 days.
#[tokio::test]
async fn an_owners_message_is_counted_once_and_old_counts_are_pruned() {
    let (_root, app) = fixture().await;
    let sid = session(&app).await;
    let old = format!(
        "turn:shared_default:{:012}:old-message",
        crate::now() - 40 * 86_400
    );
    app.store.put(&old, &json!(0)).await.unwrap();
    let _ = chat::send_message(app.clone(), sid, message("Hello"))
        .await
        .unwrap();
    let turns = admin_turns(&app).await;
    assert_eq!(turns.len(), 1, "{turns:?}");
    assert_ne!(turns[0], old);
}

/// R4: the chat snapshot takes the gate shared: it runs while an admission or another
/// snapshot holds the gate, and an exclusive holder (as chat deletion) still keeps it out.
#[tokio::test]
async fn a_snapshot_shares_the_gate_and_an_exclusive_holder_keeps_it_out() {
    let (_root, app) = fixture().await;
    let sid = session(&app).await;
    let take = || snapshot(State(app.clone()), Path(sid.clone()));
    let before = app.gate.exclusive_count();
    // The holds are taken in tasks of their own: this task asking while holding would trip
    // the gate's re-take check (debug builds).
    let hold = |exclusive: bool| {
        let app = app.clone();
        let (taken, is_taken) = tokio::sync::oneshot::channel::<()>();
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            if exclusive {
                let _held = app.gate.lock().await;
                let _ = taken.send(());
                let _ = released.await;
            } else {
                let _held = app.gate.shared().await;
                let _ = taken.send(());
                let _ = released.await;
            }
        });
        (is_taken, release, task)
    };
    // An admission (or another snapshot) holds the gate shared: the snapshot still runs.
    let (is_taken, release, admitting) = hold(false);
    is_taken.await.unwrap();
    let (first, second) = tokio::join!(take(), take());
    let _ = first.unwrap();
    let _ = second.unwrap();
    let _ = release.send(());
    admitting.await.unwrap();
    // An exclusive holder keeps it out until it lets go.
    let (is_taken, release, held) = hold(true);
    is_taken.await.unwrap();
    let mut waiting = Box::pin(take());
    assert!(tokio::time::timeout(SHORT, &mut waiting).await.is_err());
    let _ = release.send(());
    held.await.unwrap();
    let _ = waiting.await.unwrap();
    assert_eq!(
        app.gate.exclusive_count(),
        before + 1,
        "the snapshots took no exclusive hold"
    );
}

/// Observer audit rows of chat `sid`.
async fn audit_rows(app: &App, sid: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM shared_observation_audit WHERE session_id=?")
        .bind(sid)
        .fetch_one(&app.store.app_pool)
        .await
        .unwrap_or(0)
}

/// R4: an observer's snapshot still records exactly one audit row, also when two run at once.
#[tokio::test]
async fn an_observers_snapshot_is_audited_once_under_the_shared_gate() {
    let (_root, app) = fixture().await;
    let sid = session(&app).await;
    let mut observer = app.clone();
    observer.chat_access = Some(crate::shared_chat::SessionAccess {
        actor_id: "admin".into(),
        owner_id: app.store.current_user_id().into(),
        session_id: sid.clone(),
        agent_id: "shared_default".into(),
        kind: crate::shared_chat::AccessKind::Observer,
        viewer: webagent_chat::controls::Viewer::level("operator"),
        history: webagent_access::chat_people::HistoryFrom::Whole,
    });
    let take = || snapshot(State(observer.clone()), Path(sid.clone()));
    let _ = take().await.unwrap();
    assert_eq!(audit_rows(&app, &sid).await, 1);
    let (first, second) = tokio::join!(take(), take());
    let _ = first.unwrap();
    let _ = second.unwrap();
    assert_eq!(audit_rows(&app, &sid).await, 3);
}

/// R4: with a since-cursor, a message admitted while a snapshot runs is never skipped: it is in
/// that snapshot, or in the next poll from the cursor that snapshot returned (the cursor is
/// read in the same read transaction as the rows).
#[tokio::test]
async fn a_message_admitted_during_a_snapshot_is_in_it_or_the_next_poll() {
    use axum::extract::Query;
    let (_root, app) = fixture().await;
    let sid = session(&app).await;
    let poll = |since: i64| {
        let (app, sid) = (app.clone(), sid.clone());
        async move {
            let revision = app.store.get(&key("session", &sid)).await.unwrap().unwrap()
                ["history_revision"]
                .as_u64()
                .unwrap_or(0);
            let args = SnapshotArgs {
                since: Some(since),
                history_revision: Some(revision),
                ..SnapshotArgs::default()
            };
            snapshot_query(State(app), Path(sid), Query(args))
                .await
                .unwrap()
                .0
        }
    };
    let texts = |body: &Value| -> Vec<String> {
        body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["role"] == "user")
            .map(|item| item["content"].as_str().unwrap_or("").to_owned())
            .collect()
    };
    let mut since = poll(0).await["last_seq"].as_i64().unwrap();
    for n in 0..5 {
        let text = format!("during snapshot {n}");
        let (during, sent) = tokio::join!(
            poll(since),
            chat::send_message(app.clone(), sid.clone(), message(&text))
        );
        let _ = sent.unwrap();
        let after = poll(during["last_seq"].as_i64().unwrap()).await;
        assert!(
            texts(&during).contains(&text) || texts(&after).contains(&text),
            "{text} skipped: {during} / {after}"
        );
        since = after["last_seq"].as_i64().unwrap();
    }
}

/// The run-queue ceiling counts live runs only: stopped runs in other chats do not lock the
/// account out of a new chat (before, they filled the count and the message was refused
/// "Run queue is full"), while the same number of queued runs still does.
#[tokio::test]
async fn run_queue_ceiling_counts_live_runs_only() {
    let (_root, app) = fixture().await;
    app.runtime.write().await.scheduler.max_unresolved_runs = 2;
    for i in 0..3 {
        let mut run = json!({"id":format!("stopped{i}"),"session_id":session(&app).await,
            "agent_id":"shared_default","status":"stopped"});
        app.save_override(&mut run).await.unwrap();
    }
    let sid = session(&app).await;
    chat::send_message(app.clone(), sid, message("Hello"))
        .await
        .expect("stopped runs do not count toward the run queue");
    let other = session(&app).await;
    let mut run = json!({"id":"queued-other","session_id":other,
        "agent_id":"shared_default","status":"queued"});
    app.save_override(&mut run).await.unwrap();
    let sid = session(&app).await;
    let refused = chat::send_message(app.clone(), sid, message("Hello"))
        .await
        .expect_err("two live runs reach the ceiling of 2");
    assert!(
        ["Run queue is full", "Account run limit reached"].contains(&refused.1.as_str()),
        "{}",
        refused.1
    );
}
