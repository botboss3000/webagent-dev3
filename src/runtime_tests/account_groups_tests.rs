//! Signing in, guests and the website chat with a client's group of accounts beside the app's own
//! (docs/accounts-sign-in.md), through the real routes. Nothing makes a second group outside tests.
use super::*;
use webagent_access_host_storage::{AccessPolicyStore, AccountsInit};
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_accounts_host::groups::AccountsId;
use webagent_accounts_host::place;

const CLIENT: &str = "client-agent";
/// What the made-up people type, different in each group.
const APP_WORDS: &str = concat!("words of ", "the app");
const CLIENT_WORDS: &str = concat!("words of ", "the client");
const SITE: &str = "https://shop.example.test";

/// An open app with an agent for visitors and members that uses a client's accounts.
async fn with_client() -> (TempDir, App, AccountsId) {
    let (root, app) = fixture().await;
    app.store.set_registration_policy("open").unwrap();
    let store = &app.store;
    let group = place::make_group(&store.root, &store.app_pool, &store.codec, "client")
        .await
        .unwrap();
    admin_agent(&app, CLIENT).await;
    let choice = json!({"visitor_access":true,"share_link":true});
    set_member_access(&app, CLIENT, choice).await;
    let view = app.store.for_agent(CLIENT).await.unwrap();
    sqlx::query("UPDATE agents SET accounts_id=?,revision=revision+1 WHERE id=?")
        .bind(group.as_str())
        .bind(CLIENT)
        .execute(&view.agent_pool)
        .await
        .unwrap();
    (root, app, group)
}

struct Answer {
    status: StatusCode,
    /// The value of the sign-in cookie it set.
    cookie: Option<String>,
    body: Value,
}

async fn call(app: &App, method: &str, uri: &str, cookie: &str, body: Value) -> Answer {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .header("host", "dev.test");
    if method == "POST" {
        request = request.header("origin", "https://dev.test");
    }
    if !cookie.is_empty() {
        request = request.header("cookie", format!("v3_session={cookie}"));
    }
    let request = request.body(Body::from(body.to_string())).unwrap();
    let response = router(app.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let cookie = response.headers().get("set-cookie").map(|value| {
        let (_, value) = value.to_str().unwrap().split_once('=').unwrap();
        value.split(';').next().unwrap().to_owned()
    });
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await;
    Answer {
        status,
        cookie,
        body: serde_json::from_slice(&bytes.unwrap()).unwrap_or(Value::Null),
    }
}
async fn post(app: &App, path: &str, cookie: &str, body: Value) -> Answer {
    call(app, "POST", &format!("/api/v3{path}"), cookie, body).await
}
async fn me(app: &App, cookie: &str) -> Answer {
    call(app, "GET", "/api/v3/auth/me", cookie, Value::Null).await
}
async fn people(app: &App, group: &AccountsId) -> usize {
    let group = GroupAccounts::open(&app.store, group.clone())
        .await
        .unwrap();
    group.repository().all_user_ids().await.unwrap().len()
}

#[tokio::test]
async fn equal_names_in_two_groups_are_two_people() {
    let (_root, app, group) = with_client().await;
    let sign_up = |password: &'static str, agent: Value| {
        let app = app.clone();
        let body = json!({"username":"ana","password":password,"agent":agent});
        async move { post(&app, "/auth/register", "", body).await }
    };
    let own = sign_up(APP_WORDS, Value::Null).await;
    let client = sign_up(CLIENT_WORDS, json!(CLIENT)).await;
    assert_eq!(
        (own.status, client.status),
        (StatusCode::OK, StatusCode::OK),
        "{}",
        client.body
    );
    let (own, client) = (own.cookie.unwrap(), client.cookie.unwrap());
    assert!(own.starts_with("app_accounts."));
    assert!(client.starts_with(&format!("{}.", group.as_str())));
    let (own_me, client_me) = (me(&app, &own).await.body, me(&app, &client).await.body);
    assert_ne!(own_me["user_id"], client_me["user_id"]);
    assert_eq!(client_me["home_agent"], CLIENT);
    assert!(own_me["home_agent"].is_null());

    // Each password works for its own group only.
    let sign_in = |password: &'static str, agent: Value| {
        let app = app.clone();
        let body = json!({"username":"ana","password":password,"agent":agent});
        async move { post(&app, "/auth/login", "", body).await }
    };
    assert_eq!(
        sign_in(CLIENT_WORDS, json!(CLIENT)).await.status,
        StatusCode::OK
    );
    assert_eq!(sign_in(APP_WORDS, Value::Null).await.status, StatusCode::OK);
    let wrong = sign_in(APP_WORDS, json!(CLIENT)).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    let named = json!({"username":"ana","password":CLIENT_WORDS,"accounts_id":group.as_str()});
    assert_eq!(
        post(&app, "/auth/login", "", named).await.status,
        StatusCode::BAD_REQUEST
    );

    // The same secret under the other group's name is no sign-in.
    let secret = client.split_once('.').unwrap().1;
    let moved = format!("app_accounts.{secret}");
    assert_eq!(me(&app, &moved).await.status, StatusCode::UNAUTHORIZED);

    // Each is somebody only where their accounts are used.
    let id = |me: &Value| me["user_id"].as_str().unwrap().to_owned();
    for (user, agent, expected) in [
        (id(&client_me), CLIENT, true),
        (id(&client_me), "shared_default", false),
        (id(&own_me), "shared_default", true),
        (id(&own_me), CLIENT, false),
    ] {
        let access = app.store.live_access(&user, agent).await.unwrap();
        assert_eq!(access.admitted(), expected, "{agent}");
    }
    for (cookie, agent, other) in [
        (&client, CLIENT, false),
        (&client, "shared_default", true),
        (&own, CLIENT, true),
    ] {
        let uri = format!("/api/v3/auth/me?agent={agent}");
        let asked = call(&app, "GET", &uri, cookie, Value::Null).await;
        assert_eq!(asked.body["other_accounts"], other, "{agent}");
    }

    // A sign-in in the other group ends the one the browser had, after it worked.
    let body = json!({"username":"ana","password":concat!("neither ", "of them"),"agent":CLIENT});
    assert_eq!(
        post(&app, "/auth/login", &own, body).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(me(&app, &own).await.status, StatusCode::OK);
    let body = json!({"username":"ana","password":CLIENT_WORDS,"agent":CLIENT});
    let changed = post(&app, "/auth/login", &own, body).await.cookie.unwrap();
    assert_eq!(me(&app, &own).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(me(&app, &changed).await.status, StatusCode::OK);
}

/// Somebody not signed in cannot tell a private agent from one that does not exist.
#[tokio::test]
async fn an_unknown_agent_is_answered_like_a_private_one() {
    let (_root, app, _group) = with_client().await;
    admin_agent(&app, "private-agent").await;
    let body = json!({"username":"ana","password":APP_WORDS});
    let signed_up = post(&app, "/auth/register", "", body).await;
    assert_eq!(signed_up.status, StatusCode::OK, "{}", signed_up.body);
    let mut answers = Vec::new();
    for agent in ["private-agent", "no-such-agent"] {
        let mut seen = Vec::new();
        for (path, name, words) in [
            ("/auth/login", "ana", APP_WORDS),
            ("/auth/login", "ana", CLIENT_WORDS),
            ("/auth/register", "ana", APP_WORDS),
            ("/auth/guest-login", "", ""),
        ] {
            let body = json!({"username":name,"password":words,"agent":agent});
            let answer = post(&app, path, "", body).await;
            let shown = if answer.status == StatusCode::OK {
                Value::Null
            } else {
                answer.body
            };
            seen.push((path, answer.status, answer.cookie.is_some(), shown));
        }
        answers.push(seen);
    }
    assert_eq!(answers[0][0].1, StatusCode::OK);
    assert_eq!(answers[0][1].1, StatusCode::UNAUTHORIZED);
    assert_eq!(answers[0][2].1, StatusCode::CONFLICT);
    assert_eq!(answers[0], answers[1]);
}

#[tokio::test]
async fn a_guest_is_made_in_the_group_of_the_agent_and_leaves_the_other_only_when_told() {
    let (_root, app, group) = with_client().await;
    let (own, before) = (
        people(&app, &AccountsId::app()).await,
        people(&app, &group).await,
    );
    let first = post(&app, "/auth/guest-login", "", json!({})).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    let first = first.cookie.unwrap();
    assert!(first.starts_with("app_accounts."));
    let asked = post(&app, "/auth/guest-login", &first, json!({"agent":CLIENT})).await;
    assert_eq!(asked.status, StatusCode::CONFLICT);
    assert_eq!(me(&app, &first).await.status, StatusCode::OK);
    let body = json!({"agent":CLIENT,"leave":true});
    let second = post(&app, "/auth/guest-login", &first, body).await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.body);
    let second = second.cookie.unwrap();
    assert!(second.starts_with(&format!("{}.", group.as_str())));
    assert_eq!(me(&app, &first).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(people(&app, &AccountsId::app()).await, own + 1);
    assert_eq!(people(&app, &group).await, before + 1);

    // Signing up there keeps the guest and its ID.
    let guest = me(&app, &second).await.body["user_id"].clone();
    let body = json!({"username":"ben","password":CLIENT_WORDS,"agent":CLIENT});
    let signed_up = post(&app, "/auth/register", &second, body).await;
    let signed_up = signed_up.cookie.unwrap();
    assert_eq!(me(&app, &signed_up).await.body["user_id"], guest);
    assert_eq!(people(&app, &group).await, before + 1);
}

#[tokio::test]
async fn a_website_keeps_one_guest_for_each_group() {
    let (_root, app, group) = with_client().await;
    let open = json!({"visitor_access":true,"share_link":true});
    set_member_access(&app, "shared_default", open).await;
    for agent in [CLIENT, "shared_default"] {
        let widget = json!({"revision":1,"config":{"enabled":true,"allowed_origins":[SITE]}});
        let view = app.store.for_agent(agent).await.unwrap();
        view.put(&format!("agent:{agent}:embed"), &widget)
            .await
            .unwrap();
    }
    let look = |agent: &'static str| {
        let app = app.clone();
        async move {
            let uri = format!("/api/v3/embed/{agent}/descriptor?origin={SITE}");
            let answer = call(&app, "GET", &uri, "", Value::Null).await;
            assert_eq!(answer.status, StatusCode::OK, "{agent} {}", answer.body);
            answer.body
        }
    };
    let (client, own) = (look(CLIENT).await, look("shared_default").await);
    assert_eq!(
        (&client["guests_only"], &own["guests_only"]),
        (&json!(true), &json!(false))
    );
    assert!(client["guest_scope"]
        .as_str()
        .is_some_and(|name| name.len() == 32));
    assert_ne!(client["guest_scope"], own["guest_scope"]);
    assert!(!client.to_string().contains(group.as_str()));

    let before = people(&app, &group).await;
    let visit = |agent: &'static str, path: &'static str, body: Value| {
        let app = app.clone();
        async move { post(&app, &format!("/embed/{agent}/{path}"), "", body).await }
    };
    let mut kept = Vec::new();
    for agent in [CLIENT, "shared_default"] {
        let guest = visit(agent, "guest", json!({"origin":SITE})).await;
        assert_eq!(guest.status, StatusCode::OK, "{agent} {}", guest.body);
        kept.push(guest.body["resume_token"].as_str().unwrap().to_owned());
    }
    assert_eq!(people(&app, &group).await, before + 1);
    // Back at the same agent it is the same guest; the other group's is nobody there.
    for (agent, token, expected) in [
        (CLIENT, &kept[0], StatusCode::OK),
        (CLIENT, &kept[1], StatusCode::UNAUTHORIZED),
        ("shared_default", &kept[0], StatusCode::UNAUTHORIZED),
    ] {
        let body = json!({"origin":SITE,"resume_token":token});
        let back = visit(agent, "resume", body).await;
        assert_eq!(back.status, expected, "{agent} {}", back.body);
    }
}

#[tokio::test]
async fn a_group_that_cannot_be_opened_is_an_error_and_never_the_apps_accounts() {
    let (_root, app, group) = with_client().await;
    let cookie = post(&app, "/auth/guest-login", "", json!({"agent":CLIENT})).await;
    let cookie = cookie.cookie.unwrap();
    sqlx::query("UPDATE account_groups SET file_id='another' WHERE accounts_id=?")
        .bind(group.as_str())
        .execute(&app.store.app_pool)
        .await
        .unwrap();
    let own = people(&app, &AccountsId::app()).await;
    let body = json!({"username":"cleo","password":CLIENT_WORDS,"agent":CLIENT});
    for path in ["/auth/register", "/auth/login", "/auth/guest-login"] {
        let answer = post(&app, path, "", body.clone()).await;
        assert!(answer.status.is_server_error(), "{path} {}", answer.status);
        assert!(answer.cookie.is_none());
    }
    assert_ne!(me(&app, &cookie).await.status, StatusCode::OK);
    assert_eq!(people(&app, &AccountsId::app()).await, own);
    // Its people go on as guests of the app once they say so.
    let asked = post(&app, "/auth/guest-login", &cookie, json!({})).await;
    assert_eq!(asked.status, StatusCode::CONFLICT);
    let left = post(&app, "/auth/guest-login", &cookie, json!({"leave":true})).await;
    assert_eq!(left.status, StatusCode::OK, "{}", left.body);
    // Everybody else goes on.
    assert_eq!(
        post(&app, "/auth/guest-login", "", json!({})).await.status,
        StatusCode::OK
    );
}
