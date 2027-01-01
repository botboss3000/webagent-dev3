// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use serde_json::json;
use webagent_host_core::test_support::store_core;
use webagent_host_core::{digest, now, uuid};

#[tokio::test]
async fn core_vault_submission_is_nonce_revision_and_user_bound() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    let request = digest(&json!(uuid()));
    let value = uuid();
    store
        .put(
            "session:source",
            &json!({"id":"source","status":"active","agent_id":"shared_default"}),
        )
        .await
        .unwrap();
    store.put("module_state:core_ui:source",&json!({"revision":1,"state":{"request_id":request,"destination":"credential","credential_name":"example","credential_origin":"https://example.test","actor_id":"admin","expected_revision":0}})).await.unwrap();
    assert!(store
        .core_save_credential("source", "other", &request, 0, &value, "bob")
        .await
        .is_err());
    let output = store
        .core_save_credential("source", "example", &request, 0, &value, "bob")
        .await
        .unwrap();
    assert_eq!(output["revision"], 1);
    assert!(output.get("value").is_none());
    // PERSONAL-REACH: the key records the owner of the agent whose form asked for it.
    assert_eq!(
        store.get("core_vault:example").await.unwrap().unwrap()["owner"],
        "bob"
    );
    // The spent form is cleared so its card disappears everywhere; the replayed receipt still answers retries.
    let ui = store
        .get("module_state:core_ui:source")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ui["state"], json!({}));
    assert_eq!(ui["revision"], 2);
    assert_eq!(
        store
            .core_save_credential("source", "example", &request, 0, &value, "bob")
            .await
            .unwrap(),
        output
    );
    assert!(store
        .core_save_credential("source", "example", &request, 0, "different", "bob")
        .await
        .is_err());
    // Saving told the agent once, without the value; the replays above told it nothing more.
    let notices = store.list("background_notice:source:").await.unwrap();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0]["event_key"], format!("request:{request}"));
    assert!(notices[0]["reply"].as_str().unwrap().contains("example"));
    assert!(!notices[0].to_string().contains(&value));
    let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='core_vault:example'")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert!(!raw
        .windows(value.len())
        .any(|part| part == value.as_bytes()));
}

#[tokio::test]
async fn core_webhook_replay_revocation_and_bounded_retention() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    let id = uuid();
    store
        .put(
            "session:source",
            &json!({"id":"source","status":"active","agent_id":"shared_default"}),
        )
        .await
        .unwrap();
    let spec = json!({"id":id,"revision":1,"session_id":"source","artifact":{"expires_at":now()+60,"token_digest":"fixture-fingerprint","max_entries":2}});
    store
        .put(&format!("core_webhook:{id}"), &spec)
        .await
        .unwrap();
    let body = json!({"message":"untrusted"});
    let first = store
        .core_webhook_ingest(&id, 1, "fixture-fingerprint", "one", &body)
        .await
        .unwrap();
    assert_eq!(first["seq"], 1);
    assert_eq!(
        store
            .core_webhook_ingest(&id, 1, "fixture-fingerprint", "one", &body)
            .await
            .unwrap()["duplicate"],
        true
    );
    assert!(store
        .core_webhook_ingest(
            &id,
            1,
            "fixture-fingerprint",
            "one",
            &json!({"changed":true})
        )
        .await
        .is_err());
    for event in ["two", "three"] {
        store
            .core_webhook_ingest(&id, 1, "fixture-fingerprint", event, &body)
            .await
            .unwrap();
    }
    let log = store
        .get(&format!("core_webhook_log:{id}"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(log["entries"].as_array().unwrap().len(), 2);
    assert_eq!(log["entries"][0]["seq"], 2);
    let mut revoked = spec.clone();
    revoked["revision"] = json!(2);
    revoked["artifact"]["deleted"] = json!(true);
    store
        .put(&format!("core_webhook:{id}"), &revoked)
        .await
        .unwrap();
    assert!(store
        .core_webhook_ingest(&id, 1, "fixture-fingerprint", "four", &body)
        .await
        .is_err());
}

#[tokio::test]
async fn saved_scripts_change_is_revision_checked() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    let mut seen = Value::Null;
    let mut first = |doc: &mut Value| {
        seen = doc.clone();
        *doc = json!({"revision":1,"scripts":{"a":{}},"proposals":{}});
        Ok(json!("ok"))
    };
    store
        .saved_scripts_change("shared_default", None, &mut first)
        .await
        .unwrap();
    assert!(
        seen.is_null(),
        "a missing document reaches the change as null"
    );
    let mut noop = |_: &mut Value| Ok(Value::Null);
    assert!(store
        .saved_scripts_change("shared_default", Some(0), &mut noop)
        .await
        .is_err());
    let mut failing = |doc: &mut Value| {
        doc["revision"] = json!(9);
        anyhow::bail!("refused")
    };
    assert!(store
        .saved_scripts_change("shared_default", Some(1), &mut failing)
        .await
        .is_err());
    let doc = store
        .get("saved_scripts:shared_default")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(doc["revision"], 1, "a failed change writes nothing");
}

#[tokio::test]
async fn webhook_setup_token_is_shown_once_and_a_new_token_stops_the_old_one() {
    // #462: the readable token is taken once, in one transaction; receiving keeps working.
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    let id = uuid();
    store
        .put(
            "session:source",
            &json!({"id":"source","status":"active","agent_id":"shared_default"}),
        )
        .await
        .unwrap();
    let spec = json!({"id":id,"revision":1,"session_id":"source","artifact":{"expires_at":now()+60,
        "token":"fixture-readable","token_digest":"fixture-fingerprint","max_entries":2}});
    store
        .put(&format!("core_webhook:{id}"), &spec)
        .await
        .unwrap();
    let (first, second) = tokio::join!(
        store.core_webhook_take_setup_token(&id),
        store.core_webhook_take_setup_token(&id)
    );
    let shown: Vec<_> = [first.unwrap(), second.unwrap()]
        .into_iter()
        .flatten()
        .collect();
    assert_eq!(shown, ["fixture-readable"], "exactly one opening sees it");
    let record = store
        .get(&format!("core_webhook:{id}"))
        .await
        .unwrap()
        .unwrap();
    assert!(record["artifact"].get("token").is_none());
    assert_eq!(record["revision"], 1);
    let body = json!({"message":"untrusted"});
    assert!(store
        .core_webhook_ingest(&id, 1, "fixture-fingerprint", "one", &body)
        .await
        .is_ok());
    store
        .core_webhook_replace_token(&id, "fixture-new-fingerprint")
        .await
        .unwrap();
    assert!(store
        .core_webhook_ingest(&id, 1, "fixture-fingerprint", "two", &body)
        .await
        .is_err());
    assert!(store
        .core_webhook_ingest(&id, 1, "fixture-new-fingerprint", "three", &body)
        .await
        .is_ok());
}

#[tokio::test]
async fn a_new_receiver_shows_its_token_from_its_own_document_and_an_old_one_loses_every_copy() {
    // #462: since the fix the readable token lives only in core_webhook_setup:{id}; an older
    // receiver's record and register receipt each held a copy, and both go at the last showing.
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    let new_id = uuid();
    store
        .put(
            &format!("core_webhook:{new_id}"),
            &json!({"id":new_id,"revision":1,"session_id":"source",
            "artifact":{"expires_at":now()+60,"token_digest":"d"}}),
        )
        .await
        .unwrap();
    store
        .put(
            &format!("core_webhook_setup:{new_id}"),
            &json!({"token":"fixture-new"}),
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .core_webhook_take_setup_token(&new_id)
            .await
            .unwrap()
            .as_deref(),
        Some("fixture-new")
    );
    assert!(store
        .get(&format!("core_webhook_setup:{new_id}"))
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        store.core_webhook_take_setup_token(&new_id).await.unwrap(),
        None
    );
    let old_id = uuid();
    store
        .put(
            &format!("core_webhook:{old_id}"),
            &json!({"id":old_id,"revision":1,"session_id":"source",
            "artifact":{"expires_at":now()+60,"token":"fixture-old","token_digest":"d"}}),
        )
        .await
        .unwrap();
    let receipt_key = "receipt:base:source:run:pending";
    store
        .put(
            receipt_key,
            &json!({"fingerprint":"f","output":{"revision":1,"kind":"core_webhook","id":old_id,
            "artifact":{"token":"fixture-old","token_digest":"d"}}}),
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .core_webhook_take_setup_token(&old_id)
            .await
            .unwrap()
            .as_deref(),
        Some("fixture-old")
    );
    let receipt = store.get(receipt_key).await.unwrap().unwrap();
    assert!(receipt["output"]["artifact"].get("token").is_none());
    assert_eq!(receipt["output"]["artifact"]["token_digest"], "d");
}

/// A form never replaces a sign-in saved from the app's browser: it would lose what keeps its
/// password in the website's own form.
#[tokio::test]
async fn a_form_never_replaces_a_saved_website_sign_in() {
    let root = tempfile::tempdir().unwrap();
    let store = store_core(root.path(), "admin").await;
    let request = digest(&json!(uuid()));
    let session = json!({"id":"source","status":"active","agent_id":"shared_default"});
    store.put("session:source", &session).await.unwrap();
    let form = json!({"request_id":request,"destination":"credential","credential_name":"example",
        "credential_origin":"https://example.test","actor_id":"admin","expected_revision":1});
    let ui = json!({"revision":1,"state":form});
    store.put("module_state:core_ui:source", &ui).await.unwrap();
    let entry = json!({"name":"example","revision":1,"value":"kept","purpose":"sign_in"});
    store.put("core_vault:example", &entry).await.unwrap();
    let refused = store
        .core_save_credential("source", "example", &request, 1, "new", "bob")
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("sign-in saved"), "{refused}");
    assert_eq!(store.get("core_vault:example").await.unwrap(), Some(entry));
}
