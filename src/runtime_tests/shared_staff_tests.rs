//! Staff of the agent and somebody else's chat (docs/shared-conversations.md): nothing before they
//! joined it, all of it as a joined person afterwards, and nothing again once they are no longer
//! staff or the chat is no longer open to them.
use super::shared_choices_tests::{call, person, request, sign_in};
use super::*;
use crate::api::route_guard_table::GUARDED;
use crate::shared_chat::AccessKind;
#[allow(unused_imports)]
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_chat_host_storage::shared_chat::settings;
use webagent_chat_host_storage::SharedChatStore;

/// A word of the owner's chat that must not reach anybody outside it.
const SECRET: &str = "zebrafish";
pub(super) const AGENT: &str = "shared_default";

/// An Operator of the default agent who is no administrator of the app.
pub(super) async fn operator(app: &App, name: &str) -> String {
    let id = person(app, name, false).await;
    set_operator(app, &id, true).await;
    id
}

pub(super) async fn set_operator(app: &App, user: &str, on: bool) {
    let held = app.store.agent_membership(user, AGENT).await.unwrap();
    let revision = held.map_or(0, |held| held["revision"].as_u64().unwrap());
    app.store
        .assign_agent_membership(
            "admin",
            user,
            AGENT,
            access::Relationship::Member,
            on,
            revision,
        )
        .await
        .unwrap();
}

/// A chat of `owner` that staff may join, with [`SECRET`] in its title.
pub(super) async fn reviewable_chat(app: &App, owner: &str) -> String {
    let store = app.store.for_user(owner).await.unwrap();
    let mut hers = app.clone();
    hers.store = store.clone();
    let body = json!({"client_request_id":uuid(),"title":format!("The {SECRET} plan")});
    let created = create_session(State(hers), Json(body)).await.unwrap();
    let sid = created.0["id"].as_str().unwrap().to_owned();
    let key = format!("session:{sid}");
    let mut session = store.get(&key).await.unwrap().unwrap();
    session["conversation_privacy"] = json!("operator_reviewable");
    store.put(&key, &session).await.unwrap();
    sid
}

/// Walks the route list the live router is checked against, so a new route is tried here too.
#[tokio::test]
async fn staff_who_did_not_join_get_nothing() {
    let (_root, app) = fixture().await;
    let alice = person(&app, "staff-rule-owner", true).await;
    let sid = reviewable_chat(&app, &alice).await;
    let sam = operator(&app, "staff-rule-sam").await;
    let sam = sign_in(&app, &sam).await;
    let admin = sign_in(&app, "admin").await;
    let mut walked = 0;
    for line in GUARDED.lines() {
        let Some((method, path)) = line.split_once(' ') else {
            continue;
        };
        // Joining is how staff come in, and answers for itself.
        if !path.starts_with("/api/v3/sessions/{") || path.ends_with("/join") {
            continue;
        }
        let url = path
            .trim_start_matches("/api/v3/")
            .split('/')
            .enumerate()
            .map(|(at, part)| match (at, part.starts_with('{')) {
                (1, _) => sid.as_str(),
                (_, true) => "fixture",
                _ => part,
            })
            .collect::<Vec<_>>()
            .join("/");
        let (status, answer) = request(&app, &sam, method, &url, json!({})).await;
        assert_ne!(status, StatusCode::TOO_MANY_REQUESTS, "{method} {url}");
        assert!(
            status.is_client_error(),
            "{method} {url}: {status} {answer}"
        );
        assert!(!answer.to_string().contains(SECRET), "{method} {url}");
        walked += 1;
    }
    assert!(walked > 50, "{walked}");
    // What a chat that does not exist answers, for the app's administrator too.
    let message = || json!({"client_message_id":uuid(),"text":"hello"});
    for cookie in [&sam, &admin] {
        for (method, page, body) in [
            ("GET", "", Value::Null),
            ("GET", "?view=summary", Value::Null),
            ("GET", "?view=news", Value::Null),
            ("GET", "/events", Value::Null),
            ("GET", "/first-message", Value::Null),
            ("GET", "/attachments/fixture/content", Value::Null),
            ("GET", "/runs/fixture/progress", Value::Null),
            ("GET", "/people-messages", Value::Null),
            ("GET", "/sharing", Value::Null),
            ("GET", "/tasks", Value::Null),
            ("POST", "/visit", json!({})),
            ("POST", "/messages", message()),
            ("POST", "/people-messages", message()),
        ] {
            let (status, answer) =
                call(&app, cookie, method, &format!("{sid}{page}"), body.clone()).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method} {page}: {answer}");
            let missing = call(&app, cookie, method, &format!("{}{page}", uuid()), body).await;
            assert_eq!(missing, (status, answer), "{method} {page}");
        }
        for list in [
            "sessions".to_owned(),
            format!("agents/{AGENT}/shared-sessions"),
        ] {
            let (status, answer) = request(&app, cookie, "GET", &list, Value::Null).await;
            assert_eq!(status, StatusCode::OK, "{list}: {answer}");
            assert!(!answer.to_string().contains(SECRET), "{list}: {answer}");
        }
    }

    // Once Sam joined he reads and writes, and is still not the owner.
    let (status, answer) = call(&app, &sam, "POST", &format!("{sid}/join"), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let (status, seen) = call(&app, &sam, "GET", &sid, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{seen}");
    assert!(seen["session"].to_string().contains(SECRET), "{seen}");
    assert_eq!(seen["access"]["can_manage_queue"], false);
    let (status, answer) = call(&app, &sam, "POST", &format!("{sid}/messages"), message()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{answer}");
    let (status, _) = call(&app, &sam, "POST", &format!("{sid}/stop"), json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // The app's administrator did not.
    let (status, _) = call(&app, &admin, "GET", &sid, Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A private chat has staff in it only while a request its owner opened it for runs, asked at every
/// check: by the page, and by a run of theirs.
#[tokio::test]
async fn an_expired_opening_admits_nobody() {
    let (_root, app) = fixture().await;
    let alice = person(&app, "staff-private-owner", true).await;
    let store = app.store.for_user(&alice).await.unwrap();
    let sam = operator(&app, "staff-private-sam").await;
    let now = crate::now();
    let past = now - u64::from(settings().help_open_days) * 86_400 - 1;
    let help = |status: &str, at: u64, opened: bool| {
        json!({"id":"help","status":status,"requested_by":alice,"requested_at":at,
            "taken_at":at,"opened_private":opened})
    };
    let mut closed = help("pending", now, true);
    closed["staff_closed"] = json!(true);
    for (case, (request, admitted)) in [
        (None, false),
        (Some(help("pending", now, true)), true),
        (Some(help("taken", now, true)), true),
        (Some(help("pending", past, true)), false),
        (Some(help("taken", past, true)), false),
        (Some(help("pending", now, false)), false),
        (Some(help("asking", now, true)), false),
        (Some(help("closed", now, true)), false),
        (Some(help("cancelled", now, true)), false),
        (Some(help("expired", now, true)), false),
        // Cannot be read: nobody.
        (Some(help("resolved", now, true)), false),
        (
            Some(json!({"status":"pending","opened_private":true})),
            false,
        ),
        // The owner sent staff away, whatever the request says.
        (Some(closed), false),
    ]
    .into_iter()
    .enumerate()
    {
        let sid = format!("staff-private-{case}");
        let away = request
            .as_ref()
            .is_some_and(|request| request["staff_closed"] == true);
        let mut session = json!({"id":sid,"agent_id":AGENT,"status":"active",
            "conversation_privacy":"private","created_at":past,"last_active_at":past,
            "operator_joined":{sam.as_str():true}});
        if away {
            session["staff_closed"] = json!(true);
        }
        store
            .put(&format!("session:{sid}"), &session)
            .await
            .unwrap();
        app.store
            .register_shared_session(&alice, &sid, AGENT)
            .await
            .unwrap();
        if let Some(request) = &request {
            store
                .put(&format!("shared_help:{sid}"), request)
                .await
                .unwrap();
        }
        let page = crate::shared_chat::resolve(&app, &sid, &sam).await;
        assert_eq!(
            page.ok().map(|access| access.kind),
            admitted.then_some(AccessKind::Staff),
            "{case}: {request:?}"
        );
        let run = crate::shared_chat::live_access(&app.store, &sam, &sid, AGENT).await;
        assert_eq!(run.unwrap().admitted(), admitted, "{case}: {request:?}");
        // Being let in is for staff who joined; the owner always is.
        let admin = crate::shared_chat::resolve(&app, &sid, "admin").await;
        assert!(admin.is_err(), "{case}");
        let owner = crate::shared_chat::resolve(&app, &sid, &alice).await;
        assert_eq!(owner.unwrap().kind, AccessKind::Owner, "{case}");
    }
}

/// Whoever is no longer an Operator is out at the next request, and their open page's stream
/// ends, also when they once joined by a link.
#[tokio::test]
async fn a_former_operator_loses_the_chat() {
    let (_root, app) = fixture().await;
    share_chats(&app, true).await;
    let alice = person(&app, "staff-former-owner", true).await;
    let sid = reviewable_chat(&app, &alice).await;
    let sam = operator(&app, "staff-former-sam").await;
    let cookie = sign_in(&app, &sam).await;
    app.store.shared_join(&sid, &sam).await.unwrap();
    let (status, answer) = call(&app, &cookie, "POST", &format!("{sid}/join"), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let kind = crate::shared_chat::resolve(&app, &sid, &sam).await;
    assert_eq!(kind.unwrap().kind, AccessKind::Staff);

    let open = axum::http::Request::builder()
        .uri(format!("/api/v3/sessions/{sid}/events?after=0"))
        .header("cookie", &cookie)
        .body(Body::empty())
        .unwrap();
    let response = crate::router(app.clone()).oneshot(open).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    let first = tokio::time::timeout(TEST_TIMEOUT, stream.next()).await;
    assert!(first.expect("the stream sent nothing").is_some());

    set_operator(&app, &sam, false).await;
    let (status, _) = call(&app, &cookie, "GET", &sid, Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let run = crate::shared_chat::live_access(&app.store, &sam, &sid, AGENT).await;
    assert!(!run.unwrap().admitted());
    tokio::time::timeout(TEST_TIMEOUT, async {
        while stream.next().await.is_some() {}
    })
    .await
    .expect("the stream stayed open");
}
