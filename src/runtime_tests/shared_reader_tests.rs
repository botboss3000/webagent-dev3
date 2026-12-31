//! What somebody who sees a shared chat only from joining can read: nothing of the part before,
//! on any route or in the live stream (docs/shared-conversations.md); and how joined chats look in
//! the lists of all chats.
use super::shared_choices_tests::{call, change, join, person, request, sign_in};
use super::*;
use crate::api::route_guard_table::GUARDED;
use crate::store::shared_chat::PersonChange;
#[allow(unused_imports)]
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_chat_host_storage::SharedChatStore;

/// A word that everything from before the join holds, and nothing after it.
const EARLIER: &str = "zebrafish";
/// "The zebrafish list", as an upload sends it.
const EARLIER_FILE: &str = "VGhlIHplYnJhZmlzaCBsaXN0";
const BUILD: &str = "earlier-build";
/// A picture of one pixel.
const PICTURE: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

/// A chat with an earlier part, Bob in it from joining and Eve in it with the whole chat.
struct Chat {
    sid: String,
    /// The owner's run of the earlier part.
    old: String,
    /// The file of the earlier part.
    file: String,
    owner: String,
    bob: String,
    eve: String,
}

/// `user` comes in and sees the chat from this moment.
async fn join_from_now(app: &App, sid: &str, user: &str) {
    app.store
        .register_shared_session("admin", sid, "shared_default")
        .await
        .unwrap();
    let what = PersonChange::Joined {
        whole_history: false,
        guest: false,
    };
    change(app, sid, user, what).await;
    app.store.shared_join(sid, user).await.unwrap();
}

/// Everything a run of the earlier part can leave in the chat.
async fn leave_traces(app: &App, sid: &str, old: &str) {
    let docs = [
        (
            format!("base_component:{sid}:panel"),
            json!({"schema_version":1,"revision":1,"kind":"component","id":"panel",
                "session_id":sid,"updated_by_run":old,"created_at":1,"after_seq":0,
                "origin":{"run_id":old,"call_id":"call"},
                "artifact":{"id":"panel","type":"choice","title":EARLIER,"placement":"inline",
                    "data":{"prompt":EARLIER,"options":[{"id":"option-1","label":EARLIER},
                        {"id":"option-2","label":"Other"}]},
                    "lifecycle":{},"authority":"user_reply"}}),
        ),
        (
            webagent_engine::runtime::build_tasks::record_key(sid),
            json!({"tasks":[{"task_id":BUILD,"name":EARLIER,"run_id":old,"created_at":1,
                "updated_at":1,"jobs":[{"job_id":"job","kind":"check","status":"completed",
                    "run_id":old}]}]}),
        ),
        (
            format!("followup_queue:{sid}"),
            json!({"schema_version":1,"session_id":sid,"revision":1,"held":false,
                "entries":[{"id":old,"revision":1,"content":EARLIER,"context_content":EARLIER,
                    "attachments":[],"choice":"steer","status":"delivered"}]}),
        ),
        (
            "action:earlier".to_owned(),
            json!({"id":"earlier","session_id":sid,"run_id":old,"agent_id":"shared_default",
                "tool":"file_write","requester":"admin","state":"completed","created_at":1,
                "updated_at":1,"arguments":{"content":EARLIER},"requests":[{"text":EARLIER}]}),
        ),
    ];
    for (key, value) in docs {
        app.store.put(&key, &value).await.unwrap();
    }
    sqlx::query("INSERT INTO action_index(id,resource,intent_key,state) VALUES(?,?,?,?)")
        .bind("earlier")
        .bind("fixture")
        .bind("fixture")
        .bind("completed")
        .execute(&app.store.pool)
        .await
        .unwrap();
    let plan = json!({"title":EARLIER,"sections":[{"title":EARLIER,"body":EARLIER}]});
    let plan = app.store.seal(&plan).unwrap();
    sqlx::query("INSERT INTO session_artifacts(session_id,artifact_id,kind,revision,run_id,bytes,body,created_at,updated_at) VALUES(?,'plan','plan',1,?,?,?,1,1)")
        .bind(sid)
        .bind(old)
        .bind(plan.len() as i64)
        .bind(&plan)
        .execute(&app.store.pool)
        .await
        .unwrap();
    let key = format!("session:{sid}");
    let mut session = app.store.get(&key).await.unwrap().unwrap();
    session["flag"] = json!("complete");
    session["flag_source"] = json!("agent");
    session["flag_run_id"] = json!(old);
    session["notification"] = json!(EARLIER);
    app.store.put(&key, &session).await.unwrap();
}

async fn chat(app: &App, name: &str) -> Chat {
    let body = json!({"client_request_id":uuid(),"title":format!("The {EARLIER} plan")});
    let created = create_session(State(app.clone()), Json(body))
        .await
        .unwrap();
    let sid = created.0["id"].as_str().unwrap().to_owned();
    share_chats(app, true).await;
    let owner = sign_in(app, "admin").await;
    let file = uuid();
    let body = json!({"client_upload_id":file,"name":format!("{EARLIER}.txt"),
        "media_type":"text/plain","data":EARLIER_FILE});
    let _ = crate::api::upload(State(app.clone()), Path(sid.clone()), Json(body))
        .await
        .unwrap();
    let body = json!({"client_message_id":uuid(),"text":format!("Buy a {EARLIER}"),
        "attachment_ids":[file]});
    let (_, Json(sent)) = send(State(app.clone()), Path(sid.clone()), Json(body))
        .await
        .unwrap();
    let old = sent["run_id"].as_str().unwrap().to_owned();
    let body = json!({"client_request_id":uuid()});
    let (status, answer) = request(app, &owner, "POST", &format!("runs/{old}/cancel"), body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let body = json!({"request_id":uuid(),"expected_revision":0,
        "section":{"title":EARLIER},"steps":[{"label":EARLIER}]});
    let (status, answer) = call(app, &owner, "POST", &format!("{sid}/tasks"), body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    let bob = person(app, &format!("{name}-bob"), true).await;
    let eve = person(app, &format!("{name}-eve"), true).await;
    join_from_now(app, &sid, &bob).await;
    join(app, &sid, &eve).await;
    let bob = sign_in(app, &bob).await;
    let eve = sign_in(app, &eve).await;
    let body = json!({"client_message_id":uuid(),"text":"Hello from Bob"});
    let (status, answer) = call(app, &bob, "POST", &format!("{sid}/messages"), body).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{answer}");
    leave_traces(app, &sid, &old).await;
    Chat {
        sid,
        old,
        file,
        owner,
        bob,
        eve,
    }
}

/// The whole answer as text, whatever its type.
async fn read(app: &App, cookie: &str, url: &str) -> (StatusCode, String) {
    let request = axum::http::Request::builder()
        .uri(url)
        .header("cookie", cookie)
        .body(Body::empty())
        .unwrap();
    let response = crate::router(app.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = tokio::time::timeout(
        TEST_TIMEOUT,
        axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024),
    )
    .await
    .unwrap_or_else(|_| panic!("{url} did not end"))
    .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// `path` with every name in braces filled in; `id` stands for `{id}`.
fn filled(path: &str, chat: &Chat, id: &str) -> String {
    path.split('/')
        .map(|part| match part {
            "{sid}" => chat.sid.as_str(),
            "{rid}" => chat.old.as_str(),
            "{aid}" => chat.file.as_str(),
            "{id}" => id,
            "{task_id}" => BUILD,
            part if part.starts_with('{') => "fixture",
            part => part,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Walks the route list the live router is checked against, so a new route is read here too.
/// Only the live stream is left out: it does not end, and has its own test below.
#[tokio::test]
async fn no_route_shows_the_earlier_part() {
    let (_root, app) = fixture().await;
    let chat = chat(&app, "routes").await;
    let mut urls = Vec::new();
    for path in GUARDED.lines().filter_map(|line| line.strip_prefix("GET ")) {
        let path = path.trim();
        if path == "/api/v3/sessions/{id}/events"
            || !["{sid}", "{id}", "{rid}"]
                .iter()
                .any(|name| path.contains(name))
        {
            continue;
        }
        if path.starts_with("/api/v3/sessions/{id}") || !path.contains("{id}") {
            urls.push(filled(path, &chat, &chat.sid));
        } else {
            // What the id names is the route's own matter: try everything Bob could know.
            for id in [
                chat.sid.as_str(),
                chat.old.as_str(),
                chat.file.as_str(),
                "shared_default",
                "earlier",
            ] {
                urls.push(filled(path, &chat, id));
            }
        }
    }
    let snapshot = format!("/api/v3/sessions/{}", chat.sid);
    assert!(urls.contains(&snapshot));
    for query in [
        "view=summary",
        "view=news",
        "view=work",
        "view=panels",
        "tail=1",
        "since=0&history_revision=0",
        "since=0&history_revision=0&runs_after=other.0.j",
        "before=1000000&history_revision=0",
        "before=2&history_revision=0",
    ] {
        urls.push(format!("{snapshot}?{query}"));
    }
    urls.push(format!("{snapshot}/issues?limit=100"));
    for list in ["sessions", "sessions/stats", "sessions/search?q=zebrafish"] {
        urls.push(format!("/api/v3/{list}"));
    }
    for url in &urls {
        let (status, text) = read(&app, &chat.bob, url).await;
        assert_ne!(status, StatusCode::TOO_MANY_REQUESTS, "{url}");
        // A search may say back what was asked.
        let shown = if url.contains("/search?") {
            text.contains(&chat.sid)
        } else {
            text.contains(EARLIER)
        };
        assert!(!shown, "{url} shows the earlier part: {text}");
    }

    // The other side: the same reads give it to the owner, and the chat's to Eve.
    let build = format!("/build-tasks/{BUILD}");
    let file = format!("/attachments/{}", chat.file);
    let content = format!("{file}/content");
    for (cookie, pages) in [
        (
            &chat.owner,
            vec![
                "",
                "?view=summary",
                "?view=panels",
                "?tail=1",
                "/first-message",
                "/tasks",
                "/build-tasks",
                build.as_str(),
                "/actions",
                file.as_str(),
                content.as_str(),
            ],
        ),
        (
            &chat.eve,
            vec![
                "",
                "?view=summary",
                "/first-message",
                "/tasks",
                file.as_str(),
                content.as_str(),
            ],
        ),
    ] {
        for page in pages {
            let (status, text) = read(&app, cookie, &format!("{snapshot}{page}")).await;
            assert_eq!(status, StatusCode::OK, "{page}: {text}");
            assert!(text.contains(EARLIER), "{page}: {text}");
        }
    }

    // Each part of the chat's own answer is there for the owner and left out for Bob, who still
    // has his own part.
    let (_, whole) = call(&app, &chat.owner, "GET", &chat.sid, Value::Null).await;
    let (_, part) = call(&app, &chat.bob, "GET", &chat.sid, Value::Null).await;
    for field in ["components", "artifacts", "queue"] {
        assert_eq!(whole[field].as_array().unwrap().len(), 1, "{field}");
        assert_eq!(part[field], json!([]), "{field}");
    }
    assert_eq!(whole["runs"].as_array().unwrap().len(), 2);
    assert_eq!(part["runs"].as_array().unwrap().len(), 1);
    assert_ne!(part["runs"][0]["id"], chat.old.as_str());
    assert!(!whole["task_list"].is_null() && part["task_list"].is_null());
    assert!(part["session"]["flag"].is_null());
    assert!(part["messages"].to_string().contains("Hello from Bob"));
    let (status, first) = read(&app, &chat.bob, &format!("{snapshot}/first-message")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(first.contains("Hello from Bob"), "{first}");
}

/// Nor does a request that changes something say it back, or reach what Bob cannot see.
#[tokio::test]
async fn no_change_reaches_or_repeats_the_earlier_part() {
    let (_root, app) = fixture().await;
    let chat = chat(&app, "writes").await;
    let (sid, old) = (&chat.sid, &chat.old);
    let before = app.run(old).await.unwrap()["status"].clone();
    let fresh = || json!({"client_request_id":uuid()});
    let answer = json!({"answer":{"option_id":"option-1"},"revision":1,"client_message_id":uuid()});
    let steps = json!({"request_id":uuid(),"expected_revision":0,"section":{"title":"Mine"},
        "steps":[{"label":"Mine"}]});
    for (url, body, expected) in [
        (format!("runs/{old}/cancel"), fresh(), 404),
        (format!("runs/{old}/retry"), fresh(), 404),
        (
            format!("sessions/{sid}/attachments/{}/describe", chat.file),
            json!({}),
            404,
        ),
        (
            format!("sessions/{sid}/components/panel/answer"),
            answer,
            404,
        ),
        (
            format!("sessions/{sid}/components/panel/dismiss"),
            json!({}),
            404,
        ),
        (format!("sessions/{sid}/tasks"), steps, 403),
    ] {
        let (status, answer) = request(&app, &chat.bob, "POST", &url, body).await;
        assert_eq!(status.as_u16(), expected, "{url}: {answer}");
        assert!(!answer.to_string().contains(EARLIER), "{url}: {answer}");
    }
    // Bob attaches a picture of his own: it stays without a description, he takes it back, and
    // Eve cannot.
    let mine = uuid();
    let body = json!({"client_upload_id":mine,"name":"mine.png","media_type":"image/png",
        "data":PICTURE});
    let url = format!("{sid}/attachments");
    let (status, answer) = call(&app, &chat.bob, "POST", &url, body).await;
    assert!(status.is_success(), "{answer}");
    let url = format!("{sid}/attachments/{mine}");
    let described = format!("{url}/describe");
    for (cookie, method, url, expected) in [
        (&chat.eve, "POST", &described, 404),
        (&chat.bob, "POST", &described, 200),
        (&chat.eve, "DELETE", &url, 404),
        (&chat.bob, "DELETE", &url, 200),
    ] {
        let (status, answer) = call(&app, cookie, method, url, json!({})).await;
        assert_eq!(status.as_u16(), expected, "{method} {url}: {answer}");
    }
    // Reporting is for operators: Bob is refused for his level, an operator who joined later
    // because the run is not in their part.
    let cy = person(&app, "writes-cy", false).await;
    app.store
        .assign_agent_membership(
            "admin",
            &cy,
            "shared_default",
            access::Relationship::Member,
            true,
            0,
        )
        .await
        .unwrap();
    join_from_now(&app, sid, &cy).await;
    let cy = sign_in(&app, &cy).await;
    let url = format!("sessions/{sid}/runs/{old}/report");
    for (cookie, expected) in [(&chat.bob, 403), (&cy, 404)] {
        let (status, answer) = request(&app, cookie, "POST", &url, fresh()).await;
        assert_eq!(status.as_u16(), expected, "{answer}");
        assert!(!answer.to_string().contains(EARLIER), "{answer}");
    }
    // A file of the earlier part does not come along with a message of his.
    let body = json!({"client_message_id":uuid(),"text":"See this","attachment_ids":[chat.file]});
    let url = format!("{sid}/messages");
    let (status, answer) = call(&app, &chat.bob, "POST", &url, body).await;
    assert!(!status.is_success(), "{answer}");
    assert!(!answer.to_string().contains(EARLIER), "{answer}");
    assert_eq!(app.run(old).await.unwrap()["status"], before);
}

/// The live stream of the chat, from its first message on, until `until` was sent and the chat's
/// own row too.
async fn streamed(app: &App, cookie: &str, sid: &str, until: &str) -> String {
    let request = axum::http::Request::builder()
        .uri(format!("/api/v3/sessions/{sid}/events?after=0"))
        .header("cookie", cookie)
        .body(Body::empty())
        .unwrap();
    let response = crate::router(app.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    let mut text = String::new();
    tokio::time::timeout(TEST_TIMEOUT, async {
        while !(text.contains("session_updated") && text.contains(until)) {
            let chunk = stream.next().await.expect("the stream ended").unwrap();
            text.push_str(&String::from_utf8_lossy(&chunk));
        }
    })
    .await
    .expect("the stream sent too little");
    text
}

#[tokio::test]
async fn the_stream_starts_at_the_readers_own_part() {
    let (_root, app) = fixture().await;
    let chat = chat(&app, "stream").await;
    let bobs = streamed(&app, &chat.bob, &chat.sid, "Hello from Bob").await;
    assert!(!bobs.contains(EARLIER), "{bobs}");
    assert!(bobs.contains("Chat with "), "{bobs}");
    let owners = streamed(&app, &chat.owner, &chat.sid, "Hello from Bob").await;
    assert!(owners.contains(&format!("Buy a {EARLIER}")), "{owners}");
}

/// The row of chat `sid` in the answer of `url`.
async fn listed(app: &App, cookie: &str, url: &str, sid: &str) -> Option<Value> {
    let (status, answer) = request(app, cookie, "GET", url, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{url}: {answer}");
    let rows = answer["sessions"].as_array().unwrap();
    assert!(rows.iter().filter(|row| row["id"] == sid).count() < 2);
    rows.iter().find(|row| row["id"] == sid).cloned()
}

#[tokio::test]
async fn the_list_of_all_chats_has_those_a_person_joined() {
    let (_root, app) = fixture().await;
    let alone = conversation(&app).await;
    queued(&app, &alone).await;
    let chat = chat(&app, "rows").await;
    let title = format!("The {EARLIER} plan");
    for url in ["sessions/stats", "sessions"] {
        let bobs = listed(&app, &chat.bob, url, &chat.sid).await.unwrap();
        let owner = bobs["owner_name"].as_str().unwrap();
        assert_eq!(bobs["title"], format!("Chat with {owner}"), "{url}");
        assert_eq!(bobs["shared"], true, "{url}");
        assert_eq!(bobs["can_delete"], false, "{url}");
        assert!(bobs["usage"].is_null() && bobs["flag"].is_null(), "{url}");
        let eves = listed(&app, &chat.eve, url, &chat.sid).await.unwrap();
        assert_eq!(eves["title"], title, "{url}");
        let owners = listed(&app, &chat.owner, url, &chat.sid).await.unwrap();
        assert_eq!(owners["title"], title, "{url}");
        assert_eq!(owners["shared_with"], true, "{url}");
        let alone_row = listed(&app, &chat.owner, url, &alone).await.unwrap();
        assert!(alone_row["shared_with"].is_null(), "{url}");
        assert!(listed(&app, &chat.bob, url, &alone).await.is_none());
    }
    // Joined chats are on the first page of the open ones only.
    for url in [
        "sessions/stats?status=archived",
        "sessions/stats?offset=100",
    ] {
        assert!(listed(&app, &chat.bob, url, &chat.sid).await.is_none());
    }
}
