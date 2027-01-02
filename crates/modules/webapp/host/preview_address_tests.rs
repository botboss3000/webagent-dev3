//! The preview address reaches no app route, and a pass opens one preview once.
use super::*;
use axum::body::Body;
use tower::ServiceExt;

const HOST: &str = "preview.example.test";

struct Setup {
    root: tempfile::TempDir,
    router: axum::Router,
    app: crate::App,
    sid: String,
    token: String,
    csrf: String,
}

/// Points this test at its own settings file.
fn configure(setup: &Setup, address: &str, enabled: bool) {
    let file = setup.root.path().join("app-settings.json");
    let settings = json!({"page_previews":{"address":address,"enabled":enabled}});
    std::fs::write(&file, settings.to_string()).unwrap();
    SETTINGS.set(Some(file));
}

/// A signed-in administrator with one chat and two previews in its workspace.
async fn setup() -> Setup {
    let (root, app) = crate::runtime_tests::fixture().await;
    let sid = crate::runtime_tests::conversation(&app).await;
    let (token, csrf) = (crate::runtime_tests::new_cookie(), crate::uuid());
    let account = app.store.account_by_id("admin").await.unwrap().unwrap();
    app.store
        .put_account_doc(
            &format!("auth:{}", crate::digest(&json!(token))),
            &json!({"user_id":"admin","generation":account["generation"],"csrf":csrf,
                "expires":crate::now()+3600}),
        )
        .await
        .unwrap();
    let workspaces = root.path().join("test-workspaces");
    for variant in ["option-a", "option-b"] {
        let folder = workspaces
            .join(&sid)
            .join("previews")
            .join(variant)
            .join("web");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("index.html"), format!("page {variant}")).unwrap();
    }
    WORKSPACES.set(Some(workspaces));
    WEB.set(Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("web")));
    let setup = Setup {
        root,
        router: crate::router(app.clone()),
        app,
        sid,
        token,
        csrf,
    };
    configure(&setup, &format!("https://{HOST}"), true);
    setup
}

/// One request through the whole app, with the administrator's sign-in and `cookie` beside it.
async fn send(
    setup: &Setup,
    host: &str,
    method: &str,
    path: &str,
    cookie: &str,
    body: &str,
) -> Response {
    send_as(setup, host, (method, path), cookie, body, None).await
}

async fn send_as(
    setup: &Setup,
    host: &str,
    (method, path): (&str, &str),
    cookie: &str,
    body: &str,
    bearer: Option<&str>,
) -> Response {
    let mut request = axum::http::Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, host)
        .header(
            header::COOKIE,
            format!("v3_session={}; {cookie}", setup.token),
        )
        .header("x-csrf-token", &setup.csrf)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(bearer) = bearer {
        request = request.header(header::AUTHORIZATION, format!("Bearer {bearer}"));
    }
    let request = request.body(Body::from(body.to_owned())).unwrap();
    setup.router.clone().oneshot(request).await.unwrap()
}

async fn text(response: Response) -> String {
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Asks the app for a link to `variant` and returns its path and query.
async fn link(setup: &Setup, variant: &str) -> String {
    let path = format!("/api/v3/sessions/{}/page-preview", setup.sid);
    let body = json!({"variant": variant}).to_string();
    let response = send(setup, "app.example.test", "POST", &path, "", &body).await;
    assert_eq!(response.status(), StatusCode::OK);
    let answer: Value = serde_json::from_str(&text(response).await).unwrap();
    let url = answer["url"].as_str().unwrap();
    url.strip_prefix(&format!("https://{HOST}"))
        .unwrap()
        .to_owned()
}

/// The cookie an opened preview leaves, as the browser sends it back.
fn cookie(response: &Response) -> String {
    let set = response.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(set.starts_with("__Host-page_preview="), "{set}");
    for part in [
        "; Path=/;",
        "HttpOnly",
        "Secure",
        "SameSite=Lax",
        "Max-Age=43200",
    ] {
        assert!(set.contains(part), "{part}");
    }
    assert!(!set.contains("Domain"));
    set.split(';').next().unwrap().to_owned()
}

async fn opened(setup: &Setup, variant: &str) -> String {
    let entry = link(setup, variant).await;
    let response = send(setup, HOST, "GET", &entry, "", "").await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()[header::LOCATION], "/app");
    assert_eq!(
        response.headers()["clear-site-data"],
        "\"cache\", \"storage\""
    );
    cookie(&response)
}

/// A concrete path for a route pattern.
fn concrete(pattern: &str, sid: &str) -> String {
    let parts = pattern.split('/').map(|part| match part {
        "{sid}" => sid,
        part if part.starts_with('{') => "fixture",
        part => part,
    });
    parts.collect::<Vec<_>>().join("/")
}

#[tokio::test]
async fn every_app_route_is_refused_at_the_preview_address() {
    let setup = setup().await;
    let view = opened(&setup, "option-a").await;
    let guarded = crate::api::route_guard_table::GUARDED
        .lines()
        .filter_map(|line| line.split_once(" /"))
        .map(|(_, path)| format!("/{path}"));
    let listed = crate::api::credential_routes::ROUTES
        .iter()
        .map(|route| route.path.to_owned());
    let paths: std::collections::BTreeSet<String> = guarded
        .chain(listed)
        .filter(|path| path.starts_with('/'))
        .map(|pattern| concrete(&pattern, &setup.sid))
        .collect();
    assert!(paths.len() > 400, "too few routes: {}", paths.len());
    let web = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("web");
    let samples: Value =
        serde_json::from_slice(&std::fs::read(web.join(answers::SAMPLES)).unwrap()).unwrap();
    let samples: Vec<Value> = samples["answers"]
        .as_object()
        .unwrap()
        .values()
        .cloned()
        .collect();
    assert!(!samples.is_empty());
    // With the administrator's real sign-in and request token beside the preview's cookie.
    for (n, path) in paths.iter().enumerate() {
        // Every route is tried with a read and a write; the other methods on every eighth, as
        // the answer never looks at more than the method and the path.
        let methods = if n % 8 == 0 {
            &["POST", "PUT", "PATCH", "DELETE", "OPTIONS"][..]
        } else {
            &["POST"][..]
        };
        for method in methods {
            let response = send(&setup, HOST, method, path, &view, "{}").await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{method} {path}");
            let answer = text(response).await;
            assert!(
                answer.contains(answers::NOTHING_SAVED),
                "{method} {path}: {answer}"
            );
        }
        let public_file = path.starts_with("/web") || path.starts_with("/config/");
        let app_page = webagent_webapp::pages::agent_page(path);
        if public_file || app_page || matches!(path.as_str(), "/" | "/app") {
            continue;
        }
        let response = send(&setup, HOST, "GET", path, &view, "").await;
        if n % 8 == 0 {
            let head = send(&setup, HOST, "HEAD", path, &view, "").await;
            assert_eq!(head.status(), response.status(), "HEAD {path}");
            // Another kind of sign-in (a widget's, an extension's) changes nothing either.
            let read = ("GET", path.as_str());
            let bearer = send_as(&setup, HOST, read, &view, "", Some("fixture")).await;
            assert_eq!(bearer.status(), response.status(), "{path} with a bearer");
        }
        if response.status() == StatusCode::OK {
            let answer: Value = serde_json::from_str(&text(response).await).unwrap();
            assert!(
                samples.contains(&answer),
                "GET {path} is not a sample: {answer}"
            );
        } else {
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "GET {path}");
        }
    }
    let sample = send(&setup, HOST, "GET", "/api/v3/auth/me", &view, "").await;
    let sample: Value = serde_json::from_str(&text(sample).await).unwrap();
    assert_eq!(sample["user_id"], "sample-user");
    // Without an opened preview even the screen files and samples are refused.
    for path in [
        "/",
        "/app",
        "/web/chat/chat.js",
        "/api/v3/auth/me",
        "/health/ready",
        "/none",
    ] {
        for wrong in ["", "__Host-page_preview=", "__Host-page_preview=7b7d"] {
            let response = send(&setup, HOST, "GET", path, wrong, "").await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
        }
    }
}

#[tokio::test]
async fn the_app_itself_never_shows_a_preview() {
    let setup = setup().await;
    let app = "app.example.test";
    let old = format!("/api/v3/sessions/{}/ui-preview", setup.sid);
    let body = r#"{"variant":"option-a"}"#;
    for (method, path) in [
        ("POST", old.clone()),
        ("GET", format!("{old}/option-a")),
        ("GET", "/api/v3/ui-preview".into()),
    ] {
        let response = send(&setup, app, method, &path, "", body).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {path}");
        assert!(response.headers().get(header::SET_COOKIE).is_none());
    }
    // An opened preview shows its page at its own address, and never at the app's.
    let view = opened(&setup, "option-a").await;
    let shown = text(send(&setup, HOST, "GET", "/app", &view, "").await).await;
    assert_eq!(shown, "page option-a");
    let own = text(send(&setup, app, "GET", "/app", &view, "").await).await;
    assert!(!own.contains("page option-a"), "{own}");
}

#[tokio::test]
async fn a_waiting_approval_cannot_be_decided_from_a_preview() {
    use webagent_access_host_storage::AccessPolicyStore;
    let setup = setup().await;
    let view = opened(&setup, "option-a").await;
    let access = setup
        .app
        .store
        .live_access("admin", "shared_default")
        .await
        .unwrap()
        .revision;
    let rid = crate::runtime_tests::queued(&setup.app, &setup.sid).await;
    let mut run = setup.app.run(&rid).await.unwrap();
    run["status"] = json!("waiting_approval");
    run["phase"] = json!("tools");
    run["calls"] = json!([{"type":"function_call","call_id":"c1","name":"get_time",
        "arguments":"{}"}]);
    run["pending"] = json!({"id":"ap-preview","name":"get_time","arguments":{},"call_id":"c1",
        "digest":crate::digest(&json!({})),"access_revision":access,"state":"waiting",
        "decision":null});
    setup.app.save(&mut run).await.unwrap();
    let path = "/api/v3/approvals/ap-preview/decision";
    let body = json!({"client_request_id":crate::uuid(),"decision":"deny"}).to_string();
    let refused = send(&setup, HOST, "POST", path, &view, &body).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let kept = setup.app.run(&rid).await.unwrap();
    assert_eq!(kept["status"], "waiting_approval");
    // The same request at the app's own address is accepted, so the address is what refused it.
    let decided = send(&setup, "app.example.test", "POST", path, &view, &body).await;
    assert!(decided.status().is_success(), "{}", decided.status());
}

#[tokio::test]
async fn a_pass_works_once_and_for_one_preview() {
    let setup = setup().await;
    let entry = link(&setup, "option-a").await;
    // Only opening the link uses the pass, and the app's own address does not know it.
    assert_eq!(
        send(&setup, HOST, "HEAD", &entry, "", "").await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&setup, "app.example.test", "GET", &entry, "", "")
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let first = send(&setup, HOST, "GET", &entry, "", "").await;
    let view = cookie(&first);
    let again = send(&setup, HOST, "GET", &entry, "", "").await;
    assert_eq!(again.status(), StatusCode::FORBIDDEN);
    assert!(again.headers().get(header::SET_COOKIE).is_none());
    let other = opened(&setup, "option-b").await;
    for (held, page) in [(&view, "page option-a"), (&other, "page option-b")] {
        let shown = send(&setup, HOST, "GET", "/app", held, "").await;
        assert_eq!(text(shown).await, page);
    }
    // A changed cookie is no preview.
    let mut broken = view.clone();
    let last = if broken.pop() == Some('0') { '1' } else { '0' };
    broken.push(last);
    let refused = send(&setup, HOST, "GET", "/app", &broken, "").await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert!(
        send(&setup, HOST, "GET", "/open?pass=", "", "")
            .await
            .status()
            == StatusCode::FORBIDDEN
    );
}

fn view_until(setup: &Setup, generation: Value, expires: u64) -> View {
    View {
        user_id: "admin".into(),
        generation,
        session_id: setup.sid.clone(),
        variant: "option-a".into(),
        expires,
    }
}

#[tokio::test]
async fn passes_and_previews_end_by_time_and_with_the_account() {
    let setup = setup().await;
    let now = webagent_host_core::now();
    let generation = administrator_generation(&setup.app, "admin").await.unwrap();
    let good = view_until(&setup, generation.clone(), now + 60);
    keep("late", good.clone(), now);
    assert!(take("late", now + PASS_SECONDS).is_none());
    assert!(take("late", now).is_none(), "a late try uses the pass up");
    assert!(current(&setup.app, &good).await);
    assert!(!current(&setup.app, &view_until(&setup, generation, now)).await);
    assert!(!current(&setup.app, &view_until(&setup, json!("earlier"), now + 60)).await);
    // An ordinary member is no administrator, so holds no preview.
    let member = setup
        .app
        .store
        .create_user_account("preview_member", "fixture-only-password-hash")
        .await
        .unwrap();
    let id = member["user_id"].as_str().unwrap();
    assert!(administrator_generation(&setup.app, id).await.is_none());
}

#[test]
fn unused_passes_stay_bounded_per_account() {
    let view = |user: &str| View {
        user_id: user.into(),
        generation: json!("g"),
        session_id: "s".into(),
        variant: "v".into(),
        expires: 10_000,
    };
    // Real time: tests running beside this one drop every pass that has ended.
    let now = webagent_host_core::now();
    for n in 0..20u64 {
        keep(&format!("bound-{n}"), view("bound-user"), now + n);
    }
    let kept = (0..20u64)
        .filter(|n| take(&format!("bound-{n}"), now + 19).is_some())
        .collect::<Vec<_>>();
    assert_eq!(kept, (12..20).collect::<Vec<_>>());
}

#[tokio::test]
async fn switched_off_nothing_changes_and_nothing_opens() {
    let setup = setup().await;
    let view = opened(&setup, "option-a").await;
    let mint = format!("/api/v3/sessions/{}/page-preview", setup.sid);
    let body = r#"{"variant":"option-a"}"#;
    // The address is set but off: it answers nothing at all.
    configure(&setup, &format!("https://{HOST}"), false);
    for path in [
        "/app",
        "/api/v3/auth/me",
        "/health/ready",
        "/web/chat/chat.js",
    ] {
        let response = send(&setup, HOST, "GET", path, &view, "").await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
    let refused = send(&setup, "app.example.test", "POST", &mint, "", body).await;
    assert_eq!(refused.status(), StatusCode::NOT_FOUND);
    // Settings nobody can read: a host that may be the preview address is not given the app.
    std::fs::write(setup.root.path().join("app-settings.json"), "{").unwrap();
    let unknown = send(&setup, HOST, "GET", "/api/v3/auth/me", &view, "").await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    let local = send(&setup, "127.0.0.1:8080", "GET", "/api/v3/auth/me", "", "").await;
    assert_eq!(local.status(), StatusCode::OK);
    // No address, as released: every host is the app, as before.
    configure(&setup, "", false);
    let refused = send(&setup, "app.example.test", "POST", &mint, "", body).await;
    assert_eq!(refused.status(), StatusCode::NOT_FOUND);
    assert!(text(refused).await.contains("aren't set up yet"));
    let me = send(&setup, HOST, "GET", "/api/v3/auth/me", "", "").await;
    assert_eq!(me.status(), StatusCode::OK);
    assert!(text(me).await.contains("csrf_token"));
}

#[tokio::test]
async fn a_link_needs_an_administrators_own_chat_and_an_existing_preview() {
    let setup = setup().await;
    let path = format!("/api/v3/sessions/{}/page-preview", setup.sid);
    let unknown = format!("/api/v3/sessions/{}/page-preview", crate::uuid());
    for (path, body, status) in [
        (&path, r#"{"variant":"option-c"}"#, StatusCode::NOT_FOUND),
        (
            &path,
            r#"{"variant":"../option-a"}"#,
            StatusCode::BAD_REQUEST,
        ),
        (
            &path,
            r#"{"variant":null}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            &path,
            r#"{"variant":"option-a","source_session":"../x"}"#,
            StatusCode::FORBIDDEN,
        ),
        (&unknown, r#"{"variant":"option-a"}"#, StatusCode::NOT_FOUND),
    ] {
        let response = send(&setup, "app.example.test", "POST", path, "", body).await;
        assert_eq!(response.status(), status, "{body}");
    }
    // A sub-agent of this chat may hold the variant; another chat of the same person may not.
    let child = crate::runtime_tests::conversation(&setup.app).await;
    let folder = workspace(&child).join("previews/option-d/web");
    std::fs::create_dir_all(&folder).unwrap();
    let body = json!({"variant":"option-d","source_session":child}).to_string();
    let other = send(&setup, "app.example.test", "POST", &path, "", &body).await;
    assert_eq!(other.status(), StatusCode::FORBIDDEN);
    let origin = json!({"parent_session_id":setup.sid,"root_session_id":setup.sid,"depth":1});
    let record = format!("core_spawn_origin:{child}");
    setup.app.store.put(&record, &origin).await.unwrap();
    let own = send(&setup, "app.example.test", "POST", &path, "", &body).await;
    assert_eq!(own.status(), StatusCode::OK);
    let member = Json(Choice {
        variant: "option-a".into(),
        source_session: None,
    });
    let account = setup
        .app
        .store
        .create_user_account("preview_other", "fixture-only-password-hash")
        .await
        .unwrap();
    let refused = open(
        axum::Extension(setup.app.clone()),
        axum::Extension(json!({"_user_id":account["user_id"]})),
        RoutePath(setup.sid.clone()),
        member,
    )
    .await;
    assert!(!refused.status().is_success(), "{}", refused.status());
}

/// The path and query of the link an agent's browser gets, or why there is none.
async fn agent_link(
    setup: &Setup,
    actor: &str,
    sid: &str,
    variant: &str,
    source: Option<&str>,
) -> Result<String, &'static str> {
    let look = look(&setup.app, actor, sid, variant, source)
        .await
        .unwrap()
        .map_err(|(_, why)| why)?;
    assert_eq!(look.origin, format!("https://{HOST}"));
    Ok(look.link.strip_prefix(&look.origin).unwrap().to_owned())
}

#[tokio::test]
async fn an_agents_pass_opens_one_preview_once() {
    let setup = setup().await;
    let entry = agent_link(&setup, "admin", &setup.sid, "option-a", None)
        .await
        .unwrap();
    // A pass waits in memory only for a person, so agents never push out a person's link.
    let kept = PASSES
        .lock()
        .unwrap()
        .values()
        .any(|(view, _)| view.session_id == setup.sid);
    assert!(!kept);
    let response = send(&setup, HOST, "GET", &entry, "", "").await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let cookie = cookie(&response);
    let page = text(send(&setup, HOST, "GET", "/app", &cookie, "").await).await;
    assert_eq!(page, "page option-a");
    let (path, pass) = entry.split_once("pass=").unwrap();
    for again in [entry.clone(), format!("{path}pass={}", pass.to_uppercase())] {
        let response = send(&setup, HOST, "GET", &again, "", "").await;
        assert!(response.headers().get(header::SET_COOKIE).is_none());
    }
    // Neither late, nor sealed for something else.
    let now = webagent_host_core::now();
    let generation = administrator_generation(&setup.app, "admin").await.unwrap();
    let seal = |aad: &[u8], until: u64| {
        let view = view_until(&setup, generation.clone(), now + 60);
        let plain = serde_json::to_vec(&(view, until)).unwrap();
        hex::encode(setup.app.store.codec.seal_bytes(aad, &plain).unwrap())
    };
    assert!(take_look(&setup.app, &seal(LOOK_SEAL, now), now).is_none());
    assert!(take_look(&setup.app, &seal(SEAL, now + 60), now).is_none());
    assert!(take_look(&setup.app, &seal(LOOK_SEAL, now + 60), now).is_some());
}

#[tokio::test]
async fn an_agent_looks_only_in_an_administrators_own_conversation() {
    let setup = setup().await;
    let sid = setup.sid.clone();
    let other = crate::runtime_tests::conversation(&setup.app).await;
    let folder = workspace(&other).join("previews/option-d/web");
    std::fs::create_dir_all(&folder).unwrap();
    let member = setup
        .app
        .store
        .create_user_account("preview_looker", "fixture-only-password-hash")
        .await
        .unwrap();
    let member = member["user_id"].as_str().unwrap().to_owned();
    let unknown = crate::uuid();
    for (actor, chat, variant, source, why) in [
        ("admin", &sid, "option-c", None, "Preview not found"),
        ("admin", &sid, "../option-a", None, "Invalid variant"),
        (
            "admin",
            &sid,
            "option-d",
            Some(other.as_str()),
            "Not a session of this conversation",
        ),
        ("admin", &unknown, "option-a", None, "Session not found"),
        // A member writing in the administrator's shared chat gets none of their rights.
        (
            member.as_str(),
            &sid,
            "option-a",
            None,
            "Only an administrator can open page previews, in their own chat",
        ),
    ] {
        let refused = agent_link(&setup, actor, chat, variant, source).await;
        assert_eq!(refused.unwrap_err(), why, "{actor} {variant}");
    }
    // An administrator in a chat of someone else's.
    let theirs = setup.app.store.for_user(&member).await.unwrap();
    let key = webagent_host_core::key("session", &unknown);
    theirs.put(&key, &json!({"id":unknown})).await.unwrap();
    let refused = agent_link(&setup, "admin", &unknown, "option-a", None).await;
    assert_eq!(refused.unwrap_err(), "Session not found");
    // A sub-agent of the chat, both ways.
    let origin = json!({"parent_session_id":sid,"root_session_id":sid,"depth":1});
    let record = format!("core_spawn_origin:{other}");
    setup.app.store.put(&record, &origin).await.unwrap();
    for (chat, variant, source) in [
        (&sid, "option-d", Some(other.as_str())),
        (&other, "option-d", None),
        (&other, "option-a", Some(sid.as_str())),
    ] {
        let link = agent_link(&setup, "admin", chat, variant, source).await;
        assert!(link.is_ok(), "{variant} {link:?}");
    }
    let origin = format!("https://{HOST}");
    assert!(stands(&setup.app, "admin", &origin).await);
    assert!(!stands(&setup.app, &member, &origin).await);
    assert!(!stands(&setup.app, "admin", "https://elsewhere.example.net").await);
    // Not connected, or switched off: the agent reads what the card says.
    for (address, enabled) in [("", false), (origin.as_str(), false)] {
        configure(&setup, address, enabled);
        let path = format!("/api/v3/sessions/{sid}/page-preview");
        let body = r#"{"variant":"option-a"}"#;
        let card = send(&setup, "app.example.test", "POST", &path, "", body).await;
        let card = text(card).await;
        let agent = agent_link(&setup, "admin", &sid, "option-a", None).await;
        assert_eq!(agent.unwrap_err(), card);
        assert!(
            card.starts_with("Page previews aren't set up yet."),
            "{card}"
        );
        assert!(!stands(&setup.app, "admin", &origin).await);
    }
}

/// One browser call of the run in the fixture's chat, answered by a stand-in tool worker.
/// Returns what the agent gets and what the worker was sent, if it was reached.
async fn browse(setup: &Setup, name: &str, args: Value) -> (Value, Option<Value>) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let _ = std::fs::remove_file(&setup.app.tool_socket);
    let listener = tokio::net::UnixListener::bind(&setup.app.tool_socket).unwrap();
    let worker = async {
        let (stream, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        let reply = json!({"id":request["id"],"status":"success","url":"/app"});
        let reply = crate::runtime_tests::test_rpc_reply(&request, reply);
        let stream = reader.get_mut();
        stream
            .write_all(format!("{reply}\n").as_bytes())
            .await
            .unwrap();
        request
    };
    let call = crate::tools::native::Call {
        sid: &setup.sid,
        run_id: "run",
        generation: "g",
        pending_id: "p",
    };
    let run = crate::browser::browse(&setup.app, call, name, &args, Default::default());
    tokio::pin!(run);
    tokio::select! {
        biased;
        // The answer that never needed the worker.
        result = &mut run => (result.unwrap(), None),
        request = worker => (run.await.unwrap(), Some(request)),
    }
}

#[tokio::test]
async fn only_the_browser_gets_an_agents_link() {
    let setup = setup().await;
    let preview = json!({"action":"preview","variant":"option-a"});
    let (result, sent) = browse(&setup, "browser_read", preview.clone()).await;
    let sent = sent.expect("the worker opens it");
    assert_eq!(result["status"], "success", "{result}");
    let trusted = &sent["trusted"];
    let link = trusted["preview"]["link"].as_str().unwrap();
    let pass = link
        .strip_prefix(&format!("https://{HOST}/open?pass="))
        .unwrap();
    // Neither in what the agent wrote nor in what it reads.
    assert!(!result.to_string().contains(pass) && !result.to_string().contains(HOST));
    assert_eq!(sent["arguments"], preview);
    // The browser carries no sign-in, saved key or other site.
    for key in ["cookie", "secrets", "site", "pages"] {
        assert!(trusted[key].is_null(), "{key}");
    }
    assert_eq!(trusted["sites"], json!({"allow":[],"block":[]}));
    let look = trusted["preview"]["look"].clone();
    // The next calls stay on the same look, without a link, and never carry a saved key.
    for (name, args) in [
        ("browser_read", json!({"action":"read"})),
        (
            "browser_input",
            json!({"action":"type","selector":"#a","vault":"site_password"}),
        ),
    ] {
        let (_, sent) = browse(&setup, name, args).await;
        let trusted = &sent.unwrap()["trusted"];
        assert_eq!(
            trusted["preview"],
            json!({"origin":format!("https://{HOST}"),"look":look})
        );
        assert!(trusted["secrets"].is_null());
    }
    // Asking for the sites changes nothing; another look is a new one.
    let (_, sent) = browse(&setup, "browser_read", json!({"action":"allowed_sites"})).await;
    assert!(sent.unwrap()["trusted"]["preview"].is_null());
    let (_, sent) = browse(&setup, "browser_read", preview.clone()).await;
    let sent = sent.unwrap();
    assert_ne!(sent["trusted"]["preview"]["look"], look);
    assert_ne!(sent["trusted"]["preview"]["link"], json!(link));
    // Going to a site leaves the preview, also inside a script.
    let site = json!({"action":"navigate","url":"https://example.com/"});
    let script = json!({"action":"script","steps":[{"action":"read"},site]});
    for leave in [script, site] {
        browse(&setup, "browser_read", preview.clone()).await;
        let (_, sent) = browse(&setup, "browser_read", leave).await;
        assert!(sent.unwrap()["trusted"]["preview"].is_null());
        let (_, sent) = browse(&setup, "browser_read", json!({"action":"read"})).await;
        assert!(sent.unwrap()["trusted"]["preview"].is_null());
    }
    // A wrong name is the agent's to correct.
    let wrong = json!({"action":"preview","variant":"option-c"});
    let (result, sent) = browse(&setup, "browser_read", wrong).await;
    assert!(sent.is_none());
    assert_eq!(result["error_kind"], "preview_not_found", "{result}");
    // Switched off, an open preview is left and none opens.
    browse(&setup, "browser_read", preview.clone()).await;
    configure(&setup, &format!("https://{HOST}"), false);
    let (_, sent) = browse(&setup, "browser_read", json!({"action":"read"})).await;
    assert!(sent.unwrap()["trusted"]["preview"].is_null());
    let (result, sent) = browse(&setup, "browser_read", preview).await;
    assert!(sent.is_none());
    assert_eq!(result["error_kind"], "preview_unavailable", "{result}");
}
