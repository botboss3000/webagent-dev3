// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use crate::staff_requests::tests::fixture::{team, Team, AGENT};
use serde_json::Value;
use webagent_chat_host_storage::SharedChatStore;
use webagent_notifications::choices::Choices;
use webagent_notifications::staging::event_id;

const AT: i64 = 1_000;

/// What a decision about access reads: the billing tables and the account levels.
async fn access_records(team: &Team) {
    let core = &team.store.core;
    webagent_access::billing_link::schema(&core.app_pool, &core.accounts_pool)
        .await
        .unwrap();
    let access = team.store.access_repository();
    access.init_access_policy(None).unwrap();
    access.init_policy_tiers().await.unwrap();
}

/// `olga`'s chat `talk` with the agent, its run `r` as saved, and the store.
pub(crate) async fn chat(run: Value) -> (tempfile::TempDir, Store) {
    let team = team().await;
    access_records(&team).await;
    let store = Store(team.store);
    add_chat(&store, "talk", "Bank import", &run).await;
    (team.root, store)
}

/// Another chat of `olga` with the agent, and its run.
pub(crate) async fn add_chat(store: &Store, id: &str, title: &str, run: &Value) {
    store
        .0
        .register_shared_session("olga", id, AGENT)
        .await
        .unwrap();
    let olga = store.0.for_user("olga").await.unwrap();
    let session = json!({"id":id,"agent_id":AGENT,"title":title,"status":"active",
        "created_at":1,"last_active_at":1});
    olga.put(&format!("session:{id}"), &session).await.unwrap();
    let key = format!("run:{}", run["id"].as_str().unwrap());
    let mut tx = olga.pool.begin().await.unwrap();
    olga.write_document(&mut tx, &key, run).await.unwrap();
    tx.commit().await.unwrap();
}

fn row(kind: Kind, key: &str) -> Waiting {
    Waiting {
        id: 1,
        person: "olga".into(),
        event_id: event_id("olga", key),
        kind: kind.as_str().into(),
        owner: "olga".into(),
        session_id: "talk".into(),
        run_id: Some("r".into()),
        event_at: AT,
        attempts: 1,
    }
}

fn failed() -> Value {
    json!({"id":"r","session_id":"talk","agent_id":AGENT,"status":"failed","lease_epoch":2,
        "created_at":900})
}

async fn shown(store: &Store, row: &Waiting) -> Option<Shown> {
    match decide_row(store, row, AT + 1).await.unwrap() {
        News::Show(shown) => Some(shown),
        _ => None,
    }
}

#[tokio::test]
async fn a_failed_run_becomes_an_entry_with_the_chats_title() {
    let (_root, store) = chat(failed()).await;
    let entry = shown(&store, &row(Kind::Stopped, "run:r:push:failed:2"))
        .await
        .unwrap();
    assert_eq!((entry.kind, entry.severity), (FAILED, "critical"));
    assert_eq!(
        (entry.agent.as_str(), entry.title.as_str()),
        (AGENT, "Bank import")
    );
    assert!(entry.text.starts_with("Failed: "), "{}", entry.text);
    assert_eq!(entry.read_at, None);
}

#[tokio::test]
async fn what_is_over_or_not_wanted_or_not_ones_own_gives_no_entry() {
    let (_root, store) = chat(failed()).await;
    // The run went on and failed again: that is another event.
    assert_eq!(
        shown(&store, &row(Kind::Stopped, "run:r:push:failed:1")).await,
        None
    );
    let mine = row(Kind::Stopped, "run:r:push:failed:2");
    for person in ["vera", "susan", "nobody"] {
        let other = Waiting {
            person: person.into(),
            ..mine.clone()
        };
        assert_eq!(shown(&store, &other).await, None, "{person}");
    }
    let off = Choices::parse(&json!({"types": {}, "agents": {AGENT: {"on": false}}})).unwrap();
    choices::write(&store.0.core.app_pool, "olga", &off, 0)
        .await
        .unwrap();
    assert_eq!(shown(&store, &mine).await, None);
}

#[test]
fn every_event_has_a_type_of_an_agent() {
    use webagent_notifications::push::events::KINDS;
    for kind in KINDS {
        assert!(choices::find(type_of(kind, None)).is_some(), "{kind:?}");
    }
    let of = |outcome| type_of(Kind::Completed, Some(outcome));
    assert_eq!(of(Outcome::Question), NEEDS);
    assert_eq!(of(Outcome::CouldNot { left_open: true }), FAILED);
    assert_eq!(of(Outcome::Finished { background: false }), FINISHED);
    assert_eq!(of(Outcome::Scheduled { reminder: true }), SCHEDULED);
}

/// A reminder of something that waits comes only while it still does; the run of this approval
/// went on.
#[tokio::test]
async fn a_reminder_of_an_answered_question_never_comes() {
    let (_root, store) = chat(failed()).await;
    let waiting = row(Kind::Approval, "run:r:push:approval:a1");
    assert!(!stands(&store, NEEDS, &waiting).await.unwrap());
    let stopped = row(Kind::Stopped, "run:r:push:failed:2");
    assert!(stands(&store, FAILED, &stopped).await.unwrap());
    let stranger = Waiting {
        person: "vera".into(),
        ..stopped
    };
    assert!(!stands(&store, FAILED, &stranger).await.unwrap());
}
