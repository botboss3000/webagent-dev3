//! An administrator suspends and restores somebody in a client's accounts, through the real routes
//! (docs/account-databases.md, "Suspending somebody in a client's accounts").
use super::account_groups_tests::{me, post, with_client, CLIENT, SITE};
use super::own_accounts_tests::person;
use super::*;
use crate::plus_tier_moved_tests::{call, sign_in_as};
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore};
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_chat_host_storage::SharedChatStore;

const WORDS: &str = concat!("words of ", "the client");
const PEOPLE: &str = "/api/v3/admin/access/client-accounts";

/// Signs up with the client's agent: the ID and the sign-in.
async fn client_person(app: &App, name: &str) -> (String, String) {
    let body = json!({"username":name,"password":WORDS,"agent":CLIENT});
    let made = post(app, "/auth/register", "", body).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    let cookie = made.cookie.unwrap();
    let id = me(app, &cookie).await.body["user_id"].clone();
    (id.as_str().unwrap().to_owned(), cookie)
}
async fn sign_in(app: &App, name: &str) -> Option<String> {
    let body = json!({"username":name,"password":WORDS,"agent":CLIENT});
    post(app, "/auth/login", "", body).await.cookie
}
async fn find(app: &App, admin: &str, query: &str) -> (StatusCode, Value) {
    call(app, "GET", &format!("{PEOPLE}?{query}"), admin, Value::Null).await
}
async fn seen(app: &App, admin: &str, user: &str) -> Value {
    let (status, body) = find(app, admin, &format!("user_id={user}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["people"][0].clone()
}
/// What the button sends, with the revision the page was shown.
async fn suspend(app: &App, token: &str, person: &Value, suspended: bool) -> (StatusCode, Value) {
    let path = format!("{PEOPLE}/{}", person["user_id"].as_str().unwrap());
    let body = json!({"expected_revision":person["access_revision"],"suspended":suspended});
    call(app, "PUT", &path, token, body).await
}

#[tokio::test]
async fn suspending_ends_sign_ins_open_pages_and_work_and_restoring_lets_them_in_again() {
    let (_root, app, group) = with_client().await;
    let admin = sign_in_as(&app, "admin").await;
    let (ana, first) = client_person(&app, "ana").await;
    let second = sign_in(&app, "ana").await.unwrap();
    let (_, other) = client_person(&app, "ben").await;
    // A second agent with the same accounts.
    const SECOND: &str = "second-agent";
    admin_agent(&app, SECOND).await;
    let open = json!({"visitor_access":true,"share_link":true});
    set_member_access(&app, SECOND, open).await;
    let second_agent = app.store.for_agent(SECOND).await.unwrap();
    sqlx::query("UPDATE agents SET accounts_id=?,revision=revision+1 WHERE id=?")
        .bind(group.as_str())
        .bind(SECOND)
        .execute(&second_agent.agent_pool)
        .await
        .unwrap();
    let admitted = |agent: &'static str| {
        let (app, ana) = (app.clone(), ana.clone());
        async move { app.store.live_access(&ana, agent).await.unwrap().admitted() }
    };
    assert!(admitted(CLIENT).await && admitted(SECOND).await);

    // A chat with its page open, and a message that waits for its answer.
    let view = app.store.for_user(&ana).await.unwrap();
    let chat = json!({"id":"anas","agent_id":CLIENT,"title":"Chat","status":"active",
        "metadata_revision":1,"created_at":1});
    view.put("session:anas", &chat).await.unwrap();
    app.store
        .register_shared_session(&ana, "anas", CLIENT)
        .await
        .unwrap();
    let mut caller = app.clone();
    caller.store = view;
    let carrier = queued(&app, &conversation(&app).await).await;
    let mut run = app.run(&carrier).await.unwrap();
    let id = uuid();
    for (field, value) in [
        ("id", json!(id)),
        ("session_id", json!("anas")),
        ("agent_id", json!(CLIENT)),
    ] {
        run[field] = value;
    }
    run.as_object_mut().unwrap().remove("run_revision");
    caller.save(&mut run).await.unwrap();
    let request = Request::builder()
        .uri("/api/v3/sessions/anas/events")
        .header("cookie", format!("v3_session={first}"))
        .body(Body::empty())
        .unwrap();
    let response = router(app.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut page = response.into_body().into_data_stream();
    let live = tokio::time::timeout(Duration::from_secs(30), page.next()).await;
    assert!(live.unwrap().is_some(), "the page is live");

    let before = seen(&app, &admin, &ana).await;
    assert_eq!(
        (&before["username"], &before["status"]),
        (&json!("ana"), &json!("active"))
    );
    let (status, body) = suspend(&app, &admin, &before, true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["person"]["status"], "suspended");

    for cookie in [&first, &second] {
        assert_eq!(me(&app, cookie).await.status, StatusCode::UNAUTHORIZED);
    }
    assert!(sign_in(&app, "ana").await.is_none());
    assert!(!admitted(CLIENT).await && !admitted(SECOND).await);
    let ends = async { while page.next().await.is_some() {} };
    tokio::time::timeout(Duration::from_secs(30), ends)
        .await
        .expect("the open page ends");
    assert_eq!(caller.run(&id).await.unwrap()["status"], "stopped");
    // Nobody else in the group notices.
    assert_eq!(me(&app, &other).await.status, StatusCode::OK);

    // Restored: signing in works again, the old sign-ins stay ended, and nothing else changed.
    let (status, body) = suspend(&app, &admin, &seen(&app, &admin, &ana).await, false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(admitted(CLIENT).await && admitted(SECOND).await);
    for cookie in [&first, &second] {
        assert_eq!(me(&app, cookie).await.status, StatusCode::UNAUTHORIZED);
    }
    assert!(sign_in(&app, "ana").await.is_some());
    assert_eq!(seen(&app, &admin, &ana).await["role"], before["role"]);

    // Both are in the history of the client's own file.
    let name = group.as_str();
    let file = app
        .store
        .root
        .join(format!("user_accounts/{name}/{name}.db"));
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(file)
        .read_only(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    let changes: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM events WHERE kind='account_access_changed'")
            .fetch_one(&pool)
            .await
            .unwrap();
    // Letting Ana and Ben in when they signed up, and these two.
    assert_eq!(changes, 4);
    // The administrators' history has both too, with IDs only.
    let path = "/api/v3/admin/access/audit";
    let (_, history) = call(&app, "GET", path, &admin, Value::Null).await;
    let listed = history["events"].as_array().unwrap().iter();
    let noted: Vec<&Value> = listed
        .filter(|entry| entry["kind"] == "client_person_changed")
        .map(|entry| &entry["detail"])
        .collect();
    let entry = |status: &str| json!({"user_id":ana,"accounts_id":group.as_str(),"status":status,"by":"admin"});
    assert_eq!(noted, [&entry("active"), &entry("suspended")]);
}

#[tokio::test]
async fn a_suspended_guest_is_out_at_once() {
    let (_root, app, _group) = with_client().await;
    let admin = sign_in_as(&app, "admin").await;
    let guest = post(&app, "/auth/guest-login", "", json!({"agent":CLIENT})).await;
    let cookie = guest.cookie.unwrap();
    let id = me(&app, &cookie).await.body["user_id"].clone();
    let shown = seen(&app, &admin, id.as_str().unwrap()).await;
    assert_eq!(shown["role"], "guest");
    let (status, body) = suspend(&app, &admin, &shown, true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(me(&app, &cookie).await.status, StatusCode::UNAUTHORIZED);
}

/// The website chat's sign-in and what brings its guest back stay ended, also after restoring.
#[tokio::test]
async fn a_suspended_guest_of_the_website_chat_does_not_come_back() {
    let (_root, app, _group) = with_client().await;
    let admin = sign_in_as(&app, "admin").await;
    let widget = json!({"revision":1,"config":{"enabled":true,"allowed_origins":[SITE]}});
    let view = app.store.for_agent(CLIENT).await.unwrap();
    view.put(&format!("agent:{CLIENT}:embed"), &widget)
        .await
        .unwrap();
    let path = format!("/embed/{CLIENT}/guest");
    let guest = post(&app, &path, "", json!({"origin":SITE})).await;
    assert_eq!(guest.status, StatusCode::OK, "{}", guest.body);
    let id = guest.body["user"]["user_id"].as_str().unwrap();
    let chats = || {
        let token = guest.body["token"].as_str().unwrap();
        let request = Request::builder()
            .uri("/api/v3/sessions")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        let answer = router(app.clone()).oneshot(request);
        async move { answer.await.unwrap().status() }
    };
    let back = || {
        let body = json!({"origin":SITE,"resume_token":guest.body["resume_token"]});
        let app = app.clone();
        async move { post(&app, &format!("/embed/{CLIENT}/resume"), "", body).await }
    };
    assert_eq!(chats().await, StatusCode::OK);
    for suspended in [true, false] {
        let shown = seen(&app, &admin, id).await;
        let (status, body) = suspend(&app, &admin, &shown, suspended).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(!chats().await.is_success(), "suspended: {suspended}");
        assert!(!back().await.status.is_success(), "suspended: {suspended}");
    }
}

/// "Nobody has this ID" is never said of a group that could not be looked into.
#[tokio::test]
async fn a_group_that_cannot_be_opened_is_an_error() {
    let (_root, app, group) = with_client().await;
    let admin = sign_in_as(&app, "admin").await;
    let (ana, _) = client_person(&app, "ana").await;
    let shown = seen(&app, &admin, &ana).await;
    sqlx::query("UPDATE account_groups SET file_id='another' WHERE accounts_id=?")
        .bind(group.as_str())
        .execute(&app.store.app_pool)
        .await
        .unwrap();
    for query in [format!("agent={CLIENT}"), format!("user_id={ana}")] {
        let (status, body) = find(&app, &admin, &query).await;
        assert!(status.is_server_error(), "{query} {status} {body}");
    }
    let (status, body) = suspend(&app, &admin, &shown, true).await;
    assert!(status.is_server_error(), "{status} {body}");
}

#[tokio::test]
async fn only_what_the_page_offers_is_changed() {
    let (_root, app, group) = with_client().await;
    let admin = sign_in_as(&app, "admin").await;
    let (ana, _) = client_person(&app, "ana").await;
    let shown = seen(&app, &admin, &ana).await;
    // Already active; and a page that is out of date.
    assert_eq!(
        suspend(&app, &admin, &shown, false).await.0,
        StatusCode::CONFLICT
    );
    let mut old = shown.clone();
    old["access_revision"] = json!(7);
    assert_eq!(
        suspend(&app, &admin, &old, true).await.0,
        StatusCode::CONFLICT
    );
    // Somebody waiting for approval is neither suspended nor let in by this.
    let accounts = GroupAccounts::open(&app.store, group).await.unwrap();
    let repository = accounts.repository();
    let waiting = repository
        .create_user_account(
            "wanda",
            "fixture-long-password-hash",
            access::initial_user_access(),
        )
        .await
        .unwrap();
    let wanda = seen(&app, &admin, waiting["user_id"].as_str().unwrap()).await;
    assert_eq!(wanda["status"], "pending");
    for suspended in [true, false] {
        let (status, _) = suspend(&app, &admin, &wanda, suspended).await;
        assert_eq!(status, StatusCode::CONFLICT);
    }
    // The app's own people are changed in the lists of the page, never here; nor nobody.
    let paul = person(&app, "paul").await;
    for user in [paul.as_str(), "admin", "no-such-person"] {
        let asked = json!({"user_id":user,"access_revision":2});
        for suspended in [true, false] {
            let (status, _) = suspend(&app, &admin, &asked, suspended).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{user}");
        }
        let (status, _) = find(&app, &admin, &format!("user_id={user}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{user}");
    }
    assert!(app
        .store
        .live_access(&paul, "shared_default")
        .await
        .unwrap()
        .admitted());
}

#[tokio::test]
async fn an_administrator_finds_people_by_agent_and_name_and_nobody_else_may() {
    let (_root, app, _group) = with_client().await;
    let admin = sign_in_as(&app, "admin").await;
    let (_, ana) = client_person(&app, "ana").await;
    client_person(&app, "anton").await;
    client_person(&app, "ben").await;
    let names = |body: &Value| {
        let people = body["people"].as_array().unwrap().iter();
        people
            .map(|one| one["username"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let (_, body) = find(&app, &admin, &format!("agent={CLIENT}&search=an")).await;
    assert_eq!(names(&body), ["ana", "anton"]);
    assert_eq!(body["more"], false);
    // The signs a search could give a meaning of their own are letters like any other.
    let (_, body) = find(&app, &admin, &format!("agent={CLIENT}&search=%25")).await;
    assert!(names(&body).is_empty());
    let (_, body) = find(&app, &admin, &format!("agent={CLIENT}")).await;
    assert_eq!(names(&body).len(), 3);
    assert_eq!(find(&app, &admin, "").await.1, json!({"groups":1}));
    for (query, expected) in [
        ("agent=shared_default", StatusCode::NOT_FOUND),
        ("agent=no-such-agent", StatusCode::NOT_FOUND),
        ("agent=client-agent&user_id=x", StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(find(&app, &admin, query).await.0, expected, "{query}");
    }

    let pia = sign_in_as(&app, &person(&app, "pia").await).await;
    for token in [&ana, &pia] {
        let (status, _) = find(&app, token, &format!("agent={CLIENT}")).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
}
