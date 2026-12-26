//! Runtime acceptance tests: A2A call-backs, from the check of an address to the final answer
//! (docs/outside-agents/protocols.md, section 8).
use super::outside_a2a_tests::{ask_person, finish, message, origin, words, Outside};
use super::*;
use crate::api::outside_port::Chats;
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;
use webagent_outside_agents::{EndReason, Way};
use webagent_outside_protocols::service;

const URL: &str = "https://receiver.example/hook";
const KEY: [u8; 32] = [7; 32];

fn token() -> String {
    format!("whsec_{}", STANDARD.encode(KEY))
}

fn config(task: &Value) -> Value {
    json!({"taskId":task["id"],"url":URL,"token":token()})
}

/// Start the sender, as the API process does.
fn sender(outside: &Outside) {
    tokio::spawn(service(outside.app.clone(), &Chats, outside.net, origin));
}

/// Wait until `found` gives something.
async fn until<T>(what: &str, mut found: impl FnMut() -> Option<T>) -> T {
    for _ in 0..300 {
        if let Some(found) = found() {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("never: {what}");
}

/// The first message that told `state`.
async fn told(outside: &Outside, state: &str) -> Value {
    let find = || {
        let told = outside.net.told();
        told.into_iter()
            .find(|told| told["task"]["status"]["state"] == state)
    };
    until(state, find).await["task"].clone()
}

async fn count(outside: &Outside, query: &str) -> i64 {
    let pool = &outside.app.store.app_pool;
    sqlx::query_scalar(query).fetch_one(pool).await.unwrap()
}

/// Wait until `query` counts one row.
async fn stored(outside: &Outside, query: &str) {
    for _ in 0..300 {
        if count(outside, query).await == 1 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("never: {query}");
}

async fn change(outside: &Outside, change: &str) {
    let pool = &outside.app.store.app_pool;
    sqlx::query(change).execute(pool).await.unwrap();
}

const CONFIGS: &str = "SELECT COUNT(*) FROM outside_callback";

#[tokio::test]
async fn a_checked_address_gets_the_final_answer_signed() {
    let outside = Outside::new().await;
    let task = outside.send("m-1", json!([{"text":"Hello"}])).await;
    let mut wanted = config(&task);
    let secret = concat!("fixture", "-credentials");
    wanted["authentication"] = json!({"scheme":"Bearer","credentials":secret});
    let made = outside.done("CreateTaskPushNotificationConfig", wanted.clone());
    let made = made.await;
    let shown = json!({"taskId":task["id"],"id":made["id"],"url":URL,
        "authentication":{"scheme":"Bearer"}});
    assert_eq!(made, shown, "no key and no credentials");

    // The same again changes nothing, and the address is not asked twice in a day.
    let again = outside.done("CreateTaskPushNotificationConfig", wanted);
    assert_eq!(again.await, made);
    assert_eq!(outside.net.asked().len(), 1);
    let named = json!({"taskId":task["id"],"id":made["id"]});
    let one = outside.done("GetTaskPushNotificationConfig", named.clone());
    assert_eq!(one.await, made);
    let all = outside.done("ListTaskPushNotificationConfigs", named).await;
    assert_eq!(all, json!({"configs":[made],"nextPageToken":""}));
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT sealed FROM outside_callback")
        .fetch_one(&outside.app.store.app_pool)
        .await
        .unwrap();
    let sealed = String::from_utf8_lossy(&sealed);
    assert!(!sealed.contains("receiver.example") && !sealed.contains(secret));

    sender(&outside);
    finish(&outside.app, &outside.run_of(&task).await).await;
    let ended = told(&outside, "TASK_STATE_COMPLETED").await;
    assert_eq!(ended["id"], task["id"]);
    assert_eq!(ended["artifacts"][0]["parts"][0]["text"], "Forty-two.");
    let delivered = "SELECT COUNT(*) FROM outside_delivery WHERE status='delivered' \
                     AND event_key LIKE 'completed:%'";
    stored(&outside, delivered).await;

    for (url, headers, body) in outside.net.seen.lock().unwrap().iter() {
        assert_eq!(url, URL);
        let text = |name: &str| headers[name].to_str().unwrap().to_owned();
        let mut signed = format!("{}.{}.", text("webhook-id"), text("webhook-timestamp"));
        signed.push_str(std::str::from_utf8(body).unwrap());
        let signature = webagent_accounts::hmac_sha256(&KEY, signed.as_bytes());
        let signature = format!("v1,{}", STANDARD.encode(signature));
        assert_eq!(text("webhook-signature"), signature);
        assert_eq!(text("authorization"), format!("Bearer {secret}"));
        assert_eq!(text("content-type"), "application/a2a+json");
        let everything = format!("{headers:?}{}", String::from_utf8_lossy(body));
        assert!(!everything.contains(&STANDARD.encode(KEY)));
    }
}

#[tokio::test]
async fn an_address_that_does_not_return_the_code_gets_nothing() {
    let outside = Outside::new().await;
    let task = outside.send("m-1", json!([{"text":"Hello"}])).await;
    // It repeats the whole message instead of the code alone.
    outside.net.returns.store(false, SeqCst);
    let refused = outside.call("CreateTaskPushNotificationConfig", config(&task));
    let refused = refused.await["error"].clone();
    assert_eq!(refused["code"], -32602);
    let info = &refused["data"][0];
    assert_eq!(info["reason"], "CALLBACK_NOT_CONFIRMED");
    assert_eq!(info["metadata"], json!({"category":"challenge_failed"}));

    // With a message, too, and then the message starts nothing.
    let mut hello = message("m-2", json!([{"text":"Hello"}]));
    let mut inline = config(&task);
    inline["taskId"] = Value::Null;
    hello["configuration"]["taskPushNotificationConfig"] = inline;
    let (_, reason) = outside.refused("SendMessage", hello).await;
    assert_eq!(reason, "CALLBACK_NOT_CONFIRMED");
    assert_eq!(count(&outside, "SELECT COUNT(*) FROM outside_ask").await, 1);
    assert_eq!(count(&outside, CONFIGS).await, 0);

    // Five checks a minute, whatever comes of them.
    for _ in 2..5 {
        outside
            .refused("CreateTaskPushNotificationConfig", config(&task))
            .await;
    }
    let sixth = config(&task);
    let sent = outside.sent("CreateTaskPushNotificationConfig", &sixth);
    assert_eq!(sent.await.0, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(outside.net.asked().len(), 5);

    sender(&outside);
    finish(&outside.app, &outside.run_of(&task).await).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(outside.net.told(), Vec::<Value>::new());
}

#[tokio::test]
async fn call_backs_belong_to_a_live_task_of_the_caller_and_there_are_five_at_most() {
    let outside = Outside::new().await;
    let task = outside.send("m-1", json!([{"text":"Hello"}])).await;
    let mut wanted = config(&task);
    for id in ["a", "b", "c", "d", "e"] {
        wanted["id"] = json!(id);
        let made = outside.done("CreateTaskPushNotificationConfig", wanted.clone());
        assert_eq!(made.await["id"], id);
    }
    wanted["id"] = json!("f");
    let (code, _) = outside
        .refused("CreateTaskPushNotificationConfig", wanted.clone())
        .await;
    assert_eq!(code, -32004);
    let first = json!({"taskId":task["id"],"id":"a"});
    let gone = outside.done("DeleteTaskPushNotificationConfig", first.clone());
    assert_eq!(gone.await, json!({}));
    let (code, _) = outside
        .refused("GetTaskPushNotificationConfig", first.clone())
        .await;
    assert_eq!(code, -32001);

    change(&outside, "UPDATE outside_ask SET line_id='another-line'").await;
    for method in [
        "CreateTaskPushNotificationConfig",
        "GetTaskPushNotificationConfig",
        "ListTaskPushNotificationConfigs",
        "DeleteTaskPushNotificationConfig",
    ] {
        let mut wanted = wanted.clone();
        wanted["id"] = json!("b");
        let theirs = outside.call(method, wanted.clone()).await;
        wanted["taskId"] = json!("never-made");
        assert_eq!(outside.call(method, wanted).await, theirs, "{method}");
        assert_eq!(theirs["error"]["code"], -32001);
    }
    assert_eq!(count(&outside, CONFIGS).await, 4);
    let own = format!("UPDATE outside_ask SET line_id='{}'", outside.from.line_id);
    change(&outside, &own).await;

    outside.done("CancelTask", json!({"id":task["id"]})).await;
    let (code, _) = outside
        .refused("CreateTaskPushNotificationConfig", wanted)
        .await;
    assert_eq!(code, -32004, "the task has ended");
}

#[tokio::test]
async fn an_address_named_with_the_message_is_told_when_the_person_has_to_act() {
    let outside = Outside::new().await;
    let mut hello = message("m-1", json!([{"text":"Hello"}]));
    hello["configuration"]["taskPushNotificationConfig"] = json!({"url":URL,"token":token()});
    let task = outside.done("SendMessage", hello).await["task"].clone();
    assert_eq!(count(&outside, CONFIGS).await, 1);
    ask_person(&outside, &task, "the-row").await;
    sender(&outside);
    let waiting = told(&outside, "TASK_STATE_AUTH_REQUIRED").await;
    let link = words(&waiting["status"]).1;
    assert!(link.is_some(), "{waiting}");
    let read = outside.done("GetTask", json!({"id":task["id"]})).await;
    assert_eq!(words(&read["status"]).1, link);
}

#[tokio::test]
async fn a_failed_message_is_sent_again_and_the_code_asked_for_every_day() {
    let outside = Outside::new().await;
    let task = outside.send("m-1", json!([{"text":"Hello"}])).await;
    outside
        .done("CreateTaskPushNotificationConfig", config(&task))
        .await;
    outside.net.status.store(503, SeqCst);
    finish(&outside.app, &outside.run_of(&task).await).await;
    sender(&outside);
    let failed = "SELECT COUNT(*) FROM outside_delivery WHERE status='pending' AND attempts=1 \
                  AND last_error='http_5xx' AND event_key LIKE 'completed:%' \
                  AND next_attempt_at>updated_at";
    stored(&outside, failed).await;
    let tried = outside.net.told().len();

    // A day later somebody else may have the domain.
    outside.net.status.store(200, SeqCst);
    outside.net.returns.store(false, SeqCst);
    change(&outside, "UPDATE outside_callback SET checked_at=0").await;
    change(&outside, "UPDATE outside_delivery SET next_attempt_at=0").await;
    let unchecked = "SELECT COUNT(*) FROM outside_delivery WHERE status='pending' AND attempts=2 \
                     AND last_error='challenge_failed'";
    stored(&outside, unchecked).await;
    assert_eq!(outside.net.told().len(), tried);

    outside.net.returns.store(true, SeqCst);
    change(&outside, "UPDATE outside_delivery SET next_attempt_at=0").await;
    told(&outside, "TASK_STATE_COMPLETED").await;
    let delivered = "SELECT COUNT(*) FROM outside_delivery WHERE status='delivered' \
                     AND attempts=3";
    stored(&outside, delivered).await;
    // Every attempt had the same id.
    let seen = outside.net.seen.lock().unwrap();
    let ids: std::collections::BTreeSet<_> = seen
        .iter()
        .map(|(_, headers, _)| headers["webhook-id"].to_str().unwrap())
        .filter(|id| !id.starts_with("msg_verification_"))
        .collect();
    assert_eq!(ids.len(), 1);
}

#[tokio::test]
async fn call_backs_wait_while_a_switch_is_off_and_go_when_the_connection_ends() {
    let outside = Outside::new().await;
    let task = outside.send("m-1", json!([{"text":"Hello"}])).await;
    outside
        .done("CreateTaskPushNotificationConfig", config(&task))
        .await;
    finish(&outside.app, &outside.run_of(&task).await).await;
    switches(&outside.app, Way::A2a, true, false).await;
    sender(&outside);
    let waits = "SELECT COUNT(*) FROM outside_delivery WHERE status='pending' AND attempts=0 \
                 AND next_attempt_at>updated_at";
    stored(&outside, waits).await;
    assert_eq!(outside.net.told(), Vec::<Value>::new());

    let at = i64::try_from(now()).unwrap();
    let (store, id) = (&outside.app.store, &outside.from.id);
    let ended = webagent_outside_agents_host::end(store, id, EndReason::Person, at);
    assert!(ended.await.unwrap());
    assert_eq!(count(&outside, CONFIGS).await, 0);
    let left = "SELECT COUNT(*) FROM outside_delivery";
    assert_eq!(count(&outside, left).await, 0);
    switches(&outside.app, Way::A2a, true, true).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(outside.net.told(), Vec::<Value>::new());
}
