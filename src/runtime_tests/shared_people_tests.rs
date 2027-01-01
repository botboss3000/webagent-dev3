//! The People panel, invitation links for people without an account and the marks on guests and
//! on messages taken back (docs/shared-conversations.md).
use super::shared_choices_tests::{call, change, join, person, request, sign_in};
use super::shared_modes_tests::{model, turn};
use super::*;
use crate::store::shared_chat::{PersonChange, SharedSessionStoreExt};
use axum::http::{HeaderMap, HeaderValue};
use webagent_access::chat_people;
#[allow(unused_imports)]
use webagent_access_host_storage::{AccessRepositoryStore, AccountsInit};
use webagent_chat::shared::NewLink;
use webagent_chat_host_storage::shared_chat::settings;
use webagent_chat_host_storage::SharedChatStore;

/// A chat of the administrator whose agent shares its chats.
async fn shareable(app: &App) -> String {
    let sid = conversation(app).await;
    share_chats(app, true).await;
    app.store
        .register_shared_session("admin", &sid, "shared_default")
        .await
        .unwrap();
    sid
}
/// `user` comes in seeing the chat from now on only.
async fn join_from_now(app: &App, sid: &str, user: &str) {
    let what = PersonChange::Joined {
        whole_history: false,
        guest: false,
    };
    change(app, sid, user, what).await;
    app.store.shared_join(sid, user).await.unwrap();
}
async fn say(app: &App, cookie: &str, sid: &str, id: &str, text: &str) -> (StatusCode, Value) {
    let body = json!({"client_message_id":id,"text":text});
    call(app, cookie, "POST", &format!("{sid}/people-messages"), body).await
}
/// One page of the panel; `query` starts with `?` or is empty.
async fn panel(app: &App, cookie: &str, sid: &str, query: &str) -> Value {
    let url = format!("{sid}/people-messages{query}");
    let (status, page) = call(app, cookie, "GET", &url, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page
}
/// The messages of a page, without the lines about who came and went.
fn texts(page: &Value) -> Vec<&str> {
    let rows = page["messages"].as_array().unwrap().iter();
    rows.filter_map(|row| row["text"].as_str()).collect()
}

/// Every file that names the People table is known here: a file that reads chats for a model, a
/// search, a fork or an export never may be added.
#[test]
fn people_messages_are_named_only_where_allowed() {
    const ALLOWED: [&str; 11] = [
        "crates/modules/chat/host/api/people_messages.rs",
        "crates/modules/chat/host/api/shared_chat.rs",
        "crates/modules/chat/host/storage/people_messages.rs",
        "crates/modules/chat/host/storage/shared_chat.rs",
        "crates/modules/chat/host/storage/staff.rs",
        "crates/modules/chat/src/shared_settings.rs",
        "crates/modules/storage/src/pool.rs",
        "crates/store-host/src/session.rs",
        "src/api/chat.rs",
        "src/api/mod.rs",
        "src/storage/mod.rs",
    ];
    fn scan(dir: &std::path::Path, root: &std::path::Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name != "target") {
                    scan(&path, root, found);
                }
                continue;
            }
            let name = path.strip_prefix(root).unwrap().to_string_lossy();
            if name.ends_with(".rs")
                && !name.ends_with("tests.rs")
                && std::fs::read_to_string(&path)
                    .unwrap()
                    .contains("people_messages")
            {
                found.push(name.replace('\\', "/"));
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    for dir in ["src", "crates", "abilities"] {
        let dir = root.join(dir);
        if dir.is_dir() {
            scan(&dir, root, &mut found);
        }
    }
    found.sort();
    assert_eq!(found, ALLOWED);
}

/// What people write to each other is in no model call, no history the agent reads, no search and
/// no copy of the chat, and starts nothing.
#[tokio::test]
async fn people_text_reaches_no_model_call_search_fork_or_recall() {
    const TEXT: &str = "ORCHID between people";
    let (_root, mut app) = fixture().await;
    let _ = crate::settings(State(app.clone()), Json(json!({"model":"pinned-model"})))
        .await
        .unwrap();
    fixture_model(&app, "pinned-model").await;
    let (requests, server) = model(&mut app).await;
    let sid = shareable(&app).await;
    let bob = person(&app, "people-model-bob", true).await;
    join(&app, &sid, &bob).await;
    let (owner, bob) = (sign_in(&app, "admin").await, sign_in(&app, &bob).await);
    let key = format!("session:{sid}");
    let before = app.store.get(&key).await.unwrap().unwrap();
    let rows = |app: &App| {
        let pool = app.store.pool.clone();
        async move {
            let sql = "SELECT (SELECT COUNT(*) FROM chat),(SELECT COUNT(*) FROM events),(SELECT COUNT(*) FROM run_index),(SELECT COUNT(*) FROM notification_stage),(SELECT COUNT(*) FROM docs WHERE key LIKE 'receipt:%')";
            sqlx::query_as::<_, (i64, i64, i64, i64, i64)>(sql)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    let count = rows(&app).await;
    let (status, sent) = say(&app, &bob, &sid, "one", TEXT).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!(rows(&app).await, count);
    assert_eq!(app.store.get(&key).await.unwrap().unwrap(), before);

    let run = queued(&app, &sid).await;
    turn(&app, &run).await;
    let asked = requests.lock().await;
    assert!(!asked.is_empty());
    assert!(!json!(&*asked).to_string().contains("ORCHID"));
    drop(asked);
    server.abort();
    let history = app.store.context(&sid).await.unwrap();
    assert!(!json!(history).to_string().contains("ORCHID"));
    let (_, shown) = call(&app, &owner, "GET", &sid, Value::Null).await;
    assert!(!shown.to_string().contains("ORCHID"));
    let (status, hits) = call(&app, &owner, "GET", "search?q=ORCHID", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{hits}");
    assert_eq!(hits["results"], json!([]));

    let rows = shown["messages"].as_array().unwrap();
    let answer = rows.iter().rfind(|row| row["role"] == "assistant").unwrap();
    let last = app.store.chat_snapshot(&sid).await.unwrap().1;
    let body = json!({"client_request_id":uuid(),"message_id":answer["id"],
        "expected_last_seq":last});
    let (status, copy) = call(&app, &owner, "POST", &format!("{sid}/fork"), body).await;
    assert_eq!(status, StatusCode::OK, "{copy}");
    let copy = copy["session_id"].as_str().unwrap();
    assert_eq!(panel(&app, &owner, copy, "").await["messages"], json!([]));
}
#[tokio::test]
async fn people_messages_are_only_for_people_in_the_chat() {
    let (_root, app) = fixture().await;
    let sid = shareable(&app).await;
    let bob = person(&app, "panel-bob", true).await;
    let eve = person(&app, "panel-eve", true).await;
    let owner = sign_in(&app, "admin").await;
    // Nobody else came in yet: there is nobody to write to.
    assert_eq!(
        say(&app, &owner, &sid, "early", "hello").await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(panel(&app, &owner, &sid, "").await["last_seq"], 0);
    join(&app, &sid, &bob).await;
    let (bob_cookie, eve_cookie) = (sign_in(&app, &bob).await, sign_in(&app, &eve).await);
    let (status, sent) = say(&app, &bob_cookie, &sid, "one", "  hello\nyou ").await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!(
        (&sent["text"], &sent["guest"]),
        (&json!("hello\nyou"), &json!(false))
    );

    // The same request again is the same message; with another text it is refused.
    assert_eq!(
        say(&app, &bob_cookie, &sid, "one", "hello\nyou").await,
        (StatusCode::OK, sent.clone())
    );
    assert_eq!(
        say(&app, &bob_cookie, &sid, "one", "other").await.0,
        StatusCode::CONFLICT
    );
    let long = "x".repeat(settings().people_message_characters as usize + 1);
    for bad in ["  \n", "a\u{7}b", long.as_str()] {
        let refused = say(&app, &bob_cookie, &sid, "bad", bad).await;
        assert_eq!(refused.0, StatusCode::BAD_REQUEST);
    }

    // Unread for the owner, until marked; one's own message and the lines never count.
    let seen = panel(&app, &owner, &sid, "").await;
    assert_eq!(texts(&seen), ["hello\nyou"]);
    assert_eq!(seen["messages"][0]["event"], "joined");
    assert_eq!(seen["unread"], 1);
    assert_eq!(panel(&app, &bob_cookie, &sid, "").await["unread"], 0);
    let last = seen["last_seq"].as_i64().unwrap();
    let read = format!("{sid}/people-messages/read");
    for (seq, unread) in [(0, 1), (last + 100, 0), (0, 0)] {
        let answer = call(&app, &owner, "POST", &read, json!({"seq":seq})).await;
        assert_eq!(answer, (StatusCode::OK, json!({"unread":unread})));
    }
    // The mark did not run ahead of the last row.
    assert_eq!(
        say(&app, &bob_cookie, &sid, "two", "again").await.0,
        StatusCode::OK
    );
    assert_eq!(panel(&app, &owner, &sid, "").await["unread"], 1);

    // Pages.
    let first = seen["first_seq"].as_i64().unwrap();
    let after = panel(&app, &owner, &sid, &format!("?after={last}")).await;
    assert_eq!(texts(&after), ["again"]);
    let before = panel(&app, &owner, &sid, &format!("?before={last}&limit=1")).await;
    assert_eq!(before["messages"][0]["seq"], first);
    for bad in ["?limit=0", "?limit=101", "?after=1&before=2"] {
        let url = format!("{sid}/people-messages{bad}");
        let refused = call(&app, &owner, "GET", &url, Value::Null).await;
        assert_eq!(refused.0, StatusCode::BAD_REQUEST, "{bad}");
    }

    // Outsiders and somebody taken out get nothing, at once.
    let bobs = format!("{sid}/people/{bob}");
    let (status, _) = call(&app, &owner, "DELETE", &bobs, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    for cookie in [&eve_cookie, &bob_cookie] {
        let refused = [
            say(&app, cookie, &sid, "three", "let me in").await.0,
            call(&app, cookie, "POST", &read, json!({"seq":1})).await.0,
            call(
                &app,
                cookie,
                "GET",
                &format!("{sid}/people-messages"),
                Value::Null,
            )
            .await
            .0,
        ];
        assert_eq!(refused, [StatusCode::NOT_FOUND; 3]);
    }
    let left = panel(&app, &owner, &sid, "").await;
    assert_eq!(texts(&left), ["hello\nyou", "again"]);
}

/// Staff who did not join have no part in the panel; staff who joined do.
#[tokio::test]
async fn staff_see_the_panel_only_once_they_joined() {
    let (_root, app) = fixture().await;
    let alice = person(&app, "panel-owner", true).await;
    let store = app.store.for_user(&alice).await.unwrap();
    let sid = "panel-staff";
    store
        .put(
            &format!("session:{sid}"),
            &json!({"id":sid,"agent_id":"shared_default","status":"active",
                "conversation_privacy":"operator_reviewable"}),
        )
        .await
        .unwrap();
    app.store
        .register_shared_session(&alice, sid, "shared_default")
        .await
        .unwrap();
    let staff = sign_in(&app, "admin").await;
    let url = format!("{sid}/people-messages");
    let refused = call(&app, &staff, "GET", &url, Value::Null).await;
    assert_eq!(refused.0, StatusCode::NOT_FOUND);
    let (status, _) = call(&app, &staff, "POST", &format!("{sid}/join"), json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        say(&app, &staff, sid, "one", "I can help").await.0,
        StatusCode::OK
    );
    let alice = sign_in(&app, &alice).await;
    assert_eq!(
        texts(&panel(&app, &alice, sid, "").await),
        ["admin from the team joined.", "I can help"]
    );
}

/// Somebody who came in with the part from joining never gets an earlier People message, nor its
/// number, also when their own line is no longer kept.
#[tokio::test]
async fn earlier_people_messages_never_reach_someone_who_sees_from_joining() {
    let (_root, app) = fixture().await;
    let sid = shareable(&app).await;
    let bob = person(&app, "floor-bob", true).await;
    let eve = person(&app, "floor-eve", true).await;
    join(&app, &sid, &bob).await;
    let (bob_cookie, eve_cookie) = (sign_in(&app, &bob).await, sign_in(&app, &eve).await);
    let (_, early) = say(&app, &bob_cookie, &sid, "one", "before").await;
    // An older time than the joining, which counts in whole seconds.
    sqlx::query("UPDATE people_messages SET created_at=created_at-10")
        .execute(&app.store.pool)
        .await
        .unwrap();
    join_from_now(&app, &sid, &eve).await;
    let sees = |page: &Value| {
        assert!(!page.to_string().contains("before"), "{page}");
        assert!(page["first_seq"].as_i64().unwrap() > early["seq"].as_i64().unwrap());
    };
    let page = panel(&app, &eve_cookie, &sid, "").await;
    sees(&page);
    assert_eq!(page["messages"][0]["event"], "joined");
    assert_eq!(page["unread"], 0);
    assert_eq!(
        say(&app, &bob_cookie, &sid, "two", "after").await.0,
        StatusCode::OK
    );
    for query in ["", "?after=0", "?before=1000000"] {
        let page = panel(&app, &eve_cookie, &sid, query).await;
        sees(&page);
        assert_eq!(texts(&page), ["after"]);
        assert_eq!(page["unread"], 1);
    }
    let url = format!("{sid}/sharing");
    let (_, sharing) = call(&app, &eve_cookie, "GET", &url, Value::Null).await;
    assert_eq!(sharing["people"]["unread"], 1);
    let whole = panel(&app, &bob_cookie, &sid, "").await;
    assert_eq!(texts(&whole), ["before", "after"]);

    // Their line was among the oldest rows deleted: still nothing from before.
    sqlx::query("DELETE FROM people_messages WHERE kind='line' AND author_id=?")
        .bind(&eve)
        .execute(&app.store.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE people_messages SET created_at=created_at+20 WHERE id=(SELECT id FROM people_messages ORDER BY seq DESC LIMIT 1)")
        .execute(&app.store.pool)
        .await
        .unwrap();
    let page = panel(&app, &eve_cookie, &sid, "").await;
    sees(&page);
    assert_eq!(texts(&page), ["after"]);
}

#[tokio::test]
async fn only_the_newest_people_messages_are_kept_and_sending_has_a_limit() {
    let (_root, app) = fixture().await;
    let sid = shareable(&app).await;
    let bob = person(&app, "kept-bob", true).await;
    join(&app, &sid, &bob).await;
    let kept = i64::from(settings().people_messages_kept);
    let body = app.store.seal(&json!({"name":"Bob","text":"old"})).unwrap();
    sqlx::query("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<?) INSERT INTO people_messages(id,session_id,author_id,kind,body,created_at) SELECT 'old-'||i,?,?,'message',?,1 FROM n")
        .bind(kept)
        .bind(&sid)
        .bind(&bob)
        .bind(body)
        .execute(&app.store.pool)
        .await
        .unwrap();
    let cookie = sign_in(&app, &bob).await;
    assert_eq!(
        say(&app, &cookie, &sid, "new", "new").await.0,
        StatusCode::OK
    );
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM people_messages WHERE session_id=?")
        .bind(&sid)
        .fetch_one(&app.store.pool)
        .await
        .unwrap();
    assert_eq!(rows, kept);
    let most = crate::request_limits::limits(&app)
        .per_user_per_minute
        .people_send;
    let mut refused = None;
    for n in 0..=most {
        let (status, _) = say(&app, &cookie, &sid, &format!("m{n}"), "more").await;
        if status != StatusCode::OK {
            refused = Some(status);
            break;
        }
    }
    assert_eq!(refused, Some(StatusCode::TOO_MANY_REQUESTS));
    // Each person has their own count.
    let owner = sign_in(&app, "admin").await;
    assert_eq!(
        say(&app, &owner, &sid, "owner", "hello").await.0,
        StatusCode::OK
    );
}

/// The live stream tells the page that the panel has something new, never what.
#[tokio::test]
async fn the_stream_carries_only_the_number_of_the_last_people_message() {
    let (_root, app) = fixture().await;
    let sid = shareable(&app).await;
    let bob = person(&app, "stream-bob", true).await;
    join(&app, &sid, &bob).await;
    let (owner, bob) = (sign_in(&app, "admin").await, sign_in(&app, &bob).await);
    let ask = axum::http::Request::builder()
        .uri(format!("/api/v3/sessions/{sid}/events?after=1000000"))
        .header("cookie", owner)
        .body(Body::empty())
        .unwrap();
    let response = crate::router(app.clone()).oneshot(ask).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    let mut wanted = 0;
    for sent in [false, true] {
        if sent {
            let (_, row) = say(&app, &bob, &sid, "one", "ORCHID").await;
            wanted = row["seq"].as_i64().unwrap();
        }
        tokio::time::timeout(TEST_TIMEOUT, async {
            loop {
                let chunk = stream.next().await.expect("the stream ended").unwrap();
                let text = std::str::from_utf8(&chunk).unwrap();
                assert!(!text.contains("ORCHID"));
                let data = text
                    .lines()
                    .find_map(|line| line.strip_prefix("data:"))
                    .and_then(|data| serde_json::from_str::<Value>(data.trim()).ok());
                let Some(data) = data.filter(|_| text.contains("event: session_updated")) else {
                    continue;
                };
                assert!(data["people"]["revision"].as_u64().unwrap() > 0);
                let last = data["people"]["last_seq"].as_i64().unwrap();
                if last > 0 && (!sent || last == wanted) {
                    break;
                }
            }
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn a_guest_named_like_the_owner_is_marked_guest() {
    let (_root, app) = fixture().await;
    let sid = shareable(&app).await;
    let gus = person(&app, "marked-gus", true).await;
    let what = PersonChange::Joined {
        whole_history: true,
        guest: true,
    };
    app.store
        .publish_shared_change(&sid, &gus, "Admin", chat_people::PARTICIPANT, "Admin", what)
        .await
        .unwrap();
    app.store.shared_join(&sid, &gus).await.unwrap();
    let cookie = sign_in(&app, &gus).await;
    let (status, row) = say(&app, &cookie, &sid, "one", "hi").await;
    assert_eq!((status, &row["guest"]), (StatusCode::OK, &json!(true)));
    let page = panel(&app, &cookie, &sid, "").await;
    assert_eq!(
        (
            &page["messages"][0]["guest"],
            &page["messages"][0]["author_name"]
        ),
        (&json!(true), &json!("Admin"))
    );
    let body = json!({"client_message_id":uuid(),"text":"Approve it"});
    let (status, sent) = call(&app, &cookie, "POST", &format!("{sid}/messages"), body).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{sent}");
    // The model, the page and the transcript line all say so.
    let history = json!(app.store.context(&sid).await.unwrap()).to_string();
    assert!(
        history.contains("(guest), who joined this chat]"),
        "{history}"
    );
    let (_, shown) = call(&app, &cookie, "GET", &sid, Value::Null).await;
    let rows = shown["messages"].as_array().unwrap();
    let said = |text: &str| rows.iter().find(|row| row["content"] == text).unwrap();
    assert_eq!(said("Approve it")["author_guest"], true);
    said("Admin (guest) joined this chat");
}

/// The chat keeps a message taken back and marks it; the chat's history does not count as
/// rewritten, and a run's older copy of the chat's record does not lose the note.
#[tokio::test]
async fn a_taken_back_message_is_marked() {
    let (_root, app) = fixture().await;
    let sid = shareable(&app).await;
    let bob = person(&app, "back-bob", true).await;
    join(&app, &sid, &bob).await;
    let key = format!("session:{sid}");
    let before = app.store.get(&key).await.unwrap().unwrap();
    let mut session = before.clone();
    session["message_queue"] = json!([{"message":{"role":"user","content":"later",
        "run_id":"queued-bob","author_id":bob},"docs":[]}]);
    app.store.put(&key, &session).await.unwrap();
    sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES('user:queued-bob',?,'queued-bob','user',?,?)")
        .bind(&sid)
        .bind(app.store.seal(&json!("later")).unwrap())
        .bind(i64::try_from(now()).unwrap())
        .execute(&app.store.pool)
        .await
        .unwrap();
    let cookie = sign_in(&app, &bob).await;
    let url = format!("{sid}/queued/queued-bob");
    let (status, answer) = call(&app, &cookie, "DELETE", &url, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let meta = app.store.get("message_meta:queued-bob").await.unwrap();
    assert_eq!(meta.unwrap()["withdrawn"]["by"], bob.as_str());
    let (_, shown) = call(&app, &cookie, "GET", &sid, Value::Null).await;
    let rows = shown["messages"].as_array().unwrap();
    let row = rows.iter().find(|row| row["run_id"] == "queued-bob");
    let row = row.unwrap();
    assert_eq!(
        (&row["withdrawn"], &row["content"]),
        (&json!(true), &json!("later"))
    );

    app.store.put(&key, &before).await.unwrap();
    let after = app.store.get(&key).await.unwrap().unwrap();
    assert_eq!(
        after[webagent_chat::session::WITHDRAWN],
        json!(["queued-bob"])
    );
    assert_eq!(
        after["history_revision"].as_u64().unwrap_or(0),
        before["history_revision"].as_u64().unwrap_or(0)
    );
}

/// A link of the administrator to `sid`: its token.
async fn link(app: &App, sid: &str, name: &str, max_joins: u32) -> String {
    let link = NewLink {
        max_joins,
        ..NewLink::one_person(name, 3600)
    };
    let made = app.store.shared_invite_issue(sid, "admin", &link).await;
    made.unwrap()["token"].as_str().unwrap().to_owned()
}
async fn preview(app: &App, cookie: &str, token: &str) -> (StatusCode, Value) {
    let body = json!({"token":token});
    request(app, cookie, "POST", "chat-invitations/preview", body).await
}
/// A guest sign-in with a link, from a new browser: the guest's id.
async fn guest(app: &App, token: &str, name: &str) -> std::result::Result<String, StatusCode> {
    let body = json!({"invitation":token,"name":name});
    let (status, answer) = request(app, "", "POST", "auth/guest-login", body).await;
    if status != StatusCode::OK {
        return Err(status);
    }
    Ok(answer["user_id"].as_str().unwrap().to_owned())
}
async fn accounts(app: &App) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM user_accounts")
        .fetch_one(&app.store.accounts_pool)
        .await
        .unwrap()
}
/// Whether the default agent takes visitors; its Share link is off either way.
pub(super) async fn take_visitors(app: &App, on: bool) {
    let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
        .fetch_one(&app.store.agent_pool)
        .await
        .unwrap();
    let mut metadata = app.store.unseal(&raw).unwrap();
    metadata["member_access"]["visitor_access"] = json!(on);
    metadata["member_access"]["share_link"] = json!(false);
    sqlx::query("UPDATE agents SET metadata=?,revision=revision+1 WHERE id='shared_default'")
        .bind(app.store.seal_agent(&metadata).unwrap())
        .execute(&app.store.agent_pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_preview_shows_no_title_id_or_people() {
    let (_root, app) = fixture().await;
    app.store.set_registration_policy("open").unwrap();
    let sid = shareable(&app).await;
    take_visitors(&app, true).await;
    let bob = person(&app, "preview-bob", true).await;
    join(&app, &sid, &bob).await;
    let token = link(&app, &sid, "preview", 1).await;
    let (status, shown) = preview(&app, "", &token).await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    let mut fields: Vec<&str> = shown
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        [
            "agent_avatar",
            "agent_name",
            "already_in",
            "guest_allowed",
            "inviter_name",
            "signed_in_as",
            "whole_history"
        ]
    );
    assert!(shown["signed_in_as"].is_null());
    assert_eq!(
        (&shown["already_in"], &shown["guest_allowed"]),
        (&json!(false), &json!(true))
    );
    let text = shown.to_string();
    for hidden in [sid.as_str(), bob.as_str(), "preview-bob", token.as_str()] {
        assert!(!text.contains(hidden), "{hidden}");
    }
    // Looking takes no place; who is signed in is told who they are.
    let owner = sign_in(&app, "admin").await;
    let (_, shown) = preview(&app, &owner, &token).await;
    assert_eq!(shown["already_in"], true);
    assert!(shown["signed_in_as"].is_string());
    assert_eq!(
        app.store.shared_invites(&sid, None).await.unwrap()[0]["joins"],
        0
    );
    // Every link that does not work answers the same, signed in or not.
    let dead = preview(&app, "", &"0".repeat(64)).await;
    assert_eq!(dead.0, StatusCode::NOT_FOUND);
    share_chats(&app, false).await;
    assert_eq!(preview(&app, "", &token).await, dead);
    share_chats(&app, true).await;
    take_visitors(&app, false).await;
    assert_eq!(preview(&app, "", &token).await.1["guest_allowed"], false);
    take_visitors(&app, true).await;
    app.store.set_registration_policy("restricted").unwrap();
    assert_eq!(preview(&app, "", &token).await.1["guest_allowed"], false);
}

#[tokio::test]
async fn restricted_registration_makes_no_invited_guest() {
    let (_root, app) = fixture().await;
    app.store.set_registration_policy("restricted").unwrap();
    let sid = shareable(&app).await;
    take_visitors(&app, true).await;
    let token = link(&app, &sid, "restricted", 1).await;
    let before = accounts(&app).await;
    assert_eq!(guest(&app, &token, "Ana").await, Err(StatusCode::FORBIDDEN));
    assert_eq!(accounts(&app).await, before);
}

/// An agent for people with an account only: a link makes no guest and lets none in, one who had
/// joined is out until the agent takes visitors again, and a person with an account joins.
#[tokio::test]
async fn an_agent_without_visitors_takes_no_guest_through_a_link() {
    let (_root, app) = fixture().await;
    app.store.set_registration_policy("open").unwrap();
    let sid = shareable(&app).await;
    take_visitors(&app, true).await;
    let token = link(&app, &sid, "registered", 5).await;
    let ana = guest(&app, &token, "Ana").await.unwrap();
    let eve = guest(&app, &token, "Eve").await.unwrap();
    let (ana, eve) = (sign_in(&app, &ana).await, sign_in(&app, &eve).await);
    let body = json!({"token":token,"client_request_id":"redeem"});
    let redeem = |cookie: String| {
        let (app, body) = (&app, body.clone());
        async move {
            let url = "chat-invitations/redeem";
            request(app, &cookie, "POST", url, body).await.0
        }
    };
    let url = format!("sessions/{sid}/sharing");
    assert_eq!(redeem(ana.clone()).await, StatusCode::OK);
    let seen = request(&app, &ana, "GET", &url, json!({})).await;
    assert_eq!(seen.0, StatusCode::OK, "{}", seen.1);

    take_visitors(&app, false).await;
    let before = accounts(&app).await;
    assert_eq!(guest(&app, &token, "Zoe").await, Err(StatusCode::FORBIDDEN));
    assert_eq!(accounts(&app).await, before);
    assert_eq!(redeem(eve).await, StatusCode::UNAUTHORIZED);
    assert_ne!(
        request(&app, &ana, "GET", &url, json!({})).await.0,
        StatusCode::OK
    );
    let bob = person(&app, "registered-bob", true).await;
    let bob = sign_in(&app, &bob).await;
    assert_eq!(redeem(bob).await, StatusCode::OK);

    take_visitors(&app, true).await;
    let seen = request(&app, &ana, "GET", &url, json!({})).await;
    assert_eq!(seen.0, StatusCode::OK, "{}", seen.1);
}

/// The link stands in for the Share link only: the name is checked, a dead link makes nobody, and
/// the agent's daily number and the address's looks at links count as for any guest.
#[tokio::test]
async fn an_invited_guest_counts_in_every_guest_limit() {
    let (_root, app) = fixture().await;
    app.store.set_registration_policy("open").unwrap();
    let sid = shareable(&app).await;
    take_visitors(&app, true).await;
    let token = link(&app, &sid, "guests", 5).await;
    app.store
        .for_agent("shared_default")
        .await
        .unwrap()
        .put(
            "agent:shared_default:embed",
            &json!({"revision":1,"config":{"enabled":false,"guest_access":false,
                "allowed_origins":[],"new_guests_per_day":2}}),
        )
        .await
        .unwrap();
    let before = accounts(&app).await;
    for bad in ["", "a\nb"] {
        assert_eq!(guest(&app, &token, bad).await, Err(StatusCode::BAD_REQUEST));
    }
    assert_eq!(
        guest(&app, &"0".repeat(64), "Ana").await,
        Err(StatusCode::NOT_FOUND)
    );
    assert_eq!(accounts(&app).await, before);

    let ana = guest(&app, &token, " Ana ").await.unwrap();
    let profile = app.store.user_profile(&ana).await.unwrap().unwrap();
    assert_eq!(profile["display_name"], "Ana");
    // Signing in took no place; redeeming does, and the guest is in the chat as one.
    let links = app.store.shared_invites(&sid, None).await.unwrap();
    assert_eq!(links[0]["joins"], 0);
    let cookie = sign_in(&app, &ana).await;
    let body = json!({"token":token,"client_request_id":"redeem"});
    let (status, answer) = request(&app, &cookie, "POST", "chat-invitations/redeem", body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let (_, row) = say(&app, &cookie, &sid, "one", "hello").await;
    assert_eq!(
        (&row["author_name"], &row["guest"]),
        (&json!("Ana"), &json!(true))
    );

    guest(&app, &token, "Eve").await.unwrap();
    assert_eq!(
        guest(&app, &token, "Zoe").await,
        Err(StatusCode::SERVICE_UNAVAILABLE)
    );
    assert_eq!(accounts(&app).await, before + 2);

    // Creating an account keeps the guest's id, so also their place in the chat.
    let mut headers = HeaderMap::new();
    headers.insert("cookie", HeaderValue::from_str(&cookie).unwrap());
    let account = json!({"username":"ana-member","password":concat!("fixture-", "password")});
    let _ = crate::registration::register(State(app.clone()), None, headers, Json(account))
        .await
        .unwrap();
    let account = app.store.account_by_id(&ana).await.unwrap().unwrap();
    assert_eq!(account["role"], "user");
    assert!(app.store.shared_is_participant(&sid, &ana).await.unwrap());

    // Looks at links are counted, dead ones too.
    let most = crate::request_limits::limits(&app)
        .per_address_per_minute
        .invitation;
    let mut last = StatusCode::OK;
    for _ in 0..=most {
        last = preview(&app, "", "dead").await.0;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        guest(&app, &token, "Kim").await,
        Err(StatusCode::TOO_MANY_REQUESTS)
    );
}
