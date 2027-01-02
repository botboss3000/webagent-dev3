// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use crate::news::tests::chat;
use crate::staff_requests::tests::fixture::AGENT;
use crate::staff_requests::tests::someone;
use axum::http::StatusCode;
use webagent_access::identity::CredentialKind;
use webagent_access::Role;
use webagent_notifications::push::events::Kind;
use webagent_notifications::push::jobs::Staged;

fn olga() -> Identity {
    someone("olga", Role::User, CredentialKind::Person)
}

fn refused(result: Api) -> StatusCode {
    match result {
        Ok(_) => panic!("accepted"),
        Err(ApiError(status, _)) => status,
    }
}

/// An entry of `person` about `session`, through the relay's and the writer's own steps.
async fn entry(store: &Store, person: &str, session: &str) {
    let pool = &store.0.core.app_pool;
    let id = format!("{person}:{session}");
    let staged = Staged {
        event_id: &id,
        kind: Kind::Stopped,
        person,
        owner: "olga",
        session_id: session,
        run_id: None,
        event_at: 5,
        expires_at: None,
    };
    let mut conn = pool.acquire().await.unwrap();
    agent_news::enqueue(&mut conn, staged, AGENT).await.unwrap();
    drop(conn);
    let row = agent_news::take(pool, 5).await.unwrap().unwrap();
    let body = json!({"title":"Bank import","text":"Failed: no file","severity":"critical"});
    let body = store.0.core.seal(&body).unwrap();
    agent_news::show(pool, &row, "failed", AGENT, &body, None)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_person_lists_and_reads_only_their_own_entries() {
    let (_root, store) = chat(json!({"id":"r","session_id":"talk","status":"completed"})).await;
    entry(&store, "olga", "talk").await;
    entry(&store, "olga", "deleted-chat").await;
    entry(&store, "oscar", "talk").await;
    let who = olga();
    let none = HashMap::new();
    let Ok(Json(page)) = list_in(&store, Some(&who), &none).await else {
        panic!("refused")
    };
    let entries = page["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{page}");
    assert_eq!(entries[0]["agent"], json!({"id": AGENT, "name": "Helper"}));
    assert_eq!(entries[0]["text"], "Failed: no file");
    // The one about a deleted chat is gone and not counted.
    assert_eq!((&page["unread"], &page["next"]), (&json!(1), &Value::Null));
    // A chat of somebody else gives nothing, even with an entry.
    let oscar = someone("oscar", Role::User, CredentialKind::Person);
    let Ok(Json(page)) = list_in(&store, Some(&oscar), &none).await else {
        panic!("refused")
    };
    assert_eq!(page["entries"], json!([]));

    let all = json!({});
    let Ok(Json(marked)) = read_in(&store, Some(&who), &all).await else {
        panic!("refused")
    };
    assert_eq!(marked, json!({"marked": 1}));
    let Ok(Json(none)) = read_in(&store, Some(&who), &json!({"event": "gone"})).await else {
        panic!("refused")
    };
    assert_eq!(none, json!({"marked": 0}));
    assert_eq!(
        refused(read_in(&store, Some(&who), &json!({"id": "x"})).await),
        StatusCode::BAD_REQUEST
    );
    let asked = HashMap::from([("before".to_owned(), "x".to_owned())]);
    assert_eq!(
        refused(list_in(&store, Some(&who), &asked).await),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn choices_are_saved_once_per_revision() {
    let (_root, store) = chat(json!({"id":"r","session_id":"talk","status":"completed"})).await;
    let who = olga();
    let Ok(Json(first)) = choices_in(&store, Some(&who)).await else {
        panic!("refused")
    };
    assert_eq!(first["revision"], 0);
    assert!(first["known"]
        .as_array()
        .unwrap()
        .iter()
        .any(|one| one["id"] == "needs"));
    let mut wanted = first.clone();
    wanted["agents"] = json!({AGENT: {"on": false}});
    let Ok(Json(saved)) = save_in(&store, Some(&who), &wanted).await else {
        panic!("refused")
    };
    assert_eq!(
        (&saved["revision"], &saved["agents"]),
        (&json!(1), &wanted["agents"])
    );
    assert_eq!(
        refused(save_in(&store, Some(&who), &wanted).await),
        StatusCode::CONFLICT
    );
    wanted["types"] = json!({"security": {"page": false}});
    assert_eq!(
        refused(save_in(&store, Some(&who), &wanted).await),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn only_a_persons_own_sign_in_is_answered() {
    let (_root, store) = chat(json!({"id":"r","session_id":"talk","status":"completed"})).await;
    for kind in [
        CredentialKind::AgentBrowser,
        CredentialKind::Widget,
        CredentialKind::OutsideAgent,
    ] {
        let who = someone("olga", Role::User, kind);
        let who = Some(&who);
        assert_eq!(
            refused(list_in(&store, who, &HashMap::new()).await),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            refused(read_in(&store, who, &json!({})).await),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            refused(choices_in(&store, who).await),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            refused(save_in(&store, who, &json!({})).await),
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        refused(list_in(&store, None, &HashMap::new()).await),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn an_open_app_gets_only_what_came_since_its_last_look() {
    let (_root, store) = chat(json!({"id":"r","session_id":"talk","status":"completed"})).await;
    let who = olga();
    let look = async |agents: &Value| {
        let asked = HashMap::from([
            ("agents".to_owned(), agents.to_string()),
            ("notices".to_owned(), "0".to_owned()),
            ("help".to_owned(), "0".to_owned()),
        ]);
        let Ok(Json(answer)) = fresh_in(&store, Some(&who), &asked).await else {
            panic!("refused")
        };
        answer
    };
    entry(&store, "olga", "talk").await;
    let Ok(Json(first)) = fresh_in(&store, Some(&who), &HashMap::new()).await else {
        panic!("refused")
    };
    assert_eq!(first["entries"], json!([]), "nothing old pops up");
    assert_eq!(first["asked"], json!([]));
    assert_eq!(look(&first["agents"]).await["entries"], json!([]));
    let since = look(&json!(0)).await;
    assert_eq!(since["entries"][0]["session_id"], "talk");
    assert_eq!(since["agents"], first["agents"]);
    // Kept on the page, without a pop-up.
    let quiet = json!({"types": {"failed": {"popup": false}}, "agents": {}, "revision": 0});
    assert!(save_in(&store, Some(&who), &quiet).await.is_ok());
    assert_eq!(look(&json!(0)).await["entries"], json!([]));
    let asked = HashMap::from([
        ("agents".to_owned(), "x".to_owned()),
        ("notices".to_owned(), "0".to_owned()),
    ]);
    assert_eq!(
        refused(fresh_in(&store, Some(&who), &asked).await),
        StatusCode::BAD_REQUEST
    );
    let widget = someone("olga", Role::User, CredentialKind::Widget);
    assert_eq!(
        refused(fresh_in(&store, Some(&widget), &HashMap::new()).await),
        StatusCode::FORBIDDEN
    );
}

fn clock(minute: i64) -> String {
    let minute = minute.rem_euclid(1440);
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

#[tokio::test]
async fn quiet_hours_keep_pop_ups_back_but_not_a_reminder() {
    let (_root, store) = chat(json!({"id":"r","session_id":"talk","status":"completed"})).await;
    let who = olga();
    let since =
        HashMap::from(["agents", "notices", "help"].map(|mark| (mark.to_owned(), "0".to_owned())));
    let shown = async || {
        let Ok(Json(answer)) = fresh_in(&store, Some(&who), &since).await else {
            panic!("refused")
        };
        answer["entries"].as_array().unwrap().len()
    };
    entry(&store, "olga", "talk").await;
    assert_eq!(shown().await, 1);
    let minute = at() / 60;
    let body = json!({"types": {}, "agents": {}, "revision": 0,
        "quiet": {"on": true, "from": clock(minute - 60), "to": clock(minute + 60), "urgent": true}});
    let Ok(Json(saved)) = save_in(&store, Some(&who), &body).await else {
        panic!("refused")
    };
    assert_eq!(saved["quiet_now"], true);
    assert_eq!(shown().await, 0);
    let pool = &store.0.core.app_pool;
    let id = agent_news::list(pool, "olga", Filter::default(), 1)
        .await
        .unwrap()[0]
        .id;
    for (body, status) in [
        (json!({"id": id, "minutes": 0}), StatusCode::BAD_REQUEST),
        (
            json!({"id": id, "minutes": 10_081}),
            StatusCode::BAD_REQUEST,
        ),
        (json!({"minutes": 60}), StatusCode::BAD_REQUEST),
        (json!({"id": id + 1, "minutes": 60}), StatusCode::NOT_FOUND),
    ] {
        assert_eq!(refused(later_in(&store, Some(&who), &body).await), status);
    }
    let away = json!({"event": "olga:talk", "minutes": 60});
    assert!(later_in(&store, Some(&who), &away).await.is_ok());
    let widget = someone("olga", Role::User, CredentialKind::Widget);
    assert_eq!(
        refused(later_in(&store, Some(&widget), &away).await),
        StatusCode::FORBIDDEN
    );
    let due = agent_news::due_reminders(pool, at() + 3600).await.unwrap();
    agent_news::bring_back(pool, &due[0].1, at() + 3600)
        .await
        .unwrap();
    assert_eq!(shown().await, 1);
}

/// The app's own entry is read until its time, and then unread and new again, also in quiet hours.
#[tokio::test]
async fn an_app_notification_put_away_comes_back() {
    let (_root, store) = chat(json!({"id":"r","session_id":"talk","status":"completed"})).await;
    let who = olga();
    store
        .0
        .add_notice("billing_limit", "warning", "Nearly used up")
        .await
        .unwrap();
    let id = store.0.unread_notices().await.unwrap()[0].0;
    let away = json!({"notice": id, "minutes": 1});
    assert!(later_in(&store, Some(&who), &away).await.is_ok());
    assert!(store.0.unread_notices().await.unwrap().is_empty());
    // Reading everything meanwhile does not cancel it.
    store.0.mark_notices_read(None).await.unwrap();
    let gone = json!({"notice": id + 1, "minutes": 1});
    assert_eq!(
        refused(later_in(&store, Some(&who), &gone).await),
        StatusCode::NOT_FOUND
    );
    let two = json!({"notice": id, "id": 1, "minutes": 1});
    assert_eq!(
        refused(later_in(&store, Some(&who), &two).await),
        StatusCode::BAD_REQUEST
    );
    let minute = at() / 60;
    let quiet = json!({"types": {}, "agents": {}, "revision": 0,
        "quiet": {"on": true, "from": clock(minute - 60), "to": clock(minute + 60), "urgent": true}});
    assert!(save_in(&store, Some(&who), &quiet).await.is_ok());
    let shown = async |back: i64| {
        let asked = HashMap::from([
            ("agents".to_owned(), "0".to_owned()),
            ("notices".to_owned(), id.to_string()),
            ("help".to_owned(), "0".to_owned()),
            ("back".to_owned(), back.to_string()),
        ]);
        let Ok(Json(answer)) = fresh_in(&store, Some(&who), &asked).await else {
            panic!("refused")
        };
        answer["app"].as_array().unwrap().len()
    };
    assert_eq!(shown(0).await, 0, "not before its time");
    assert!(store.0.put_notice_away(id, at() - 5).await.unwrap());
    assert_eq!(shown(at() - 60).await, 1);
    assert_eq!(shown(at() - 5).await, 0, "once for each open app");
    assert_eq!(store.0.unread_notices().await.unwrap().len(), 1);
    store.0.mark_notices_read(Some(id)).await.unwrap();
    assert!(store.0.unread_notices().await.unwrap().is_empty());
}

/// A request for a person is put away by its chat or by what a device knows it as, and only by the
/// person it was shown to.
#[tokio::test]
async fn a_request_for_a_person_put_away_comes_back() {
    let team = crate::staff_requests::tests::fixture::team().await;
    team.ask("h1", now()).await;
    let (_root, store) = (team.root, Store(team.store));
    let pool = &store.0.core.app_pool;
    let who = olga();
    for named in [
        json!({"chat": "chat-1", "minutes": 1}),
        json!({"event": "ana:help:h1:push:ask:olga", "minutes": 1}),
    ] {
        assert!(
            later_in(&store, Some(&who), &named).await.is_ok(),
            "{named}"
        );
        let vera = someone("vera", Role::User, CredentialKind::Person);
        assert_eq!(
            refused(later_in(&store, Some(&vera), &named).await),
            StatusCode::NOT_FOUND
        );
    }
    assert!(help_alerts::due_back(pool, at(), 9)
        .await
        .unwrap()
        .is_empty());
    let later = at() + 60;
    let due = help_alerts::due_back(pool, later, 9).await.unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(help_alerts::next_back(pool).await.unwrap(), Some(later));
    // Brought back as if its time had been a minute ago.
    help_alerts::put_away(pool, "olga", "chat-1", at() - 60)
        .await
        .unwrap();
    help::bring_back(pool, &due[0], at() - 30).await.unwrap();
    let asked = async |back: i64| {
        let asked = HashMap::from([
            ("agents".to_owned(), "0".to_owned()),
            ("notices".to_owned(), "0".to_owned()),
            ("help".to_owned(), at().to_string()),
            ("back".to_owned(), back.to_string()),
        ]);
        let Ok(Json(answer)) = fresh_in(&store, Some(&who), &asked).await else {
            panic!("refused")
        };
        answer["asked"].as_array().unwrap().len()
    };
    assert_eq!(asked(at() - 50).await, 1);
    assert_eq!(asked(at() - 10).await, 0);
}
