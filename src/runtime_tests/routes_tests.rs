//! Runtime acceptance tests: Authenticated HTTP routes: auth, CSRF, sessions, messaging, diagnostics and state views.
use super::*;
use crate::store::session::ChatSessionStoreExt;
use crate::store::StoreRootExt;
use webagent_access_host_storage::AccessRepositoryStore;

#[tokio::test]
async fn ui_config_serves_app_ui_without_chat_ui_and_requires_auth() {
    let (_root, app) = fixture().await;
    let request = |cookie: Option<String>| {
        let mut builder = Request::builder().uri("/api/v3/auth/ui-config");
        if let Some(cookie) = cookie {
            builder = builder.header("cookie", cookie);
        }
        builder.body(Body::empty()).unwrap()
    };
    assert_eq!(
        router(app.clone())
            .oneshot(request(None))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let token = crate::runtime_tests::new_cookie();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(token))),
            &json!({"csrf":"fixture","expires":now()+3600,"generation":"fixture-generation"}),
        )
        .await
        .unwrap();
    let response = router(app.clone())
        .oneshot(request(Some(format!("v3_session={token}"))))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    // JSON with an ETag: the browser may keep it but must revalidate each use.
    assert_eq!(response.headers()["cache-control"], "private, no-cache");
    assert!(response.headers().contains_key("etag"));
    let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let config: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        config.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["app_ui"]
    );
    assert!(config["app_ui"]["feedback"]["enabled"].is_boolean());
}

#[tokio::test]
#[cfg(feature = "administrator")]
async fn source_review_route_requires_auth_policy_and_existing_session() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let uri = format!("/api/v3/sessions/{sid}/source-review");
    let request = |path: &str, cookie: Option<&str>| {
        let mut builder = Request::builder().uri(path);
        if let Some(cookie) = cookie {
            builder = builder.header("cookie", cookie);
        }
        builder.body(Body::empty()).unwrap()
    };
    let response = router(app.clone())
        .oneshot(request(&uri, None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let token = crate::runtime_tests::new_cookie();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(token))),
            &json!({"csrf":"fixture","expires":now()+3600,"generation":"fixture-generation"}),
        )
        .await
        .unwrap();
    let cookie = format!("v3_session={token}");
    let unknown = format!("/api/v3/sessions/{}/source-review", uuid());
    let response = router(app.clone())
        .oneshot(request(&unknown, Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    set_tool_permission(&app, "source_review", access::Permission::Off).await;
    let response = router(app.clone())
        .oneshot(request(&uri, Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    set_tool_permission(&app, "source_review", access::Permission::Ask).await;
    let response = router(app.clone())
        .oneshot(request(&uri, Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    set_tool_permission(&app, "source_review", access::Permission::Auto).await;
    app.store
        .put("control", &json!({"shutoff":true}))
        .await
        .unwrap();
    let response = router(app.clone())
        .oneshot(request(&uri, Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    app.store
        .put("control", &json!({"shutoff":false}))
        .await
        .unwrap();
    let listener = UnixListener::bind(&app.build_socket).unwrap();
    let expected_sid = sid.clone();
    let worker = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let call: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(call["name"], "source_review");
        assert_eq!(call["workspace"], expected_sid);
        let reply = json!({"id":call["id"],"status":"success",
            "status_output":" M src/main.rs","diff":"patch","truncated":false});
        let reply = test_rpc_reply(&call, reply);
        let reply = if call["name"] == "source_review" {
            json!({"id":reply["id"],"status":"success","output":reply})
        } else {
            reply
        };
        reader
            .get_mut()
            .write_all(format!("{reply}\n").as_bytes())
            .await
            .unwrap();
    });
    let response = router(app.clone())
        .oneshot(request(&uri, Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 2 * 1024 * 1024)
        .await
        .unwrap();
    let review: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(review["diff"], "patch");
    worker.await.unwrap();
}

#[tokio::test]
async fn authentication_and_csrf_protect_control_routes() {
    let (_root, app) = fixture().await;
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/api/v3/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let token = crate::runtime_tests::new_cookie();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(token))),
            &json!({"csrf":"expected","expires":now()+3600,"generation":"fixture-generation"}),
        )
        .await
        .unwrap();
    let request = |csrf: &str| {
        Request::builder()
            .method("PUT")
            .uri("/api/v3/control")
            .header("cookie", format!("v3_session={token}"))
            .header("content-type", "application/json")
            .header("x-csrf-token", csrf)
            .body(Body::from(
                r#"{"client_request_id":"control","shutoff":true}"#,
            ))
            .unwrap()
    };
    let response = router(app.clone()).oneshot(request("wrong")).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(!app.shutoff().await.unwrap());
    let response = router(app.clone())
        .oneshot(request("expected"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(app.shutoff().await.unwrap());
}

#[tokio::test]
async fn private_events_never_appear_in_chat_snapshot_or_cursor() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let before = snapshot(State(app.clone()), Path(sid.clone()))
        .await
        .unwrap()
        .0;
    assert_eq!(before["messages"].as_array().unwrap().len(), 1);
    let cursor = before["last_seq"].as_i64().unwrap();
    app.store
        .event(&sid, "delta", &json!({"run_id":id,"text":"draft"}))
        .await
        .unwrap();
    let after = snapshot(State(app.clone()), Path(sid.clone()))
        .await
        .unwrap()
        .0;
    assert_eq!(after["last_seq"], cursor);
    assert_eq!(after["messages"], before["messages"]);
    assert!(app
        .store
        .chat_events(&sid, cursor)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn sse_last_event_id_replays_only_chat_after_reconnect_cursor() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let cursor = app.store.chat_snapshot(&sid).await.unwrap().1;
    app.store
        .event(&sid, "delta", &json!({"run_id":id,"text":"draft"}))
        .await
        .unwrap();
    let mut run = app.run(&id).await.unwrap();
    run["status"] = json!("completed");
    run["turns"] = json!(1);
    app.store
        .save_run(
            &mut run,
            "model_output",
            &json!({
                "output":[{"type":"message","role":"assistant",
                    "content":[{"type":"output_text","text":"done"}]}],
                "terminal_text":"done"
            }),
        )
        .await
        .unwrap();
    let expected = app.store.chat_events(&sid, cursor).await.unwrap();
    assert_eq!(expected.len(), 1);
    let token = crate::runtime_tests::new_cookie();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(token))),
            &json!({"csrf":"fixture","expires":now()+3600,"generation":"fixture-generation"}),
        )
        .await
        .unwrap();
    let request = Request::builder()
        .uri(format!("/api/v3/sessions/{sid}/events?after=0"))
        .header("cookie", format!("v3_session={token}"))
        .header("last-event-id", cursor.to_string())
        .body(Body::empty())
        .unwrap();
    let response = router(app.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    let chunk = tokio::time::timeout(TEST_TIMEOUT, stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let text = std::str::from_utf8(&chunk).unwrap();
    let data = text
        .lines()
        .find_map(|line| line.strip_prefix("data:").map(str::trim))
        .unwrap();
    let event: Value = serde_json::from_str(data).unwrap();
    assert_eq!(event, expected[0]);
    assert_eq!(event["content"], "done");
    assert!(text
        .lines()
        .any(|line| line == format!("id: {}", expected[0]["seq"])));
    drop(stream);
}

/// The recheck reads the sign-in record again: the stream outlives a recheck while the sign-in
/// lives and ends at the first one after it is gone.
#[tokio::test]
async fn an_open_event_stream_ends_with_its_sign_in() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let token = crate::runtime_tests::new_cookie();
    let auth_key = format!("auth:{}", digest(&json!(token)));
    app.store
        .put_account_doc(
            &auth_key,
            &json!({"csrf":"fixture","expires":now()+3600,"generation":"fixture-generation"}),
        )
        .await
        .unwrap();
    let request = Request::builder()
        .uri(format!("/api/v3/sessions/{sid}/events"))
        .header("cookie", format!("v3_session={token}"))
        .body(Body::empty())
        .unwrap();
    let response = router(app.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    // The first frame describes the chat; a rename arrives only after a later recheck.
    for title in ["Test", "Renamed"] {
        if title == "Renamed" {
            let session = app.store.get(&key("session", &sid)).await.unwrap().unwrap();
            let patch = crate::store::session::SessionPatch {
                client_request_id: uuid(),
                expected_revision: session["metadata_revision"].as_u64().unwrap_or(0),
                title: Some(title.into()),
                pinned: None,
                settled: None,
                flag_dismissed: None,
                flag_run_id: None,
            };
            app.store.patch_session(&sid, &patch).await.unwrap();
        }
        tokio::time::timeout(TEST_TIMEOUT, async {
            loop {
                let chunk = stream.next().await.expect("the stream ended").unwrap();
                let text = std::str::from_utf8(&chunk).unwrap();
                if text.contains("event: session_updated") && text.contains(title) {
                    break;
                }
            }
        })
        .await
        .unwrap();
    }
    app.store.delete_account_doc(&auth_key).await.unwrap();
    tokio::time::timeout(TEST_TIMEOUT, async {
        while let Some(chunk) = stream.next().await {
            chunk.unwrap();
        }
    })
    .await
    .expect("the stream stayed open without its sign-in");
}

#[tokio::test]
async fn expired_and_revoked_sessions_cannot_open_authenticated_routes() {
    let (_root, app) = fixture().await;
    let token = crate::runtime_tests::new_cookie();
    let auth_key = format!("auth:{}", digest(&json!(token)));
    app.store
        .put_account_doc(
            &auth_key,
            &json!({"csrf":"fixture","expires":now()-1,
            "generation":"fixture-generation","user_id":"admin"}),
        )
        .await
        .unwrap();
    let request = || {
        Request::builder()
            .uri("/api/v3/status")
            .header("cookie", format!("v3_session={token}"))
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(
        router(app.clone())
            .oneshot(request())
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    app.store
        .put_account_doc(
            &auth_key,
            &json!({"csrf":"fixture","expires":now()+3600,
            "generation":"fixture-generation","user_id":"admin"}),
        )
        .await
        .unwrap();
    assert_eq!(
        router(app.clone())
            .oneshot(request())
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    app.store.delete_account_doc(&auth_key).await.unwrap();
    assert_eq!(
        router(app.clone())
            .oneshot(request())
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn delta_snapshot_sends_new_and_recent_messages_only_for_the_held_revision() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    for index in 0..8_i64 {
        sqlx::query(
            "INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,?,?,?,?,?)",
        )
        .bind(uuid())
        .bind(&sid)
        .bind("run-test")
        .bind("user")
        .bind(app.store.seal(&json!(format!("message {index}"))).unwrap())
        .bind(index)
        .execute(&app.store.pool)
        .await
        .unwrap();
    }
    let (all, last) = app.store.chat_snapshot(&sid).await.unwrap();
    let seqs = |messages: &[Value]| {
        messages
            .iter()
            .map(|m| m["seq"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    let all_seqs = seqs(&all);
    // After the third message, with the newest 2 always resent: messages 4..8.
    let (delta, delta_last) = app
        .store
        .chat_snapshot_since(&sid, all_seqs[2], 2)
        .await
        .unwrap();
    assert_eq!(seqs(&delta), all_seqs[3..].to_vec());
    assert_eq!(delta_last, last);
    // Nothing new: only the newest 2.
    let (recent, _) = app.store.chat_snapshot_since(&sid, last, 2).await.unwrap();
    assert_eq!(seqs(&recent), all_seqs[6..].to_vec());
    // The handler uses the delta only for the history revision the client holds.
    let revision = app.store.get(&key("session", &sid)).await.unwrap().unwrap()["history_revision"]
        .as_u64()
        .unwrap_or(0);
    let held = SnapshotArgs {
        since: Some(last),
        history_revision: Some(revision),
        ..SnapshotArgs::default()
    };
    let Json(body) = snapshot_query(State(app.clone()), Path(sid.clone()), Query(held))
        .await
        .unwrap();
    assert_eq!(body["delta"], true);
    let stale = SnapshotArgs {
        since: Some(last),
        history_revision: Some(revision + 1),
        ..SnapshotArgs::default()
    };
    let Json(body) = snapshot_query(State(app.clone()), Path(sid.clone()), Query(stale))
        .await
        .unwrap();
    assert_eq!(body["delta"], false);
    assert_eq!(body["messages"].as_array().unwrap().len(), 8);
    assert!(body.get("history_cut").is_none());
    // After an undo that recorded its cut, a reader at the earlier revision gets a delta that
    // names the first removed message; without the record it gets the full read.
    let session_key = key("session", &sid);
    let mut session = app.store.get(&session_key).await.unwrap().unwrap();
    session["history_revision"] = json!(revision + 1);
    app.store.put(&session_key, &session).await.unwrap();
    let behind = || SnapshotArgs {
        since: Some(last),
        history_revision: Some(revision),
        ..SnapshotArgs::default()
    };
    let Json(body) = snapshot_query(State(app.clone()), Path(sid.clone()), Query(behind()))
        .await
        .unwrap();
    assert_eq!(body["delta"], false);
    assert!(body.get("history_cut").is_none());
    session["history_cuts"] = json!([{"revision":revision + 1,"seq":all_seqs[5]}]);
    app.store.put(&session_key, &session).await.unwrap();
    let Json(body) = snapshot_query(State(app.clone()), Path(sid.clone()), Query(behind()))
        .await
        .unwrap();
    assert_eq!(body["delta"], true);
    assert_eq!(body["history_cut"], all_seqs[5]);
    assert!(seqs(body["messages"].as_array().unwrap()).contains(&all_seqs[5]));
}

/// One authenticated GET through the app router: status and JSON body (null when not JSON).
/// A reader that names the run-notice cards it holds is told which of them the chat no longer
/// has (a resumed run's notice is deleted with no message announcing it); without the key the
/// answer is unchanged, and only `notice:` ids are looked up.
#[tokio::test]
async fn snapshot_names_held_notices_the_chat_no_longer_has() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let other = conversation(&app).await;
    for (id, session) in [("notice:r", &sid), ("notice:o", &other)] {
        sqlx::query(
            "INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,?,?,?,?,?)",
        )
        .bind(id)
        .bind(session)
        .bind("r")
        .bind("notice")
        .bind(app.store.seal(&json!({"status":"failed"})).unwrap())
        .bind(1_i64)
        .execute(&app.store.pool)
        .await
        .unwrap();
    }
    let cookie = ability_auth(&app).await;
    let read = |query: &str| {
        let path = format!("/api/v3/sessions/{sid}?tail=1&foo=1{query}");
        let app = app.clone();
        let cookie = cookie.clone();
        async move {
            let (status, body) = read_json(&app, &path, Some(&cookie)).await;
            assert_eq!(status, StatusCode::OK);
            body
        }
    };
    assert!(read("").await.get("removed_notices").is_none());
    assert!(read("&notices=user:x,live:y")
        .await
        .get("removed_notices")
        .is_none());
    // Another chat's notice is absent from this one, so it is named; nothing of it is sent.
    let held = "&notices=notice:r,notice:o,notice:r";
    assert_eq!(read(held).await["removed_notices"], json!(["notice:o"]));
    // The run resumed: its notice row is deleted.
    sqlx::query("DELETE FROM chat WHERE id='notice:r' AND role='notice'")
        .execute(&app.store.pool)
        .await
        .unwrap();
    assert_eq!(
        read(held).await["removed_notices"],
        json!(["notice:r", "notice:o"])
    );
    // At most 50 ids are looked up.
    let many: Vec<String> = (0..60).map(|i| format!("notice:n{i}")).collect();
    let body = read(&format!("&notices={}", many.join(","))).await;
    assert_eq!(body["removed_notices"], json!(many[..50]));
}

/// PEOPLE-LINE: of two readers of one shared chat who both ask (`line=1`), only the one whose own
/// run waits in the agent's people line is told a place; the other gets none.
#[tokio::test]
async fn only_the_waiting_reader_of_a_shared_chat_is_told_their_place_in_line() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    // An agent of the administrator's that serves one person at once.
    let agent = "agent-line";
    let pool = crate::agent_storage::open_agent_pool(&app.store.root, agent)
        .await
        .unwrap();
    sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES(?,?,'','openai_subscription','','active',?,1,1,1)")
        .bind(agent)
        .bind(agent)
        .bind(app.store.seal(&json!({"owner_id":"admin","member_access":{"max_users_at_once":1}})).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    app.store.register_agent(agent, "admin").await.unwrap();
    let mut readers = Vec::new();
    for name in ["served", "waiting"] {
        let account = app
            .store
            .create_user_account(name, "long-hash-placeholder")
            .await
            .unwrap();
        let id = account["user_id"].as_str().unwrap().to_owned();
        app.store
            .update_account_access(&id, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        app.store
            .set_agent_membership(&id, agent, crate::access::Relationship::Member, 0)
            .await
            .unwrap();
        readers.push(id);
    }
    // "served" holds the one place (in another chat); "waiting" waits in this chat.
    app.store.requester_slots_schema().await.unwrap();
    for (sequence, (run, reader, session)) in [
        ("run-served", &readers[0], "other-chat"),
        ("run-waiting", &readers[1], sid.as_str()),
    ]
    .into_iter()
    .enumerate()
    {
        sqlx::query("INSERT INTO requester_run_slots(run_id,requester_id,owner_id,session_id,sequence,agent_id,admin,agent_owner) VALUES(?,?,'admin',?,?,?,0,'admin')")
            .bind(run)
            .bind(reader)
            .bind(session)
            .bind(sequence as i64 + 1)
            .bind(agent)
            .execute(&app.store.app_pool)
            .await
            .unwrap();
    }
    let read = |reader: &str| {
        let mut caller = app.clone();
        caller.chat_actor = Some(reader.into());
        caller.chat_access = Some(crate::shared_chat::SessionAccess {
            actor_id: reader.into(),
            owner_id: app.store.current_user_id().into(),
            session_id: sid.clone(),
            agent_id: "shared_default".into(),
            kind: crate::shared_chat::AccessKind::Participant,
            viewer: webagent_chat::controls::Viewer::level("operator"),
            history: webagent_access::chat_people::HistoryFrom::Whole,
        });
        let sid = sid.clone();
        async move {
            let args = SnapshotArgs {
                line: Some(1),
                ..SnapshotArgs::default()
            };
            let Json(body) = snapshot_query(State(caller), Path(sid), Query(args))
                .await
                .unwrap();
            body
        }
    };
    assert_eq!(
        read(&readers[1]).await["line_place"],
        1,
        "the waiting reader is next"
    );
    assert!(
        read(&readers[0]).await.get("line_place").is_none(),
        "the other reader of the same chat is told nothing"
    );
    // Without asking, nobody is told.
    let Json(body) = snapshot_query(
        State(app.clone()),
        Path(sid.clone()),
        Query(SnapshotArgs::default()),
    )
    .await
    .unwrap();
    assert!(body.get("line_place").is_none());
}

async fn read_json(app: &App, path: &str, cookie: Option<&str>) -> (StatusCode, Value) {
    let mut builder = Request::builder().uri(path);
    if let Some(cookie) = cookie {
        builder = builder.header("cookie", cookie);
    }
    let response = router(app.clone())
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

/// The More shelf's tree read gives the owner only their own family of active sessions of the
/// chat's agent, as public session rows; anyone else gets no members.
#[tokio::test]
async fn session_tree_gives_the_owner_their_family_and_nobody_else_anything() {
    let (_root, app) = fixture().await;
    let root = conversation(&app).await;
    let child = conversation(&app).await;
    let grandchild = conversation(&app).await;
    let archived = conversation(&app).await;
    let unrelated = conversation(&app).await;
    let reparent = |sid: String, parent: String, extra: Value| {
        let app = app.clone();
        async move {
            let key = format!("session:{sid}");
            let mut doc = app.store.get(&key).await.unwrap().unwrap();
            doc["parent_session_id"] = json!(parent);
            for (field, value) in extra.as_object().unwrap() {
                doc[field] = value.clone();
            }
            app.store.put(&key, &doc).await.unwrap();
        }
    };
    reparent(child.clone(), root.clone(), json!({})).await;
    reparent(grandchild.clone(), child.clone(), json!({})).await;
    reparent(archived.clone(), root.clone(), json!({"status":"archived"})).await;
    // Another account's session naming this root as its parent never appears.
    sqlx::query(
        "INSERT INTO user_accounts(user_id,username,value) VALUES('treeforeign','treeforeign',?)",
    )
    .bind(
        app.store
            .seal_account(&json!({"user_id":"treeforeign","username":"treeforeign"}))
            .unwrap(),
    )
    .execute(&app.store.accounts_pool)
    .await
    .unwrap();
    let other = app.store.for_user("treeforeign").await.unwrap();
    other
        .put(
            "session:foreign-child",
            &json!({"id":"foreign-child","title":"foreign","status":"active","parent_session_id":root}),
        )
        .await
        .unwrap();
    let cookie = ability_auth(&app).await;
    let path = format!("/api/v3/sessions/{grandchild}/tree");
    assert_eq!(
        read_json(&app, &path, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let missing = format!("/api/v3/sessions/{}/tree", uuid());
    assert_eq!(
        read_json(&app, &missing, Some(&cookie)).await.0,
        StatusCode::NOT_FOUND
    );
    let (status, body) = read_json(&app, &path, Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    let rows = body["sessions"].as_array().unwrap();
    let ids: Vec<&str> = rows.iter().map(|row| row["id"].as_str().unwrap()).collect();
    assert_eq!(ids, [root.as_str(), child.as_str(), grandchild.as_str()]);
    assert!(!body.to_string().contains("foreign-child"));
    for absent in [&archived, &unrelated] {
        assert!(!ids.contains(&absent.as_str()));
    }
    // Only the public session row, the one the snapshot carries as "session".
    for row in rows {
        let id = row["id"].as_str().unwrap();
        assert_eq!(*row, app.store.session_read_summary(id).await.unwrap());
    }
    // A participant, staff and the embedded widget get no members.
    let scoped = |kind| {
        let mut caller = app.clone();
        caller.chat_actor = Some("someone-else".into());
        caller.chat_access = Some(crate::shared_chat::SessionAccess {
            actor_id: "someone-else".into(),
            owner_id: app.store.current_user_id().into(),
            session_id: grandchild.clone(),
            agent_id: "shared_default".into(),
            kind,
            viewer: webagent_chat::controls::Viewer::level("operator"),
            history: webagent_access::chat_people::HistoryFrom::Whole,
        });
        caller
    };
    for caller in [
        scoped(crate::shared_chat::AccessKind::Participant),
        scoped(crate::shared_chat::AccessKind::Staff),
    ] {
        let Json(body) = session_tree_api(State(caller), Path(grandchild.clone()), false)
            .await
            .unwrap();
        assert_eq!(body, json!({"sessions": []}));
    }
    let owner = scoped(crate::shared_chat::AccessKind::Owner);
    let Json(body) = session_tree_api(State(owner), Path(grandchild.clone()), true)
        .await
        .unwrap();
    assert_eq!(body, json!({"sessions": []}));
}

#[tokio::test]
async fn summary_snapshot_returns_only_the_session_row_under_the_snapshot_guards() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let summary = format!("/api/v3/sessions/{sid}?view=summary");
    // Signed out: refused before any session lookup, as the full snapshot is.
    assert_eq!(
        read_json(&app, &summary, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let token = crate::runtime_tests::new_cookie();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(token))),
            &json!({"csrf":"fixture","expires":now()+3600,"generation":"fixture-generation"}),
        )
        .await
        .unwrap();
    let cookie = format!("v3_session={token}");
    let (status, body) = read_json(&app, &summary, Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    // The row and whether somebody else is in the chat: no messages, runs or panels are read for it.
    assert_eq!(
        body.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["others", "session"]
    );
    assert_eq!(body["others"], false);
    let (status, full) = read_json(&app, &format!("/api/v3/sessions/{sid}"), Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["session"], full["session"]);
    assert_eq!(body["session"]["id"], sid);
    // What waits for the person, without a message; the same parts as in the full snapshot.
    let panels = format!("/api/v3/sessions/{sid}?view=panels");
    assert_eq!(
        read_json(&app, &panels, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, waits) = read_json(&app, &panels, Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        waits.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["access", "app_view", "components", "runs", "session"]
    );
    assert_eq!(waits["session"], full["session"]);
    assert_eq!(waits["app_view"], full["app_view"]);
    assert_eq!(
        (&waits["runs"], &waits["components"]),
        (&json!([]), &json!([]))
    );
    // A chat this caller cannot see: the full snapshot's 404, not an empty row.
    let missing = format!("/api/v3/sessions/{}?view=summary", uuid());
    assert_eq!(
        read_json(&app, &missing, Some(&cookie)).await.0,
        StatusCode::NOT_FOUND
    );
    // An unknown view is refused, never answered with the full snapshot.
    let unknown = format!("/api/v3/sessions/{sid}?view=everything");
    assert_eq!(
        read_json(&app, &unknown, Some(&cookie)).await.0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn a_cursor_read_sends_only_the_runs_written_since_and_falls_back_to_all() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let token = crate::runtime_tests::new_cookie();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(token))),
            &json!({"csrf":"fixture","expires":now()+3600,"generation":"fixture-generation"}),
        )
        .await
        .unwrap();
    let cookie = format!("v3_session={token}");
    let save = |id: &'static str, at: i64| {
        let (app, sid) = (app.clone(), sid.clone());
        async move {
            app.store
                .put(
                    &format!("run:{id}"),
                    &json!({"id":id,"session_id":sid,"status":"completed","updated_at":at,
                        "model":{"provider":"fixture","model":"fixture"},"input":[]}),
                )
                .await
                .unwrap();
        }
    };
    save("run-a", 1).await;
    save("run-b", 2).await;
    let (status, full) = read_json(&app, &format!("/api/v3/sessions/{sid}"), Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(full["runs_delta"], false);
    assert_eq!(full["runs"].as_array().unwrap().len(), 2);
    let cursor = full["run_cursor"].as_str().unwrap().to_owned();
    assert!(cursor.ends_with(".p"), "{cursor}");
    let delta = |runs_after: &str| {
        format!(
            "/api/v3/sessions/{sid}?since={}&history_revision={}&runs_after={runs_after}",
            full["last_seq"].as_i64().unwrap_or(0),
            full["session"]["history_revision"].as_u64().unwrap_or(0)
        )
    };
    // Nothing written since: no run is sent, and the window lists both, newest first.
    let (_, idle) = read_json(&app, &delta(&cursor), Some(&cookie)).await;
    assert_eq!(idle["runs_delta"], true);
    assert_eq!(idle["runs"], json!([]));
    assert_eq!(idle["run_window"], json!(["run-b", "run-a"]));
    assert_eq!(idle["run_cursor"], json!(cursor));
    // One run written again: only it, exactly as a full read projects it.
    save("run-a", 3).await;
    let (_, one) = read_json(&app, &delta(&cursor), Some(&cookie)).await;
    assert_eq!(one["runs_delta"], true);
    assert_eq!(one["run_window"], json!(["run-a", "run-b"]));
    let (_, latest) = read_json(&app, &format!("/api/v3/sessions/{sid}"), Some(&cookie)).await;
    assert_eq!(one["runs"], json!([latest["runs"][0].clone()]));
    assert_ne!(one["run_cursor"], json!(cursor));
    // Every other case is the full read.
    let (instance, clock) = {
        let mut parts = cursor.split('.');
        (
            parts.next().unwrap().to_owned(),
            parts.next().unwrap().parse::<i64>().unwrap(),
        )
    };
    for token in [
        "garbage".to_owned(),
        format!("{instance}.{clock}"),
        format!("{instance}.{clock}.o"),
        format!("{instance}.{}.p", clock + 1_000_000),
        format!("{instance}.-1.p"),
        format!("0000.{clock}.p"),
    ] {
        let (_, body) = read_json(&app, &delta(&token), Some(&cookie)).await;
        assert_eq!(body["runs_delta"], false, "{token}");
        assert_eq!(body["runs"].as_array().unwrap().len(), 2, "{token}");
        assert!(body["run_window"].is_null(), "{token}");
    }
    // Without a valid message delta the runs are full too.
    let stale = format!(
        "/api/v3/sessions/{sid}?since={}&history_revision=999&runs_after={cursor}",
        full["last_seq"].as_i64().unwrap_or(0)
    );
    assert_eq!(
        read_json(&app, &stale, Some(&cookie)).await.1["runs_delta"],
        false
    );
    let alone = format!("/api/v3/sessions/{sid}?runs_after={cursor}");
    assert_eq!(
        read_json(&app, &alone, Some(&cookie)).await.1["runs_delta"],
        false
    );
    // A participant and staff who joined: each sent row equals that caller's own full-read row, and
    // the other view's cursor is refused (their rows differ).
    let scoped = |kind| {
        let mut caller = app.clone();
        caller.chat_actor = Some("someone-else".into());
        caller.chat_access = Some(crate::shared_chat::SessionAccess {
            actor_id: "someone-else".into(),
            owner_id: app.store.current_user_id().into(),
            session_id: sid.clone(),
            agent_id: "shared_default".into(),
            kind,
            viewer: webagent_chat::controls::Viewer::level("operator"),
            history: webagent_access::chat_people::HistoryFrom::Whole,
        });
        caller
    };
    let read =
        |caller: App, runs_after: Option<String>, since: Option<i64>, revision: Option<u64>| {
            let sid = sid.clone();
            async move {
                let args = SnapshotArgs {
                    since,
                    history_revision: revision,
                    runs_after,
                    ..SnapshotArgs::default()
                };
                let Json(body) = snapshot_query(State(caller), Path(sid), Query(args))
                    .await
                    .unwrap();
                body
            }
        };
    for (kind, view, other, at) in [
        (crate::shared_chat::AccessKind::Participant, ".j", ".p", 10),
        (crate::shared_chat::AccessKind::Staff, ".j", ".p", 20),
    ] {
        let first = read(scoped(kind.clone()), None, None, None).await;
        let token = first["run_cursor"].as_str().unwrap().to_owned();
        assert!(token.ends_with(view), "{token}");
        let since = first["last_seq"].as_i64().unwrap_or(0);
        let revision = first["session"]["history_revision"].as_u64().or(Some(0));
        save("run-b", at).await;
        let sent = read(
            scoped(kind.clone()),
            Some(token.clone()),
            Some(since),
            revision,
        )
        .await;
        assert_eq!(sent["runs_delta"], true, "{view}");
        let after = read(scoped(kind.clone()), None, None, None).await;
        let row = after["runs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|run| run["id"] == "run-b")
            .unwrap()
            .clone();
        assert_eq!(sent["runs"], json!([row]), "{view}");
        let swapped = format!("{}{other}", token.strip_suffix(view).unwrap());
        let refused = read(scoped(kind.clone()), Some(swapped), Some(since), revision).await;
        assert_eq!(refused["runs_delta"], false, "{view}");
        assert_eq!(refused["runs"], after["runs"], "{view}");
    }
}

/// A tail read sends only the newest SNAPSHOT_RECENT messages and an older page only rows below
/// its `before`, both through the full read's gate and projection, for every caller; the full
/// read without `tail` keeps exactly its keys.
#[tokio::test]
async fn tail_and_older_page_reads_send_part_of_the_history_under_the_full_read_rules() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    for i in 0..60 {
        let content = if i == 30 {
            json!({"text":"stopped","detail":"private cause"})
        } else {
            json!(format!("message {i}"))
        };
        sqlx::query(
            "INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,?,?,?,?,?)",
        )
        .bind(format!("m{i:02}"))
        .bind(&sid)
        .bind(format!("run-{}", i / 2))
        .bind(match i {
            30 => "notice",
            _ if i % 2 == 0 => "user",
            _ => "assistant",
        })
        .bind(app.store.seal(&content).unwrap())
        .bind(1_i64)
        .execute(&app.store.pool)
        .await
        .unwrap();
    }
    let read = |caller: App, args: Value| {
        let sid = sid.clone();
        async move {
            let args: SnapshotArgs = serde_json::from_value(args).unwrap();
            snapshot_query(State(caller), Path(sid), Query(args)).await
        }
    };
    let body = |caller: App, args: Value| {
        let read = read.clone();
        async move { read(caller, args).await.unwrap().0 }
    };
    let full = body(app.clone(), json!({})).await;
    // The full read for existing callers: exactly its keys, every message, no first_seq.
    let mut keys: Vec<_> = full.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "access",
            "app_view",
            "artifacts",
            "component_revision",
            "components",
            "conversation_privacy",
            "delta",
            "last_seq",
            "live_update",
            "look_version",
            "messages",
            "queue",
            "queue_state",
            "repeat_similarity",
            "run_cursor",
            "run_window",
            "runs",
            "runs_delta",
            "session",
            "task_list",
            "usage",
        ]
    );
    let all = full["messages"].as_array().unwrap().clone();
    assert_eq!(all.len(), 60);
    let revision = full["session"]["history_revision"].as_u64().unwrap_or(0);
    let first = all[0]["seq"].as_i64().unwrap();
    // A tail read: the newest 50, where the history starts, nothing else changed.
    let tail = body(app.clone(), json!({"tail":1})).await;
    assert_eq!(tail["messages"], json!(all[10..]));
    assert_eq!(tail["first_seq"], first);
    assert_eq!(tail["delta"], false);
    assert_eq!(tail["last_seq"], full["last_seq"]);
    // A stale cursor with tail gets the tail too; a valid one the delta, plus first_seq.
    let stale = body(
        app.clone(),
        json!({"tail":1,"since":5,"history_revision":revision + 7}),
    )
    .await;
    assert_eq!(stale["messages"], tail["messages"]);
    let since = json!({"since":full["last_seq"],"history_revision":revision});
    let delta = body(app.clone(), since.clone()).await;
    let mut tailed = since.clone();
    tailed["tail"] = json!(1);
    let delta_tail = body(app.clone(), tailed).await;
    assert_eq!(delta_tail["delta"], true);
    assert_eq!(delta_tail["messages"], delta["messages"]);
    assert_eq!(delta_tail["first_seq"], first);
    assert!(delta.get("first_seq").is_none());
    // Older pages walk down to the start without gaps or repeats; each answer is only that.
    let below = tail["messages"][0]["seq"].as_i64().unwrap();
    let page = body(
        app.clone(),
        json!({"before":below,"history_revision":revision}),
    )
    .await;
    let mut page_keys: Vec<_> = page.as_object().unwrap().keys().cloned().collect();
    page_keys.sort();
    assert_eq!(page_keys, ["first_seq", "history_revision", "messages"]);
    assert_eq!(page["messages"], json!(all[..10]));
    assert_eq!(page["first_seq"], first);
    let end = body(
        app.clone(),
        json!({"before":first,"history_revision":revision}),
    )
    .await;
    assert_eq!(end["messages"], json!([]));
    // The page size is clamped on the server.
    let after_last = full["last_seq"].as_i64().unwrap() + 1;
    for (limit, rows) in [(0, 1), (-3, 1), (2, 2), (500, 50)] {
        let page = body(
            app.clone(),
            json!({"before":after_last,"history_revision":revision,"limit":limit}),
        )
        .await;
        assert_eq!(page["messages"].as_array().unwrap().len(), rows, "{limit}");
        assert_eq!(page["messages"], json!(all[60 - rows..]), "{limit}");
    }
    // A page of another history is refused, never mixed in.
    let refused = read(
        app.clone(),
        json!({"before":below,"history_revision":revision + 1}),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.0, StatusCode::CONFLICT);
    // Each caller's page rows equal the same rows of that caller's own full read.
    let scoped = |kind: crate::shared_chat::AccessKind| {
        let mut caller = app.clone();
        caller.chat_actor = Some("someone-else".into());
        caller.chat_access = Some(crate::shared_chat::SessionAccess {
            actor_id: "someone-else".into(),
            owner_id: app.store.current_user_id().into(),
            session_id: sid.clone(),
            agent_id: "shared_default".into(),
            kind,
            viewer: webagent_chat::controls::Viewer::level("operator"),
            history: webagent_access::chat_people::HistoryFrom::Whole,
        });
        caller
    };
    for kind in [
        crate::shared_chat::AccessKind::Owner,
        crate::shared_chat::AccessKind::Participant,
        crate::shared_chat::AccessKind::Staff,
    ] {
        let own = body(scoped(kind.clone()), json!({})).await;
        let rows = own["messages"].as_array().unwrap().clone();
        let page = body(
            scoped(kind.clone()),
            json!({"before":after_last,"history_revision":revision}),
        )
        .await;
        assert_eq!(page["messages"], json!(rows[10..]), "{kind:?}");
        let tail = body(scoped(kind.clone()), json!({"tail":1})).await;
        assert_eq!(tail["messages"], json!(rows[10..]), "{kind:?}");
    }
}

#[tokio::test]
async fn state_inspection_is_authenticated_policy_controlled_and_session_bounded() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let other = conversation(&app).await;
    let large = "x".repeat(800);
    for (session, content) in [(&sid, large.as_str()), (&other, "other session")] {
        sqlx::query(
            "INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,?,?,?,?,?)",
        )
        .bind(uuid())
        .bind(session)
        .bind("run-test")
        .bind("user")
        .bind(app.store.seal(&json!(content)).unwrap())
        .bind(1_i64)
        .execute(&app.store.pool)
        .await
        .unwrap();
    }

    let args: InspectArgs = serde_json::from_value(json!({"resource":"chat","limit":1})).unwrap();
    let page = inspect_state(&app, &sid, &args).await.unwrap();
    assert_eq!(page["messages"].as_array().unwrap().len(), 1);
    assert_eq!(
        page["messages"][0]["content_preview"]["text"]
            .as_str()
            .unwrap()
            .len(),
        512
    );
    assert_eq!(page["messages"][0]["content_preview"]["truncated"], true);
    assert!(page["messages"][0].get("content").is_none());
    assert!(!page.to_string().contains("other session"));
    assert!(serde_json::from_value::<InspectArgs>(
        json!({"resource":"session","session_id":other})
    )
    .is_err());
    for invalid in [
        json!({"resource":"chat","after":-1}),
        json!({"resource":"chat","limit":51}),
        json!({"resource":"runs","after":1}),
        json!({"resource":"unknown"}),
    ] {
        let parsed: InspectArgs = serde_json::from_value(invalid).unwrap();
        assert!(validate_inspect_args(&parsed).is_err());
    }

    let uri = format!("/api/v3/sessions/{sid}/state-inspect?resource=chat&limit=1");
    let request = |cookie: Option<&str>| {
        let mut builder = Request::builder().uri(&uri);
        if let Some(cookie) = cookie {
            builder = builder.header("cookie", cookie);
        }
        builder.body(Body::empty()).unwrap()
    };
    let response = router(app.clone()).oneshot(request(None)).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let token = crate::runtime_tests::new_cookie();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(token))),
            &json!({"csrf":"fixture","expires":now()+3600,"generation":"fixture-generation"}),
        )
        .await
        .unwrap();
    let cookie = format!("v3_session={token}");
    let response = router(app.clone())
        .oneshot(request(Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 65536)
        .await
        .unwrap();
    let returned: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        returned["messages"][0]["content_preview"]["truncated"],
        true
    );
    set_tool_permission(&app, "state_inspect", access::Permission::Off).await;
    let response = router(app.clone())
        .oneshot(request(Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}
#[tokio::test]
async fn session_metadata_routes_enforce_auth_csrf_ownership_and_retries() {
    use axum::http::Method;
    use webagent_engine::ports::ChatEffects;
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let mut tx = app.store.pool.begin().await.unwrap();
    app.store
        .insert_chat(&mut tx, &sid, "fixture", "user", &json!("hello"))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let uri = format!("/api/v3/sessions/{sid}");
    let cookie = ability_auth(&app).await;
    let body = json!({"client_request_id":"rename-pin","expected_revision":0,
        "title":"  Renamed session  ","pinned":true});
    assert_eq!(
        ability_request(&app, Method::PATCH, &uri, Some(body.clone()), None, None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        ability_request(
            &app,
            Method::PATCH,
            &uri,
            Some(body.clone()),
            Some(&cookie),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, result) = ability_request(
        &app,
        Method::PATCH,
        &uri,
        Some(body.clone()),
        Some(&cookie),
        Some("ability-fixture"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["session"]["title"], "Renamed session");
    assert_eq!(result["session"]["pinned"], true);
    assert_eq!(result["session"]["metadata_revision"], 1);
    let (_, retry) = ability_request(
        &app,
        Method::PATCH,
        &uri,
        Some(body.clone()),
        Some(&cookie),
        Some("ability-fixture"),
    )
    .await;
    assert_eq!(retry, result);
    let mut changed = body.clone();
    changed["title"] = json!("Different input");
    assert_eq!(
        ability_request(
            &app,
            Method::PATCH,
            &uri,
            Some(changed),
            Some(&cookie),
            Some("ability-fixture")
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        ability_request(
            &app,
            Method::PATCH,
            &uri,
            Some(json!({"client_request_id":"stale","expected_revision":0,"pinned":false})),
            Some(&cookie),
            Some("ability-fixture")
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        ability_request(
            &app,
            Method::PATCH,
            &uri,
            Some(json!({"client_request_id":"empty","expected_revision":1,"title":"  "})),
            Some(&cookie),
            Some("ability-fixture")
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let invalid = Request::builder()
        .method(Method::PATCH)
        .uri(&uri)
        .header("cookie", &cookie)
        .header("x-csrf-token", "ability-fixture")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({"client_request_id":"invalid","expected_revision":1,"pinned":"yes"}).to_string(),
        ))
        .unwrap();
    assert_eq!(
        router(app.clone()).oneshot(invalid).await.unwrap().status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (status, snapshot) =
        ability_request(&app, Method::GET, &uri, None, Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(snapshot["session"], result["session"]);
    let (status, list) = ability_request(
        &app,
        Method::GET,
        "/api/v3/sessions",
        None,
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(list["server_time"].as_i64().is_some());
    // List rows add the newest run's live status to the session summary.
    let mut listed = list["sessions"][0].clone();
    assert!(listed["run_status"].is_null());
    listed.as_object_mut().unwrap().remove("run_status");
    assert_eq!(listed, result["session"]);
    assert!(list["sessions"][0].get("checkpoint_input").is_none());
    // A session in another user's database is indistinguishable from missing.
    sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES('other','other',?)")
        .bind(
            app.store
                .seal_account(&json!({"user_id":"other","username":"other"}))
                .unwrap(),
        )
        .execute(&app.store.accounts_pool)
        .await
        .unwrap();
    let other = app.store.for_user("other").await.unwrap();
    other
        .put(
            "session:foreign",
            &json!({"id":"foreign","agent_id":"shared_default"}),
        )
        .await
        .unwrap();
    assert_eq!(
        ability_request(
            &app,
            Method::PATCH,
            "/api/v3/sessions/foreign",
            Some(body.clone()),
            Some(&cookie),
            Some("ability-fixture")
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    app.store
        .put(
            "session:no-access",
            &json!({"id":"no-access","agent_id":"missing-agent"}),
        )
        .await
        .unwrap();
    assert_eq!(
        ability_request(
            &app,
            Method::PATCH,
            "/api/v3/sessions/no-access",
            Some(body),
            Some(&cookie),
            Some("ability-fixture")
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn session_mode_api_requires_auth_and_csrf_and_is_session_scoped() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let other = conversation(&app).await;
    let uri = format!("/api/v3/sessions/{sid}/mode");
    let get = |cookie: Option<&str>, uri: &str| {
        let mut request = Request::builder().uri(uri);
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        request.body(Body::empty()).unwrap()
    };
    let put = |cookie: Option<&str>, csrf: Option<&str>, mode: &str| {
        let mut request = Request::builder()
            .method("PUT")
            .uri(&uri)
            .header("content-type", "application/json");
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        if let Some(csrf) = csrf {
            request = request.header("x-csrf-token", csrf);
        }
        request
            .body(Body::from(json!({"mode":mode,"expected_revision":if mode=="auto"{Some(2)}else{None},"confirm_write":mode=="auto"}).to_string()))
            .unwrap()
    };
    let response = router(app.clone()).oneshot(get(None, &uri)).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = router(app.clone())
        .oneshot(put(None, None, "plan"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let token = crate::runtime_tests::new_cookie();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(token))),
            &json!({"csrf":"fixture","expires":now()+3600,"generation":"fixture-generation"}),
        )
        .await
        .unwrap();
    let cookie = format!("v3_session={token}");
    let response = router(app.clone())
        .oneshot(put(Some(&cookie), None, "plan"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let response = router(app.clone())
        .oneshot(get(Some(&cookie), &uri))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body["execution_mode"], "ask");
    assert_eq!(body["revision"], 0);

    for (mode, revision) in [("plan", 1), ("ask", 2), ("auto", 3)] {
        let response = router(app.clone())
            .oneshot(put(Some(&cookie), Some("fixture"), mode))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), 65536)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(body, json!({"execution_mode":mode,"revision":revision}));
        let other_uri = format!("/api/v3/sessions/{other}/mode");
        let other_response = router(app.clone())
            .oneshot(get(Some(&cookie), &other_uri))
            .await
            .unwrap();
        let other_body: Value = serde_json::from_slice(
            &axum::body::to_bytes(other_response.into_body(), 65536)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(other_body["execution_mode"], "ask");
    }
    let response = router(app)
        .oneshot(get(
            Some(&cookie),
            &format!("/api/v3/sessions/{}/mode", uuid()),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[test]
fn messaging_header_adapter_delegates_fail_closed() {
    let token = "fixture-messaging-token-0123456789";
    let hash = message_api_token_hash(token).unwrap();
    let mut headers = HeaderMap::new();
    assert!(!message_api_authorized(hash.as_ref(), &headers));
    headers.insert("authorization", format!("Bearer {token}").parse().unwrap());
    assert!(message_api_authorized(hash.as_ref(), &headers));
    assert!(!message_api_authorized(None, &headers));
    headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer incorrect"),
    );
    assert!(!message_api_authorized(hash.as_ref(), &headers));
}

#[tokio::test]
async fn messaging_api_is_scoped_idempotent_and_preserves_shutoff() {
    let (_root, mut app) = fixture().await;
    let token = "fixture-messaging-token-0123456789";
    let request = |method: &str, path: &str, body: Value, bearer: &str| {
        Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("authorization", bearer)
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let base = "/api/v3/admin/messaging/sessions";
    let body = json!({"client_request_id":"machine-session","title":"API chat"});
    let bearer = format!("Bearer {token}");
    assert_eq!(
        router(app.clone())
            .oneshot(request("POST", base, body.clone(), &bearer))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    app.message_api_token_hash = message_api_token_hash(token).unwrap();
    assert_eq!(
        router(app.clone())
            .oneshot(request("POST", base, body.clone(), "Bearer wrong"))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let response = router(app.clone())
        .oneshot(request("POST", base, body.clone(), &bearer))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let created: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 1048576)
            .await
            .unwrap(),
    )
    .unwrap();
    let response = router(app.clone())
        .oneshot(request("POST", base, body, &bearer))
        .await
        .unwrap();
    let repeated: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 1048576)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(created, repeated);
    let sid = created["id"].as_str().unwrap();
    let path = format!("{base}/{sid}/messages");
    let message = json!({"client_message_id":"machine-message","text":"Hello"});
    for _ in 0..2 {
        assert_eq!(
            router(app.clone())
                .oneshot(request("POST", &path, message.clone(), &bearer))
                .await
                .unwrap()
                .status(),
            StatusCode::ACCEPTED
        );
    }
    let response = router(app.clone())
        .oneshot(request(
            "GET",
            &format!("{base}/{sid}"),
            json!(null),
            &bearer,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let state: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 1048576)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(state["runs"].as_array().unwrap().len(), 1);
    assert_eq!(state["messages"].as_array().unwrap().len(), 1);
    app.store
        .put("control", &json!({"shutoff":true}))
        .await
        .unwrap();
    assert_eq!(
        router(app.clone())
            .oneshot(request(
                "POST",
                &path,
                json!({"client_message_id":"another","text":"Hello"}),
                &bearer
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    // The machine credential cannot authorize the general admin API.
    assert_eq!(
        router(app)
            .oneshot(request("GET", "/api/v3/status", json!(null), &bearer))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn workflow_policy_is_authenticated_validated_and_live() {
    let (_root, app) = fixture().await;
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/api/v3/workflow/policy")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(
        workflow_policy_set(State(app.clone()), Json(json!({"max_attempts":4})))
            .await
            .is_err()
    );
    assert!(app.store.get("workflow_policy").await.unwrap().is_none());
    let first = current_workflow_policy(&app)
        .await
        .unwrap()
        .revision()
        .unwrap();
    let mut loop_peer = app.clone();
    loop_peer.runtime = Arc::new(RwLock::new(loop_runtime::Config::default()));
    let _ = workflow_policy_set(
        State(app.clone()),
        Json(json!({"max_publication_bytes":2048})),
    )
    .await
    .unwrap();
    let current = current_workflow_policy(&app).await.unwrap();
    assert_eq!(current.max_publication_bytes, 2048);
    assert_ne!(first, current.revision().unwrap());
    assert!(workflow_policy_set(
        State(app.clone()),
        Json(json!({"modules":{"publication":["uninstalled"]}}))
    )
    .await
    .is_err());
    assert_eq!(
        current_workflow_policy(&app)
            .await
            .unwrap()
            .max_publication_bytes,
        2048
    );
    assert_eq!(
        current_workflow_policy(&loop_peer)
            .await
            .unwrap()
            .max_publication_bytes,
        2048
    );
    std::fs::write(&app.runtime_path, b"{}").unwrap();
    assert!(current_workflow_policy(&loop_peer).await.is_err());
}

#[tokio::test]
async fn issues_route_aggregates_the_conversation_tree() {
    let (_root, app) = fixture().await;
    let root = conversation(&app).await;
    let child = conversation(&app).await;
    let unrelated = conversation(&app).await;
    app.store
        .put(
            &format!("core_spawn_origin:{child}"),
            &json!({"parent_session_id":root,"root_session_id":root,"depth":1}),
        )
        .await
        .unwrap();
    let sentinel = "secret argument 4471";
    for sid in [&root, &child, &unrelated] {
        let id = queued(&app, sid).await;
        let mut run = app.run(&id).await.unwrap();
        run["pending"] = json!({"name":"browser_read","arguments":{"selector":sentinel}});
        webagent_engine::runtime::health::record_result(
            &mut run,
            &json!({"status":"error","error_kind":"timeout","message":format!("Timed out: {sentinel}")}),
        );
        app.save(&mut run).await.unwrap();
    }
    let cookie = ability_auth(&app).await;
    let read = |sid: String| {
        let app = app.clone();
        let cookie = cookie.clone();
        async move {
            let request = Request::builder()
                .uri(format!("/api/v3/sessions/{sid}/issues"))
                .header("cookie", cookie)
                .body(Body::empty())
                .unwrap();
            let response = router(app).oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 65536)
                .await
                .unwrap();
            (status, String::from_utf8_lossy(&bytes).into_owned())
        }
    };
    for sid in [root.clone(), child.clone()] {
        let (status, body) = read(sid).await;
        assert_eq!(status, StatusCode::OK);
        let view: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(view["totals"]["runs"], 2, "{body}");
        assert_eq!(view["totals"]["sessions"], 2);
        assert_eq!(view["groups"][0]["tool"], "browser_read");
        assert_eq!(view["groups"][0]["count"], 2);
        assert!(!body.contains(sentinel));
    }
    let (_, body) = read(unrelated).await;
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["totals"]["runs"],
        1
    );
    let (status, _) = read(crate::uuid()).await;
    assert_ne!(status, StatusCode::OK);
}

#[tokio::test]
async fn diagnostics_route_is_authenticated_session_bound_and_redacted() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let other = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let sentinel = "secret tool arguments 8319";
    let mut run = app.run(&id).await.unwrap();
    run["pending"] = json!({"arguments":{"content":sentinel}});
    run["latest_tool_failure"] = json!({"version":1,"stage":"authorization","code":"authorization_rejected","delivery":"not_sent","elapsed_ms":3,"recorded_at":0,"raw_error":sentinel});
    run["context_assembly_report"] = json!({"version":1,"scope":"logical_call_envelope",
        "envelope_bytes":8192,"max_bytes":262144,"history_json_bytes":1024,
        "instruction_json_bytes":4096,"schemas_json_bytes":2048,"turn":0,"call":0,
        "private_overlay":sentinel});
    workflow::record(
        &mut run,
        &workflow::Policy::resolve(None).unwrap(),
        &checkpoint_pre_tool("file_write"),
        workflow::Decision::Reject {
            reason: sentinel.into(),
        },
    )
    .unwrap();
    app.save(&mut run).await.unwrap();
    let uri = format!("/api/v3/sessions/{sid}/runs/{id}/diagnostics");
    let request = |cookie: Option<&str>, uri: &str| {
        let mut builder = Request::builder().uri(uri);
        if let Some(cookie) = cookie {
            builder = builder.header("cookie", cookie);
        }
        builder.body(Body::empty()).unwrap()
    };
    assert_eq!(
        router(app.clone())
            .oneshot(request(None, &uri))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let cookie = ability_auth(&app).await;
    assert_eq!(
        router(app.clone())
            .oneshot(request(
                Some(&cookie),
                &format!("/api/v3/sessions/{other}/runs/{id}/diagnostics")
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    let response = router(app.clone())
        .oneshot(request(Some(&cookie), &uri))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 65536)
        .await
        .unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains(sentinel));
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["run_id"], id);
    assert_eq!(body["session_id"], sid);
    assert_eq!(body["status"], "queued");
    assert_eq!(
        body["checkpoints"].as_array().unwrap().last().unwrap()["checkpoint"],
        "pre_tool"
    );
    let denied = body["checkpoints"].as_array().unwrap().last().unwrap();
    assert_eq!(denied["decision"], "reject");
    assert_eq!(denied["reason_code"], "rejected");
    assert_eq!(denied.as_object().unwrap().len(), 6);
    assert_eq!(body["context_summary"]["envelope_bytes"], 8192);
    assert_eq!(
        body["context_summary"]["accounting"],
        "serialized_json_bytes_not_provider_tokens"
    );
    assert_eq!(body["context_summary"].as_object().unwrap().len(), 8);
    assert_eq!(body["reasoning_cleanup_logical_bytes_removed"], 0);
    assert!(body["latest_context_assembly"].is_null());
    assert_eq!(body["last_successful_assembly"], body["context_summary"]);
    assert_eq!(body["tool_failure"]["code"], "authorization_rejected");
    assert!(body["tool_failure"]["raw_error"].is_null());
    assert_eq!(body["repeat_guard"], json!([]));
    assert_eq!(body.as_object().unwrap().len(), 12);
    assert!(body["ability_context"].is_null());
}

#[tokio::test]
async fn progress_route_is_session_bound_and_tracks_durable_states() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let other = conversation(&app).await;
    let id = queued(&app, &sid).await;
    let uri = format!("/api/v3/sessions/{sid}/runs/{id}/progress");
    let request = |cookie: Option<&str>, uri: &str| {
        let mut builder = Request::builder().uri(uri);
        if let Some(cookie) = cookie {
            builder = builder.header("cookie", cookie);
        }
        builder.body(Body::empty()).unwrap()
    };
    assert_eq!(
        router(app.clone())
            .oneshot(request(None, &uri))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let cookie = ability_auth(&app).await;
    assert_eq!(
        router(app.clone())
            .oneshot(request(
                Some(&cookie),
                &format!("/api/v3/sessions/{other}/runs/{id}/progress")
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    let queued_response = router(app.clone())
        .oneshot(request(Some(&cookie), &uri))
        .await
        .unwrap();
    assert_eq!(queued_response.status(), StatusCode::OK);
    let queued_body = axum::body::to_bytes(queued_response.into_body(), 65536)
        .await
        .unwrap();
    let queued_view: Value = serde_json::from_slice(&queued_body).unwrap();
    assert_eq!(queued_view["status"], "queued");
    assert_eq!(
        queued_view["checkpoint_decisions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(queued_view["compaction_count"], 0);
    assert_eq!(queued_view["pending_approval"], false);

    let sentinel = "private tool arguments 5917";
    let mut run = app.run(&id).await.unwrap();
    run["status"] = json!("waiting_approval");
    run["phase"] = json!("tools");
    run["turns"] = json!(1);
    run["pending"] = json!({"state":"waiting","name":"file_write",
        "arguments":{"content":sentinel}});
    workflow::record(
        &mut run,
        &workflow::Policy::resolve(None).unwrap(),
        &checkpoint_pre_tool("file_write"),
        workflow::Decision::Pass,
    )
    .unwrap();
    app.save(&mut run).await.unwrap();
    let waiting_response = router(app.clone())
        .oneshot(request(Some(&cookie), &uri))
        .await
        .unwrap();
    assert_eq!(waiting_response.status(), StatusCode::OK);
    let waiting_body = axum::body::to_bytes(waiting_response.into_body(), 65536)
        .await
        .unwrap();
    assert!(!String::from_utf8_lossy(&waiting_body).contains(sentinel));
    assert!(!String::from_utf8_lossy(&waiting_body).contains("file_write"));
    let waiting_view: Value = serde_json::from_slice(&waiting_body).unwrap();
    assert_eq!(waiting_view["pending_approval"], true);
    assert!(waiting_view["checkpoint_decisions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|receipt| receipt["checkpoint"] == "pre_tool" && receipt["decision"] == "pass"));
    assert!(waiting_view["tool_failure"].is_null());
    assert_eq!(waiting_view.as_object().unwrap().len(), 13);
    assert!(waiting_view["closing"].is_null());

    run["status"] = json!("recovery");
    run["uncertain"] = json!(true);
    run["pending"]["state"] = json!("executing");
    app.save(&mut run).await.unwrap();
    let recovery_response = router(app.clone())
        .oneshot(request(Some(&cookie), &uri))
        .await
        .unwrap();
    let recovery_body = axum::body::to_bytes(recovery_response.into_body(), 65536)
        .await
        .unwrap();
    let recovery_view: Value = serde_json::from_slice(&recovery_body).unwrap();
    assert_eq!(recovery_view["status"], "recovery");
    assert_eq!(recovery_view["uncertain_effect"], true);
    assert_eq!(recovery_view["pending_approval"], false);

    run["status"] = json!("completed");
    run["uncertain"] = json!(false);
    run["compactions"] = json!(1);
    run["pending"] = Value::Null;
    workflow::record(
        &mut run,
        &workflow::Policy::resolve(None).unwrap(),
        &workflow::Input::Publication {
            text_digest: "fixture-digest".into(),
        },
        workflow::Decision::Pass,
    )
    .unwrap();
    app.save(&mut run).await.unwrap();
    let completed_response = router(app.clone())
        .oneshot(request(Some(&cookie), &uri))
        .await
        .unwrap();
    let completed_body = axum::body::to_bytes(completed_response.into_body(), 65536)
        .await
        .unwrap();
    let completed_view: Value = serde_json::from_slice(&completed_body).unwrap();
    assert_eq!(completed_view["status"], "completed");
    assert_eq!(completed_view["compaction_count"], 1);
    assert!(completed_view["checkpoint_decisions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|receipt| receipt["checkpoint"] == "publication" && receipt["decision"] == "pass"));
    assert_eq!(completed_view["pending_approval"], false);
}

#[tokio::test]
async fn phase3_http_isolation_and_membership_revocation() {
    let (_root, app) = fixture().await;
    let account = app
        .store
        .create_user_account("phase3_member", "fixture-only-password-hash")
        .await
        .unwrap();
    let user_id = account["user_id"].as_str().unwrap().to_owned();
    let admin_token = crate::runtime_tests::new_cookie();
    let user_token = crate::runtime_tests::new_cookie();
    let admin_key = format!("auth:{}", digest(&json!(admin_token)));
    let user_key = format!("auth:{}", digest(&json!(user_token)));
    app.store
        .put_account_doc(
            &admin_key,
            &json!({"user_id":"admin","generation":"fixture-generation",
        "csrf":"admin-csrf","expires":now()+3600}),
        )
        .await
        .unwrap();
    let request = |token: &str, csrf: &str, method: &str, path: &str, body: Value| {
        Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("cookie", format!("v3_session={token}"))
            .header("x-csrf-token", csrf)
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let generation =
        app.store.account_by_id(&user_id).await.unwrap().unwrap()["generation"].clone();
    app.store
        .put_account_doc(
            &user_key,
            &json!({"user_id":user_id,"generation":generation,
        "csrf":"user-csrf","expires":now()+3600}),
        )
        .await
        .unwrap();
    assert_eq!(
        router(app.clone())
            .oneshot(request(
                &user_token,
                "user-csrf",
                "GET",
                "/api/v3/auth/me",
                Value::Null
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    app.store
        .update_account_access(
            &user_id,
            1,
            access::AccountStatus::Active,
            app.store.full_user_tier().await,
        )
        .await
        .unwrap();
    app.store
        .set_agent_membership(&user_id, "shared_default", access::Relationship::Member, 0)
        .await
        .unwrap();
    let generation =
        app.store.account_by_id(&user_id).await.unwrap().unwrap()["generation"].clone();
    app.store
        .put_account_doc(
            &user_key,
            &json!({"user_id":user_id,"generation":generation,
        "csrf":"user-csrf","expires":now()+3600}),
        )
        .await
        .unwrap();
    let body = json!({"client_request_id":"same-request","agent_id":"shared_default"});
    let response = router(app.clone())
        .oneshot(request(
            &user_token,
            "user-csrf",
            "POST",
            "/api/v3/sessions",
            body.clone(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let user_session: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap(),
    )
    .unwrap();
    let response = router(app.clone())
        .oneshot(request(
            &user_token,
            "user-csrf",
            "POST",
            "/api/v3/sessions",
            body.clone(),
        ))
        .await
        .unwrap();
    let retried: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(retried, user_session);
    let response = router(app.clone())
        .oneshot(request(
            &admin_token,
            "admin-csrf",
            "POST",
            "/api/v3/sessions",
            body,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let admin_session: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_ne!(user_session["id"], admin_session["id"]);
    let user_path = format!("/api/v3/sessions/{}", user_session["id"].as_str().unwrap());
    let admin_path = format!("/api/v3/sessions/{}", admin_session["id"].as_str().unwrap());
    assert_eq!(
        router(app.clone())
            .oneshot(request(
                &admin_token,
                "admin-csrf",
                "GET",
                &user_path,
                Value::Null
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        router(app.clone())
            .oneshot(request(
                &user_token,
                "user-csrf",
                "GET",
                &admin_path,
                Value::Null
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    let response = router(app.clone())
        .oneshot(request(
            &user_token,
            "user-csrf",
            "POST",
            &format!("{user_path}/messages"),
            json!({"client_message_id":"one","text":"hello"}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let accepted: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap(),
    )
    .unwrap();
    let run_id = accepted["run_id"].as_str().unwrap();
    let response = router(app.clone())
        .oneshot(request(
            &admin_token,
            "admin-csrf",
            "PUT",
            &format!("/api/v3/admin/access/memberships/{user_id}/shared_default"),
            json!({"expected_revision":1,"relationship":"revoked"}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let scoped = app.store.for_user(&user_id).await.unwrap();
    assert_eq!(
        scoped.get(&key("run", run_id)).await.unwrap().unwrap()["status"],
        "stopped"
    );
    assert_eq!(
        router(app.clone())
            .oneshot(request(
                &user_token,
                "user-csrf",
                "GET",
                &user_path,
                Value::Null
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    let revision = app.store.account_by_id(&user_id).await.unwrap().unwrap()["access_revision"]
        .as_u64()
        .unwrap();
    app.store
        .update_account_access(
            &user_id,
            revision,
            access::AccountStatus::Suspended,
            app.store.full_user_tier().await,
        )
        .await
        .unwrap();
    let generation =
        app.store.account_by_id(&user_id).await.unwrap().unwrap()["generation"].clone();
    app.store
        .put_account_doc(
            &user_key,
            &json!({"user_id":user_id,"generation":generation,
        "csrf":"user-csrf","expires":now()+3600}),
        )
        .await
        .unwrap();
    assert_eq!(
        router(app)
            .oneshot(request(
                &user_token,
                "user-csrf",
                "GET",
                "/api/v3/auth/me",
                Value::Null
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
}
#[tokio::test]
async fn phase3_nondefault_agent_admin_routes_use_its_store_and_filter_denied_abilities() {
    let (_root, app) = fixture().await;
    selection_fixture(&app).await;
    let token = crate::runtime_tests::new_cookie();
    let auth_key = format!("auth:{}", digest(&json!(token)));
    let generation = app.store.account_by_id("admin").await.unwrap().unwrap()["generation"].clone();
    app.store
        .put_account_doc(
            &auth_key,
            &json!({"user_id":"admin","generation":generation,
        "csrf":"agent-csrf","expires":now()+3600}),
        )
        .await
        .unwrap();
    let request = |method: &str, path: &str, body: Value| {
        Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("cookie", format!("v3_session={token}"))
            .header("x-csrf-token", "agent-csrf")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let response = router(app.clone())
        .oneshot(request("GET", "/api/v3/agents/agent-a/model", Value::Null))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    // #629: a new agent without a model says so instead of failing.
    crate::runtime_tests::admin_agent(&app, "agent-no-model").await;
    let response = router(app.clone())
        .oneshot(request(
            "GET",
            "/api/v3/agents/agent-no-model/model",
            Value::Null,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 65536)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        json!({"id":"agent-no-model","provider":null,"model":null})
    );
    let response = router(app.clone())
        .oneshot(request(
            "PUT",
            "/api/v3/agents/agent-a/model",
            json!({"provider":"openai_subscription","model":"agent-a-model"}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let default = router(app.clone())
        .oneshot(request(
            "GET",
            "/api/v3/agents/shared_default/model",
            Value::Null,
        ))
        .await
        .unwrap();
    let default: Value = serde_json::from_slice(
        &axum::body::to_bytes(default.into_body(), 65536)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_ne!(default["model"], "agent-a-model");
    let response = router(app.clone())
        .oneshot(request(
            "PUT",
            "/api/v3/agents/agent-a/slots/phase3",
            json!({"content":"AGENT A ONLY","expected_revision":0}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = router(app.clone())
        .oneshot(request(
            "GET",
            "/api/v3/agents/agent-a/slots/phase3",
            Value::Null,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let slot: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(slot["slot"]["content"], "AGENT A ONLY");
    assert_eq!(
        router(app.clone())
            .oneshot(request(
                "GET",
                "/api/v3/agents/shared_default/slots/phase3",
                Value::Null
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    let response = router(app.clone())
        .oneshot(request(
            "POST",
            "/api/v3/sessions",
            json!({"client_request_id":"agent-a-session","agent_id":"agent-a"}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let session: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap(),
    )
    .unwrap();
    let sid = session["id"].as_str().unwrap();
    let response = router(app.clone())
        .oneshot(request(
            "GET",
            "/api/v3/admin/access/agents/agent-a/ability-permissions",
            Value::Null,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let permissions: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap(),
    )
    .unwrap();
    let response = router(app.clone())
        .oneshot(request(
            "PUT",
            "/api/v3/admin/access/agents/agent-a/ability-permissions",
            json!({"expected_revision":permissions["revision"],
            "ability_permissions":{"codebase_admin":"deny"}}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = router(app.clone())
        .oneshot(request(
            "GET",
            &format!("/api/v3/sessions/{sid}/abilities"),
            Value::Null,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let catalog: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(!catalog["abilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|ability| ability["id"] == "codebase_admin"));
}
#[tokio::test]
async fn session_search_routes_are_private_authenticated_and_access_filtered() {
    use axum::http::Method;
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let cookie = ability_auth(&app).await;
    let mut doc = app.store.get(&key("session", &sid)).await.unwrap().unwrap();
    doc["title"] = json!("Private Needle");
    doc["checkpoint_input"] = json!([{"content":"hidden-only"}]);
    app.store.put(&key("session", &sid), &doc).await.unwrap();
    app.store.atomic_docs_event(vec![],&sid,"message",&json!({"role":"user","run_id":"search-r","content":"needle <img src=x onerror=alert(1)>"})).await.unwrap();
    app.store
        .put(
            "session:denied-search",
            &json!({"id":"denied-search","title":"needle denied","agent_id":"missing-agent"}),
        )
        .await
        .unwrap();
    sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES('searchforeign','searchforeign',?)").bind(app.store.seal_account(&json!({"user_id":"searchforeign","username":"searchforeign"})).unwrap()).execute(&app.store.accounts_pool).await.unwrap();
    let other = app.store.for_user("searchforeign").await.unwrap();
    other
        .put(
            "session:foreign-search",
            &json!({"id":"foreign-search","title":"needle foreign"}),
        )
        .await
        .unwrap();
    let uri = "/api/v3/sessions/search?q=needle";
    assert_eq!(
        ability_request(&app, Method::GET, uri, None, None, None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (status, page) = ability_request(&app, Method::GET, uri, None, Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["results"].as_array().unwrap().len(), 2);
    assert!(page["results"]
        .as_array()
        .unwrap()
        .iter()
        .all(|h| h["session_id"] == sid));
    assert!(page["results"][1]["snippet"]
        .as_str()
        .unwrap()
        .contains("<img"));
    let (_, hidden) = ability_request(
        &app,
        Method::GET,
        "/api/v3/sessions/search?q=hidden-only",
        None,
        Some(&cookie),
        None,
    )
    .await;
    assert!(hidden["results"].as_array().unwrap().is_empty());
    assert_eq!(
        ability_request(
            &app,
            Method::GET,
            "/api/v3/sessions/search?q=needle&continuation=ffff",
            None,
            Some(&cookie),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        ability_request(
            &app,
            Method::GET,
            "/api/v3/sessions/search?q=needle&limit=51",
            None,
            Some(&cookie),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn session_lifecycle_routes_enforce_auth_csrf_history_and_conflicts() {
    use axum::http::Method;
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let uri = format!("/api/v3/sessions/{sid}");
    let archive = format!("{uri}/archive");
    let cookie = ability_auth(&app).await;
    let body = json!({"client_request_id":"archive","expected_revision":0});
    assert_eq!(
        ability_request(&app, Method::POST, &archive, Some(body.clone()), None, None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        ability_request(
            &app,
            Method::POST,
            &archive,
            Some(body.clone()),
            Some(&cookie),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, archived) = ability_request(
        &app,
        Method::POST,
        &archive,
        Some(body.clone()),
        Some(&cookie),
        Some("ability-fixture"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(archived["session"]["status"], "archived");
    assert_eq!(
        ability_request(
            &app,
            Method::POST,
            &archive,
            Some(body),
            Some(&cookie),
            Some("ability-fixture")
        )
        .await
        .1,
        archived
    );
    let (_, list) = ability_request(
        &app,
        Method::GET,
        "/api/v3/sessions",
        None,
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(list["sessions"].as_array().unwrap().len(), 0);
    let (_, list) = ability_request(
        &app,
        Method::GET,
        "/api/v3/sessions?status=archived",
        None,
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(list["sessions"][0]["id"], sid);
    assert_eq!(
        ability_request(
            &app,
            Method::GET,
            "/api/v3/sessions?status=invalid",
            None,
            Some(&cookie),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        ability_request(&app, Method::GET, &uri, None, Some(&cookie), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let message = json!({"text":"blocked","client_message_id":"blocked"});
    assert_eq!(
        ability_request(
            &app,
            Method::POST,
            &format!("{uri}/messages"),
            Some(message),
            Some(&cookie),
            Some("ability-fixture")
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let unarchive = json!({"client_request_id":"unarchive","expected_revision":1});
    assert_eq!(
        ability_request(
            &app,
            Method::POST,
            &format!("{uri}/unarchive"),
            Some(unarchive.clone()),
            Some(&cookie),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, result) = ability_request(
        &app,
        Method::POST,
        &format!("{uri}/unarchive"),
        Some(unarchive.clone()),
        Some(&cookie),
        Some("ability-fixture"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["session"]["status"], "active");
    assert_eq!(
        ability_request(
            &app,
            Method::POST,
            &format!("{uri}/unarchive"),
            Some(unarchive),
            Some(&cookie),
            Some("ability-fixture")
        )
        .await
        .1,
        result
    );
    assert_eq!(
        ability_request(
            &app,
            Method::POST,
            "/api/v3/sessions/missing/archive",
            Some(json!({"client_request_id":"missing","expected_revision":0})),
            Some(&cookie),
            Some("ability-fixture")
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    // Lifecycle cannot cross the user authority or an inaccessible agent binding.
    sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES('lifecycleother','lifecycleother',?)")
        .bind(app.store.seal_account(&json!({"user_id":"lifecycleother","username":"lifecycleother"})).unwrap())
        .execute(&app.store.accounts_pool).await.unwrap();
    let other = app.store.for_user("lifecycleother").await.unwrap();
    other
        .put(
            "session:foreign-lifecycle",
            &json!({"id":"foreign-lifecycle","agent_id":"shared_default"}),
        )
        .await
        .unwrap();
    for path in [
        "/api/v3/sessions/foreign-lifecycle/archive",
        "/api/v3/sessions/foreign-lifecycle/unarchive",
    ] {
        assert_eq!(
            ability_request(
                &app,
                Method::POST,
                path,
                Some(json!({"client_request_id":"foreign","expected_revision":0})),
                Some(&cookie),
                Some("ability-fixture")
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
    }
    app.store
        .put(
            "session:inaccessible-lifecycle",
            &json!({"id":"inaccessible-lifecycle","agent_id":"missing-agent"}),
        )
        .await
        .unwrap();
    assert_eq!(
        ability_request(
            &app,
            Method::POST,
            "/api/v3/sessions/inaccessible-lifecycle/archive",
            Some(json!({"client_request_id":"inaccessible","expected_revision":0})),
            Some(&cookie),
            Some("ability-fixture")
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    // Archiving cancels pending approval; deletion keeps the session unavailable.
    app.store
        .put(
            "run:lifecycle-blocker",
            &json!({"id":"lifecycle-blocker","session_id":sid,"status":"waiting_approval"}),
        )
        .await
        .unwrap();
    assert_eq!(
        ability_request(
            &app,
            Method::POST,
            &archive,
            Some(json!({"client_request_id":"with-run","expected_revision":2})),
            Some(&cookie),
            Some("ability-fixture")
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        app.store
            .get("run:lifecycle-blocker")
            .await
            .unwrap()
            .unwrap()["status"],
        "cancelled"
    );
    let delete = json!({"client_request_id":"delete","expected_revision":3});
    assert_eq!(
        ability_request(
            &app,
            Method::DELETE,
            &uri,
            Some(delete.clone()),
            Some(&cookie),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        ability_request(
            &app,
            Method::DELETE,
            &uri,
            Some(delete.clone()),
            Some(&cookie),
            Some("ability-fixture")
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        ability_request(
            &app,
            Method::DELETE,
            &uri,
            Some(delete),
            Some(&cookie),
            Some("ability-fixture")
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        ability_request(&app, Method::GET, &uri, None, Some(&cookie), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        ability_request(
            &app,
            Method::POST,
            &format!("{uri}/unarchive"),
            Some(json!({"client_request_id":"after-delete","expected_revision":0})),
            Some(&cookie),
            Some("ability-fixture")
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn archived_session_patch_allows_only_the_settled_mark() {
    use axum::http::Method;
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let uri = format!("/api/v3/sessions/{sid}");
    let cookie = ability_auth(&app).await;
    let (status, archived) = ability_request(
        &app,
        Method::POST,
        &format!("{uri}/archive"),
        Some(json!({"client_request_id":"archive","expected_revision":0})),
        Some(&cookie),
        Some("ability-fixture"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(archived["session"]["status"], "archived");
    let revision = archived["session"]["metadata_revision"].clone();
    let (status, marked) = ability_request(
        &app,
        Method::PATCH,
        &uri,
        Some(json!({"client_request_id":"settle-archived","expected_revision":revision,"settled":true})),
        Some(&cookie),
        Some("ability-fixture"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{marked}");
    assert_eq!(marked["session"]["status"], "archived");
    assert_eq!(marked["session"]["settled"], true);
    let revision = marked["session"]["metadata_revision"].clone();
    let (status, refused) = ability_request(
        &app,
        Method::PATCH,
        &uri,
        Some(json!({"client_request_id":"rename-archived","expected_revision":revision,"title":"Nope"})),
        Some(&cookie),
        Some("ability-fixture"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(refused["error"], "Session not found");
    let (status, restored) = ability_request(
        &app,
        Method::POST,
        &format!("{uri}/unarchive"),
        Some(json!({"client_request_id":"unarchive","expected_revision":revision})),
        Some(&cookie),
        Some("ability-fixture"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{restored}");
    assert_eq!(restored["session"]["status"], "active");
    assert_eq!(restored["session"]["settled"], true);
    assert_eq!(
        ability_request(
            &app,
            Method::PATCH,
            "/api/v3/sessions/missing",
            Some(json!({"client_request_id":"missing","expected_revision":0,"settled":true})),
            Some(&cookie),
            Some("ability-fixture")
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn run_logs_route_is_admin_authenticated_and_run_scoped() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let other = conversation(&app).await;
    let rid = queued(&app, &sid).await;
    let other_rid = queued(&app, &other).await;
    let mut tx = app.store.pool.begin().await.unwrap();
    app.store
        .insert_interaction(
            &mut tx,
            &sid,
            &rid,
            "step:1",
            &json!({"type":"message","content":"selected private step"}),
        )
        .await
        .unwrap();
    app.store
        .insert_interaction(
            &mut tx,
            &other,
            &other_rid,
            "step:1",
            &json!({"type":"message","content":"foreign private step"}),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let path = format!("/api/v3/sessions/{sid}/runs/{rid}/logs");
    let request = |uri: &str, cookie: Option<&str>| {
        let mut builder = Request::builder().uri(uri);
        if let Some(cookie) = cookie {
            builder = builder.header("cookie", cookie);
        }
        builder.body(Body::empty()).unwrap()
    };
    assert_eq!(
        router(app.clone())
            .oneshot(request(&path, None))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let cookie = ability_auth(&app).await;
    assert_eq!(
        router(app.clone())
            .oneshot(request(
                &format!("/api/v3/sessions/{other}/runs/{rid}/logs"),
                Some(&cookie)
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        router(app.clone())
            .oneshot(request(&format!("{path}?after=-1"), Some(&cookie)))
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let response = router(app.clone())
        .oneshot(request(&path, Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let body: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body["run_id"], rid);
    assert!(body["events"]
        .as_array()
        .unwrap()
        .iter()
        .any(|event| event["payload"]["content"] == "selected private step"));
    assert!(body["events"]
        .as_array()
        .unwrap()
        .iter()
        .all(|event| event["run_id"] == rid));
    assert!(!body.to_string().contains("foreign private step"));
    let next = router(app)
        .oneshot(request(
            &format!("{path}?after={}", body["cursor"]),
            Some(&cookie),
        ))
        .await
        .unwrap();
    let page: Value =
        serde_json::from_slice(&axum::body::to_bytes(next.into_body(), 65536).await.unwrap())
            .unwrap();
    assert!(page["events"].as_array().unwrap().is_empty());
}

/// A member's Designer chat through the real router, every step they use: the routes must act as the signed-in person
/// (the request's own `App`), not as the router's default user. `POST /designer/sessions` took `State<App>`, so a
/// member who owns the designed agent was refused as not managing it (live 2026-12-26), and a member naming an agent
/// the default user owns would have been let in, with the hidden chat made in that account. Tests that handed in a
/// scoped `App` passed.
#[tokio::test]
async fn a_member_uses_a_designer_chat_for_their_own_agent_through_the_router() {
    // A member uses the Designer here: its audience is everyone (the default is administrators).
    let _everyone = webagent_configuration::designer::audience_for_test(
        webagent_configuration::designer::Audience::Everyone,
    );
    use crate::agent_storage::AgentStorageStoreExt;
    use crate::model_selection::ModelSelectionStoreExt;
    use webagent_configuration::designer::AGENT;
    let _on = webagent_configuration::designer::switched_for_test(true);
    let (_root, app) = fixture().await;
    app.store.ensure_designer_agent().await.unwrap();
    // A test model: the default agent's, also offered to the Designer (none ships in code).
    let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
    let mut roster = catalog.agent_models["shared_default"].clone();
    roster.agent_id = AGENT.into();
    catalog.agent_models.insert(AGENT.into(), roster);
    for entry in catalog.entries.values_mut() {
        entry.allowed_agents.insert(AGENT.into());
    }
    for connection in catalog.connections.values_mut() {
        connection.allowed_agents.insert(AGENT.into());
    }
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await
        .unwrap();
    let user_id = crate::plus_tier_moved_tests::member(&app, "routedesigner", "free").await;
    let mine = crate::plus_tier_moved_tests::owned_agent(&app, &user_id).await;
    let token = crate::runtime_tests::new_cookie();
    let generation =
        app.store.account_by_id(&user_id).await.unwrap().unwrap()["generation"].clone();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(token))),
            &json!({"user_id": user_id, "generation": generation, "csrf": "member-csrf", "expires": now() + 3600}),
        )
        .await
        .unwrap();
    let call = |method: &str, path: String, body: Value| {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("cookie", format!("v3_session={token}"))
            .header("x-csrf-token", "member-csrf")
            .body(Body::from(body.to_string()))
            .unwrap();
        let app = app.clone();
        async move {
            let response = router(app).oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
                .await
                .unwrap();
            (
                status,
                serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
            )
        }
    };
    let member = app.store.for_user(&user_id).await.unwrap();
    let hidden = |store: webagent_store_host::Store| async move {
        store
            .session_facts()
            .await
            .unwrap()
            .into_iter()
            .filter(|s| s.has(webagent_storage::revisions::FLAG_HIDDEN))
            .count()
    };
    let before = (
        hidden(app.store.clone()).await,
        hidden(member.clone()).await,
    );
    // An agent the member does not manage (the default user's own): refused, and no hidden chat appears for anyone.
    let (status, _) = call(
        "POST",
        "/api/v3/designer/sessions".into(),
        json!({"target_agent": "shared_default", "element": "bubble.user"}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "an agent the member does not manage is refused"
    );
    assert_eq!(
        (
            hidden(app.store.clone()).await,
            hidden(member.clone()).await
        ),
        before,
        "no hidden chat was made in any account"
    );
    // Their own agent: the chat is made in their account.
    let (status, made) = call(
        "POST",
        "/api/v3/designer/sessions".into(),
        json!({"target_agent": mine, "element": "bubble.user"}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the member who owns the agent gets their Designer chat: {made}"
    );
    assert_eq!(made["target_agent"], mine.as_str());
    let sid = made["id"].as_str().unwrap().to_owned();
    assert_eq!(
        hidden(member.clone()).await,
        before.1 + 1,
        "made in the member's own account"
    );
    assert_eq!(
        hidden(app.store.clone()).await,
        before.0,
        "not in the default user's"
    );
    // Send, read and stop, each through the router as the member.
    let (status, sent) = call(
        "POST",
        format!("/api/v3/sessions/{sid}/messages"),
        json!({"text": "darker", "client_message_id": uuid()}),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{sent}");
    assert!(
        sent["run_id"].is_string(),
        "the message starts a run: {sent}"
    );
    let (status, shown) = call("GET", format!("/api/v3/sessions/{sid}?tail=1"), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    assert!(shown["runs"].is_array(), "{shown}");
    let (status, stopped) = call(
        "POST",
        format!("/api/v3/sessions/{sid}/stop"),
        json!({"client_request_id": uuid()}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{stopped}");
}

/// A member who owns an agent reads and saves its chat-look settings through the settings rows: another owner's agent
/// is refused through the router before anything is read, and the chat configuration the rows read and save with
/// (`web_record`, `chat_config::patch` with the request's own `App`) answers the member for their own agent. The
/// rows' setting list itself is read from the checkout (`/code`), which tests do not have, so the save is driven at the
/// calls `/config/apply` makes.
#[tokio::test]
async fn a_member_saves_their_own_agents_chat_look_through_the_settings_rows() {
    let (_root, app) = fixture().await;
    let user_id = crate::plus_tier_moved_tests::member(&app, "routelook", "free").await;
    let mine = crate::plus_tier_moved_tests::owned_agent(&app, &user_id).await;
    let token = crate::runtime_tests::new_cookie();
    let generation =
        app.store.account_by_id(&user_id).await.unwrap().unwrap()["generation"].clone();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(token))),
            &json!({"user_id": user_id, "generation": generation, "csrf": "member-csrf", "expires": now() + 3600}),
        )
        .await
        .unwrap();
    let request = Request::builder()
        .method("POST")
        .uri("/api/v3/config/apply")
        .header("content-type", "application/json")
        .header("cookie", format!("v3_session={token}"))
        .header("x-csrf-token", "member-csrf")
        .body(Body::from(
            json!({"page": "agent:shared_default", "setting": "web.composer.style",
                "params": {"layer": "common"}, "value": "flat"})
            .to_string(),
        ))
        .unwrap();
    let response = router(app.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    // The request's own App, as the sign-in layer builds it for the member.
    let mut caller = app.clone();
    caller.store = app.store.for_user(&user_id).await.unwrap();
    let page = format!("agent:{mine}");
    let record = crate::api::composer::web_record(&caller, &page)
        .await
        .expect("the member reads their own agent's chat look");
    let body = serde_json::from_value(
        json!({"patch": {"composer": {"common": {"surface": {"style": "flat"}}}},
        "expected_revision": record["revision"]}),
    )
    .unwrap();
    let Json(saved) = crate::chat_config::patch(
        axum::Extension(caller.clone()),
        Path((mine.clone(), "web".to_owned())),
        Json(body),
    )
    .await
    .unwrap();
    assert_eq!(
        saved["overlay"]["composer"]["common"]["surface"]["style"], "flat",
        "{saved}"
    );
}

/// A sign-in for `user_id` through the real cookie and CSRF check, as the login route leaves it.
async fn designer_sign_in(app: &App, user_id: &str) -> String {
    let token = crate::runtime_tests::new_cookie();
    let generation = app.store.account_by_id(user_id).await.unwrap().unwrap()["generation"].clone();
    app.store
        .put_account_doc(
            &format!("auth:{}", digest(&json!(token))),
            &json!({"user_id": user_id, "generation": generation, "csrf": "designer-csrf", "expires": now() + 3600}),
        )
        .await
        .unwrap();
    token
}

/// One request through the full app router with `token`'s sign-in; the status and JSON answer.
async fn designer_call(
    app: &App,
    token: Option<&str>,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value, Vec<u8>) {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        request = request
            .header("cookie", format!("v3_session={token}"))
            .header("x-csrf-token", "designer-csrf");
    }
    let body = match body {
        Some(body) => {
            request = request.header("content-type", "application/json");
            Body::from(body.to_string())
        }
        None => Body::empty(),
    };
    let response = router(app.clone())
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap()
        .to_vec();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json, bytes)
}

/// The Designer's `audience` through the real router and real sign-ins. With administrators only:
/// the administrator is offered it and gets a hidden chat; a Free and a Plus member (whose hidden
/// chats were made while it was everyone), a guest and a test persona are not offered it, are
/// refused a new chat as absent, and the members' existing chats refuse a message. Under
/// everyone the members are offered it again (today's behaviour).
#[tokio::test]
async fn only_administrators_use_the_designer_unless_its_audience_is_everyone() {
    use crate::agent_storage::AgentStorageStoreExt;
    use webagent_accounts_host::AccountsStore as _;
    use webagent_configuration::designer::{audience_for_test, Audience};
    let _on = webagent_configuration::designer::switched_for_test(true);
    let (_root, app) = fixture().await;
    app.store.ensure_designer_agent().await.unwrap();
    let offered = |token: String| {
        let app = app.clone();
        async move {
            let (status, body, _) =
                designer_call(&app, Some(&token), "GET", "/api/v3/designer", None).await;
            status.is_success() && body["available"] == true
        }
    };
    let new_chat = |token: String, agent: String| {
        let app = app.clone();
        async move {
            designer_call(
                &app,
                Some(&token),
                "POST",
                "/api/v3/designer/sessions",
                Some(json!({"target_agent": agent, "element": "composer"})),
            )
            .await
        }
    };
    // Members, each with an agent of their own and a hidden chat made while it was everyone.
    crate::plus_tier_moved_tests::add_tier(&app, "plus").await;
    let everyone = audience_for_test(Audience::Everyone);
    let mut members = Vec::new();
    for (name, tier) in [("audroutefree", "free"), ("audrouteplus", "plus")] {
        let user = crate::plus_tier_moved_tests::member(&app, name, tier).await;
        let mine = crate::plus_tier_moved_tests::owned_agent(&app, &user).await;
        let token = designer_sign_in(&app, &user).await;
        assert!(offered(token.clone()).await, "{tier}: everyone");
        let (status, made, _) = new_chat(token.clone(), mine.clone()).await;
        assert_eq!(status, StatusCode::OK, "{tier}: {made}");
        let sid = made["id"].as_str().unwrap().to_owned();
        members.push((tier, token, mine, sid));
    }
    // A test persona (a test account's own sign-in) is offered it under everyone too.
    let persona_sid = "11111111-2222-4333-8444-666666666666";
    let persona_run = "aaaaaaaa-bbbb-4ccc-8ddd-ffffffffffff";
    let admin_store = app.store.for_user("admin").await.unwrap();
    sqlx::query("INSERT INTO run_index(id,session_id,status,updated_at) VALUES(?,?,'running',1)")
        .bind(persona_run)
        .bind(persona_sid)
        .execute(&admin_store.pool)
        .await
        .unwrap();
    let persona = app
        .store
        .accounts_repository()
        .issue_test_persona_session(
            "test_free",
            now(),
            600,
            webagent_accounts::TestPersonaBinding {
                creator_user_id: "admin",
                creator_session_id: persona_sid,
                creator_run_id: persona_run,
            },
        )
        .await
        .unwrap();
    let persona_call = |method: &'static str, uri: &'static str, body: Value| {
        let app = app.clone();
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("cookie", format!("v3_session={}", persona.token))
            .header("x-csrf-token", &persona.csrf)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        async move {
            let response = router(app).oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
                .await
                .unwrap();
            (
                status,
                serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
            )
        }
    };
    let (status, shown) = persona_call("GET", "/api/v3/designer", Value::Null).await;
    assert_eq!(
        (status, shown["available"].clone()),
        (StatusCode::OK, json!(true)),
        "a test persona under everyone"
    );
    drop(everyone);

    let administrators = audience_for_test(Audience::Administrators);
    let admin = designer_sign_in(&app, "admin").await;
    assert!(
        offered(admin.clone()).await,
        "the administrator is offered it"
    );
    let (status, made, _) = new_chat(admin.clone(), "shared_default".into()).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the administrator's new chat: {made}"
    );
    for (tier, token, mine, sid) in &members {
        assert!(!offered(token.clone()).await, "{tier}: not offered");
        let (status, refused, _) = new_chat(token.clone(), mine.clone()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{tier}: {refused}");
        assert_eq!(
            refused["error"], "Designer unavailable",
            "{tier}: {refused}"
        );
        let (status, sent, _) = designer_call(
            &app,
            Some(token.as_str()),
            "POST",
            &format!("/api/v3/sessions/{sid}/messages"),
            Some(json!({"text": "darker", "client_message_id": uuid()})),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{tier}: {sent}");
        assert!(sent["run_id"].is_null(), "{tier}: no run: {sent}");
    }
    let guest = app.store.create_guest_account().await.unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let guest_token = designer_sign_in(&app, &guest).await;
    assert!(!offered(guest_token.clone()).await, "a guest");
    let (status, _, _) = new_chat(guest_token, "shared_default".into()).await;
    assert!(!status.is_success(), "a guest: {status}");
    let (status, shown) = persona_call("GET", "/api/v3/designer", Value::Null).await;
    assert!(
        !(status.is_success() && shown["available"] == true),
        "a test persona: {shown}"
    );
    let (status, _) = persona_call(
        "POST",
        "/api/v3/designer/sessions",
        json!({"target_agent": "shared_default", "element": "composer"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a test persona");
    drop(administrators);

    // Everyone again: today's behaviour, the members are offered it and make chats.
    let _everyone = audience_for_test(Audience::Everyone);
    for (tier, token, mine, _) in &members {
        assert!(offered(token.clone()).await, "{tier}");
        let (status, made, _) = new_chat(token.clone(), mine.clone()).await;
        assert_eq!(status, StatusCode::OK, "{tier}: {made}");
    }
}

const DESIGNER_LOOK: &str = "{\"composer\":{\"common\":{\"surface\":{\"style\":\"flat\"}}}}";

/// The Chat designer page's chat-config routes for a signed-in Free member: their own agent's look
/// is read, saved and reset through the router and lands in that agent's record; the default
/// user's agent, another member's agent, a guest and the model documents answer 404 (or no
/// sign-in) and change nothing; an administrator still manages the default agent and its models.
#[tokio::test]
async fn the_chat_designer_config_routes_serve_a_member_their_own_agent_only() {
    let (_root, app) = fixture().await;
    let member = crate::plus_tier_moved_tests::member(&app, "designerpage", "free").await;
    let mine = crate::plus_tier_moved_tests::owned_agent(&app, &member).await;
    let other = crate::plus_tier_moved_tests::member(&app, "designerother", "free").await;
    let theirs = crate::plus_tier_moved_tests::owned_agent(&app, &other).await;
    let token = designer_sign_in(&app, &member).await;
    let uri =
        |agent: &str, document: &str| format!("/api/v3/agents/{agent}/chat-config/{document}");
    let look: Value = serde_json::from_str(DESIGNER_LOOK).unwrap();
    let stored = |agent: String| {
        let store = app.store.clone();
        async move {
            crate::chat_config::record(&store, &agent, "web")
                .await
                .unwrap()
        }
    };

    // (a) Their own agent: read, save, read back from the agent's own record, reset.
    let (status, read, _) =
        designer_call(&app, Some(&token), "GET", &uri(&mine, "web"), None).await;
    assert_eq!(status, StatusCode::OK, "{read}");
    let body = json!({"patch": look, "expected_revision": read["revision"]});
    let (status, saved, _) =
        designer_call(&app, Some(&token), "PATCH", &uri(&mine, "web"), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let kept = stored(mine.clone()).await;
    assert_eq!(
        kept["overlay"]["composer"]["common"]["surface"]["style"], "flat",
        "{kept}"
    );
    for document in ["chat", "welcome", "controls"] {
        let (status, view, _) =
            designer_call(&app, Some(&token), "GET", &uri(&mine, document), None).await;
        assert_eq!(status, StatusCode::OK, "{document}: {view}");
    }
    let body = json!({"expected_revision": kept["revision"]});
    let (status, cleared, _) =
        designer_call(&app, Some(&token), "DELETE", &uri(&mine, "web"), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{cleared}");
    assert!(stored(mine.clone()).await["overlay"]["composer"].is_null());

    // (e) The model documents stay with administrators, even on the member's own agent.
    for document in [
        webagent_models::levels::DOCUMENT,
        webagent_models::backup_policy::DOCUMENT,
    ] {
        let (status, _, _) =
            designer_call(&app, Some(&token), "GET", &uri(&mine, document), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{document}");
        let body = json!({"patch": {}, "expected_revision": 0});
        let (status, _, _) = designer_call(
            &app,
            Some(&token),
            "PATCH",
            &uri(&mine, document),
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{document}");
    }

    // (b) The default user's agent and another member's: 404 for every method, nothing changed.
    for agent in ["shared_default".to_owned(), theirs.clone()] {
        let before = stored(agent.clone()).await;
        let (status, _, _) =
            designer_call(&app, Some(&token), "GET", &uri(&agent, "web"), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{agent}");
        let body = json!({"patch": look, "expected_revision": before["revision"]});
        let (status, _, _) =
            designer_call(&app, Some(&token), "PATCH", &uri(&agent, "web"), Some(body)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{agent}");
        let body = json!({"expected_revision": before["revision"]});
        let (status, _, _) = designer_call(
            &app,
            Some(&token),
            "DELETE",
            &uri(&agent, "web"),
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{agent}");
        assert_eq!(stored(agent.clone()).await, before, "{agent}");
    }

    // (c) A guest is refused, whether its plain cookie is turned away at sign-in or at the handler.
    let guest = app.store.create_guest_account().await.unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let guest_token = designer_sign_in(&app, &guest).await;
    let before = stored("shared_default".to_owned()).await;
    let body = json!({"patch": look, "expected_revision": before["revision"]});
    let (status, _, _) = designer_call(
        &app,
        Some(&guest_token),
        "PATCH",
        &uri("shared_default", "web"),
        Some(body),
    )
    .await;
    assert!(!status.is_success(), "{status}");
    assert_eq!(stored("shared_default".to_owned()).await, before);
    // And at the handler itself, with the guest's own request App.
    let mut guest_app = app.clone();
    guest_app.store = app.store.for_user(&guest).await.unwrap();
    let refused = crate::chat_config::get(
        axum::Extension(guest_app),
        Path(("shared_default".to_owned(), "web".to_owned())),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.0, StatusCode::NOT_FOUND);

    // (d) An administrator still manages the default agent, its models included.
    let admin = designer_sign_in(&app, "admin").await;
    let (status, read, _) = designer_call(
        &app,
        Some(&admin),
        "GET",
        &uri("shared_default", "web"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{read}");
    let body = json!({"patch": look, "expected_revision": read["revision"]});
    let (status, saved, _) = designer_call(
        &app,
        Some(&admin),
        "PATCH",
        &uri("shared_default", "web"),
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(
        stored("shared_default".to_owned()).await["overlay"]["composer"]["common"]["surface"]
            ["style"],
        "flat"
    );
    let (status, _, _) = designer_call(
        &app,
        Some(&admin),
        "GET",
        &uri("shared_default", webagent_models::levels::DOCUMENT),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

/// Every picture request the Chat designer page makes answers a signed-in member on their own agent:
/// list, add, remove, and a picture the Designer kept for them (`designer_add_picture`) is listed and
/// served back. The default user's agent refuses the same requests with 404 and keeps no picture.
#[tokio::test]
async fn the_chat_designer_image_routes_serve_a_member_their_own_agent_only() {
    const SVG: &str = "<svg viewBox='0 0 4 4'><path d='M0 0h4'/></svg>";
    let (_root, app) = fixture().await;
    let member = crate::plus_tier_moved_tests::member(&app, "designerpics", "free").await;
    let mine = crate::plus_tier_moved_tests::owned_agent(&app, &member).await;
    let token = designer_sign_in(&app, &member).await;
    let images = |agent: &str| format!("/api/v3/agents/{agent}/chat-images");

    let (status, listed, _) = designer_call(&app, Some(&token), "GET", &images(&mine), None).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["images"].as_array().map(Vec::len), Some(0));
    let (status, added, _) = designer_call(
        &app,
        Some(&token),
        "POST",
        &images(&mine),
        Some(json!({"svg": SVG})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let id = added["id"].as_str().unwrap().to_owned();
    let (_, listed, _) = designer_call(&app, Some(&token), "GET", &images(&mine), None).await;
    assert_eq!(listed["images"][0]["id"], id.as_str(), "{listed}");
    let (status, removed, _) = designer_call(
        &app,
        Some(&token),
        "DELETE",
        &format!("{}/{id}", images(&mine)),
        None,
    )
    .await;
    assert_eq!(
        (status, removed["removed"].clone()),
        (StatusCode::OK, json!(true))
    );

    // A picture the Designer drew for the member, kept with the member's own request App.
    let mut caller = app.clone();
    caller.store = app.store.for_user(&member).await.unwrap();
    let call = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(
        b"designer-picture-call",
    ));
    let made = crate::chat_images::add_made(
        &caller,
        &mine,
        "designer-session",
        crate::chat_images::NewPicture::Svg(SVG.into()),
        &call,
    )
    .await
    .unwrap();
    let (_, listed, _) = designer_call(&app, Some(&token), "GET", &images(&mine), None).await;
    assert_eq!(listed["images"][0]["src"], made["src"], "{listed}");
    let src = made["src"].as_str().unwrap();
    let (status, _, bytes) = designer_call(&app, Some(&token), "GET", src, None).await;
    assert_eq!((status, bytes.as_slice()), (StatusCode::OK, SVG.as_bytes()));

    // The default user's agent: 404 for list, add and remove, and nothing is kept there.
    let (status, _, _) =
        designer_call(&app, Some(&token), "GET", &images("shared_default"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = designer_call(
        &app,
        Some(&token),
        "POST",
        &images("shared_default"),
        Some(json!({"svg": SVG})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = designer_call(
        &app,
        Some(&token),
        "DELETE",
        &format!("{}/{id}", images("shared_default")),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let admin = designer_sign_in(&app, "admin").await;
    let (status, listed, _) =
        designer_call(&app, Some(&admin), "GET", &images("shared_default"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        listed["images"].as_array().map(Vec::len),
        Some(0),
        "{listed}"
    );
}
