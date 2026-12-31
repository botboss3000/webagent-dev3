//! The consent page: what it shows to whom, and what Allow gives.
use crate::consent::Query;
use crate::routes::Door;
use crate::store::digest;
use crate::tests::{Fixture, AGENT, RESOURCE, T0, VERIFIER};
use axum::http::StatusCode;
use axum::response::Response;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde_json::{json, Value};
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore, CapabilityStore};
use webagent_accounts::LoginAttempts;
use webagent_notifications_host_storage::UserNotices as _;
use webagent_outside_agents::{Standing, Way};
use webagent_storage_host::agent_short_names;

const ORIGIN: &str = "https://app.example";
pub(crate) const BACK: &str = "http://127.0.0.1:5000/back";
const SIGN_IN: &str = "auth:this-sign-in";

pub(crate) struct Desk {
    pub fixture: Fixture,
    attempts: LoginAttempts,
    pub client_id: String,
}

pub(crate) async fn read(response: Response) -> (StatusCode, Value) {
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

impl Desk {
    pub async fn new() -> Self {
        let mut desk = Self {
            fixture: Fixture::new().await,
            attempts: LoginAttempts::default(),
            client_id: String::new(),
        };
        let sent = json!({"client_name":"Tool","redirect_uris":[BACK]}).to_string();
        let answer = desk.at(T0).register(sent.as_bytes()).await.unwrap();
        desk.client_id = read(answer).await.1["client_id"].as_str().unwrap().into();
        desk
    }

    pub fn at(&self, now: i64) -> Door<'_> {
        Door {
            store: &self.fixture.store,
            attempts: &self.attempts,
            origin: Some(ORIGIN.into()),
            now: u64::try_from(now).unwrap(),
        }
    }

    /// The query an app sends, with some of its fields changed.
    pub fn query(&self, change: &[(&str, &str)]) -> String {
        let challenge = URL_SAFE_NO_PAD.encode(digest(VERIFIER));
        let mut fields = vec![
            ("response_type", "code"),
            ("client_id", self.client_id.as_str()),
            ("redirect_uri", BACK),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("resource", RESOURCE),
            ("state", "their state"),
        ];
        for &(name, value) in change {
            fields.retain(|(known, _)| *known != name);
            fields.push((name, value));
        }
        url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish()
    }

    async fn preview(&self, person: Option<&str>, change: &[(&str, &str)]) -> (StatusCode, Value) {
        let query = self.query(change);
        let sent = Query {
            query,
            agent: None,
            way: None,
        };
        read(self.at(T0).preview(&sent, person, None).await.unwrap()).await
    }

    /// The sealed request a signed-in `person` is shown.
    pub async fn shown(&self, person: &str) -> String {
        let (status, body) = self.preview(Some(person), &[]).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["request"].as_str().unwrap().to_owned()
    }

    pub async fn allow(&self, request: &str, person: &str, now: i64) -> (StatusCode, Value) {
        let answer = self.at(now).approve(request, person, SIGN_IN).await;
        read(answer.unwrap()).await
    }

    pub fn user(&self) -> &str {
        &self.fixture.user
    }
}

#[tokio::test]
async fn a_signed_in_person_connects_an_app() {
    let desk = Desk::new().await;
    let (_, shown) = desk.preview(Some(desk.user()), &[]).await;
    assert_eq!(shown["state"], "ready");
    assert_eq!(shown["account"]["username"], "person");
    assert_eq!(shown["agent"]["short_name"], "helper");
    assert_eq!(shown["administrator"], false);
    assert_eq!(shown["ends_at"], T0 + 30 * 24 * 60 * 60);
    assert_eq!(
        shown["client"],
        json!({"name":"Tool","host":"127.0.0.1","return_host":"127.0.0.1",
            "loopback":true,"checked":false})
    );
    // Looking connects nothing and tells nobody.
    let notices = desk.fixture.store.for_user(desk.user()).await.unwrap();
    assert!(!notices
        .notices()
        .await
        .unwrap()
        .to_string()
        .contains("outside agent"));

    let request = shown["request"].as_str().unwrap();
    let (status, body) = desk.allow(request, desk.user(), T0 + 5).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let back = url::Url::parse(body["redirect"].as_str().unwrap()).unwrap();
    assert!(back.as_str().starts_with(BACK));
    let given: std::collections::HashMap<_, _> = back.query_pairs().into_owned().collect();
    assert_eq!(given["state"], "their state");
    assert_eq!(given["iss"], ORIGIN);

    let form = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs([
            ("grant_type", "authorization_code"),
            ("code", given["code"].as_str()),
            ("client_id", desk.client_id.as_str()),
            ("redirect_uri", BACK),
            ("code_verifier", VERIFIER),
            ("resource", RESOURCE),
        ])
        .finish();
    let answer = desk.at(T0 + 6).token(form.as_bytes()).await.unwrap();
    let (status, tokens) = read(answer).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    let token = tokens["access_token"].as_str().unwrap();
    let standing = crate::check(&desk.fixture.store, token, RESOURCE, T0 + 7)
        .await
        .unwrap();
    let Some(Standing::Open(connection)) = standing else {
        panic!("not open: {standing:?}");
    };
    assert_eq!(connection.user_id, desk.user());
    assert_eq!(connection.client.name, "Tool");
    // The person reads about it, once.
    let text = notices.notices().await.unwrap().to_string();
    assert_eq!(text.matches("An outside agent was connected").count(), 1);
}

#[tokio::test]
async fn a_signed_out_browser_learns_nothing_about_the_agent() {
    let desk = Desk::new().await;
    let (status, known) = desk.preview(None, &[]).await;
    assert_eq!(
        (status, &known["state"]),
        (StatusCode::OK, &json!("sign_in"))
    );
    for field in ["agent", "account", "level", "request"] {
        assert!(known[field].is_null(), "{field}");
    }
    let other = [("resource", "https://app.example/a/nobody/mcp")];
    assert_eq!(desk.preview(None, &other).await, (status, known));

    // Signed in: an unknown agent and one whose level has this way off read the same.
    let unknown = desk.preview(Some(desk.user()), &other).await;
    let closed = [("resource", "https://app.example/a/helper/a2a")];
    assert_eq!(unknown.0, StatusCode::FORBIDDEN);
    assert_eq!(desk.preview(Some(desk.user()), &closed).await, unknown);

    desk.fixture.app_switch(false, 20);
    assert_eq!(desk.preview(None, &[]).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_unchecked_address_is_never_offered_as_a_way_back() {
    let desk = Desk::new().await;
    for change in [
        ("client_id", "dcr.x"),
        ("client_id", ""),
        ("redirect_uri", "https://evil.example/back"),
        ("redirect_uri", ""),
        ("resource", "https://evil.example/a/helper/mcp"),
    ] {
        let (status, body) = desk.preview(Some(desk.user()), &[change]).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{change:?}");
        assert!(body["deny_url"].is_null() && body["error"].is_string());
    }
    // The app's own mistakes go back to its own, checked address.
    let (status, body) = desk
        .preview(Some(desk.user()), &[("code_challenge", "")])
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let back = body["deny_url"].as_str().unwrap();
    assert!(back.starts_with(BACK) && back.contains("error=invalid_request"));
}

#[tokio::test]
async fn allow_counts_only_for_what_this_person_was_just_shown() {
    let desk = Desk::new().await;
    let user = desk.user();
    let request = desk.shown(user).await;
    for wrong in ["", "x", &request[1..]] {
        assert_eq!(desk.allow(wrong, user, T0).await.0, StatusCode::GONE);
    }
    let late = desk.allow(&request, user, T0 + 600).await;
    assert_eq!(late.0, StatusCode::GONE);
    let other = desk.allow(&request, "admin", T0).await;
    assert_eq!(other.0, StatusCode::CONFLICT);
    // A changed password makes the page ask again.
    desk.fixture
        .change_account(|account| account["generation"] = json!("another"))
        .await;
    let changed = desk.allow(&request, user, T0).await;
    assert_eq!(changed.0, StatusCode::CONFLICT);
    let codes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM outside_tokens")
        .fetch_one(&desk.fixture.store.app_pool)
        .await
        .unwrap();
    assert_eq!(codes, 0);
}

/// A desk whose agent an administrator may connect to.
async fn administrators_desk() -> Desk {
    let desk = Desk::new().await;
    let store = &desk.fixture.store;
    let live = store.live_access("admin", AGENT).await.unwrap();
    let levels = store.capability_levels(AGENT).await.unwrap();
    let mut level = levels.levels[&live.capability_level.id].clone();
    level.outside_access.mcp_agent = true;
    store
        .save_capability_level(AGENT, level, levels.revision)
        .await
        .unwrap();
    desk
}

/// Somebody who just signed in is not asked for the password again; an older sign-in is.
#[tokio::test]
async fn an_administrator_who_just_signed_in_only_presses_allow() {
    let desk = administrators_desk().await;
    let store = &desk.fixture.store;
    let signed_in = |at: i64| async move {
        let record = json!({"user_id": "admin", "authenticated_at": at});
        sqlx::query("INSERT OR REPLACE INTO docs(key,value) VALUES(?,?)")
            .bind(SIGN_IN)
            .bind(store.seal_account(&record).unwrap())
            .execute(&store.accounts_pool)
            .await
            .unwrap();
    };
    let request = desk.shown("admin").await;
    signed_in(T0 - 600).await;
    let (status, body) = desk.allow(&request, "admin", T0).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["reauth"], true);
    signed_in(T0 - 30).await;
    let (status, body) = desk.allow(&request, "admin", T0).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn an_administrator_confirms_it_is_them_first() {
    let desk = administrators_desk().await;
    let store = &desk.fixture.store;
    let (_, shown) = desk.preview(Some("admin"), &[]).await;
    assert_eq!(shown["administrator"], true, "{shown}");
    let request = shown["request"].as_str().unwrap();
    let (status, body) = desk.allow(request, "admin", T0).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["reauth"], true);

    // What `POST /auth/reauth` stores: a proof of one sign-in for ten minutes.
    let confirm = |sign_in: &'static str| async move {
        sqlx::query(
            "INSERT INTO account_tokens(token_hash,user_id,purpose,to_lookup,created_at,\
             expires_at,value) VALUES(?,'admin','reauth',?,?,?,x'')",
        )
        .bind(digest(&format!("proof {sign_in}")))
        .bind(digest(sign_in))
        .bind(T0)
        .bind(T0 + 600)
        .execute(&store.accounts_pool)
        .await
        .unwrap();
    };
    confirm("auth:another-sign-in").await;
    let other = desk.allow(request, "admin", T0).await;
    assert_eq!(other.0, StatusCode::FORBIDDEN);
    confirm(SIGN_IN).await;
    let (status, body) = desk.allow(request, "admin", T0).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

const COMMON: (&str, &str) = ("resource", "https://app.example/mcp");

impl Desk {
    async fn choose(
        &self,
        person: Option<&str>,
        agent: Option<&str>,
        way: Option<Way>,
    ) -> (StatusCode, Value) {
        let sent = Query {
            query: self.query(&[COMMON]),
            agent: agent.map(str::to_owned),
            way,
        };
        read(self.at(T0).preview(&sent, person, None).await.unwrap()).await
    }

    async fn found(&self, text: &str, person: Option<&str>) -> Vec<String> {
        let agents = self.at(T0).find(text, person).await.unwrap();
        let name = |agent: &Value| agent["short_name"].as_str().unwrap().to_owned();
        agents.iter().map(name).collect()
    }
}

#[tokio::test]
async fn the_common_address_lets_the_person_choose_the_agent_and_the_way() {
    let desk = Desk::new().await;
    let (_, shown) = desk.choose(None, None, None).await;
    assert_eq!(shown["state"], "choose");
    assert!(shown["request"].is_null() && shown["account"].is_null());
    let (_, shown) = desk.choose(Some(desk.user()), None, None).await;
    assert_eq!(shown["account"]["username"], "person");
    assert_eq!(
        desk.choose(Some(desk.user()), Some("nobody"), None).await.0,
        StatusCode::FORBIDDEN
    );
    // An agent's own address takes no other choice.
    let own = Query {
        query: desk.query(&[]),
        agent: Some("nobody".into()),
        way: None,
    };
    let answer = desk.at(T0).preview(&own, Some(desk.user()), None).await;
    assert_eq!(
        read(answer.unwrap()).await.1["agent"]["short_name"],
        "helper"
    );

    let (_, shown) = desk.choose(Some(desk.user()), Some("helper"), None).await;
    assert_eq!(shown["ways"], json!(["mcp_agent"]));
    let tools = Some(Way::McpTools);
    let (_, closed) = desk.choose(Some(desk.user()), Some("helper"), tools).await;
    assert_eq!(closed["way"], "mcp_agent", "a closed way is not given");
    let store = &desk.fixture.store;
    let levels = store.capability_levels(AGENT).await.unwrap();
    let mut level = levels.levels["member"].clone();
    level.outside_access.mcp_tools = true;
    let saved = store.save_capability_level(AGENT, level, levels.revision);
    saved.await.unwrap();
    let (_, shown) = desk.choose(Some(desk.user()), Some("helper"), None).await;
    assert_eq!(shown["way"], "mcp_agent");
    assert_eq!(shown["ways"], json!(["mcp_agent", "mcp_tools"]));
    let (_, shown) = desk.choose(Some(desk.user()), Some("helper"), tools).await;
    assert_eq!(shown["way"], "mcp_tools");
    let request = shown["request"].as_str().unwrap();
    let (status, body) = desk.allow(request, desk.user(), T0 + 1).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn a_search_finds_only_what_the_seeker_may_connect_to() {
    let desk = Desk::new().await;
    let store = &desk.fixture.store;
    let called: String = sqlx::query_scalar("SELECT name FROM agents WHERE id=?")
        .bind(AGENT)
        .fetch_one(&store.agent_pool)
        .await
        .unwrap();
    webagent_storage_host::agent_start::remember_name(&store.app_pool, AGENT, &called)
        .await
        .unwrap();
    // A member finds their own agent without the owner's switch; a stranger does not.
    assert_eq!(desk.found("", Some(desk.user())).await, ["helper"]);
    assert_eq!(desk.found("HELP", Some(desk.user())).await, ["helper"]);
    assert!(desk.found("helper", None).await.is_empty());
    agent_short_names::set_findable(&store.app_pool, AGENT, true)
        .await
        .unwrap();
    // Found by name only while visitors may use it this way.
    assert!(desk.found("helper", None).await.is_empty());
    let mut policy = store.read_access_policy().unwrap();
    policy["registration"] = json!("open");
    store.write_access_policy(&policy).unwrap();
    let levels = store.capability_levels(AGENT).await.unwrap();
    let mut level = levels.levels["visitor"].clone();
    level.outside_access.mcp_agent = true;
    let saved = store.save_capability_level(AGENT, level, levels.revision);
    saved.await.unwrap();
    assert_eq!(desk.found("help", None).await, ["helper"]);
    for short in ["", "h", " "] {
        assert!(desk.found(short, None).await.is_empty(), "{short:?}");
    }
    // Registered closes the search and the shared link to visitors, and to nobody else.
    for open in [false, true] {
        let choice = json!({"visitor_access":open,"share_link":true});
        crate::visitor_tests::who_can_use(&desk, choice).await;
        assert_eq!(desk.found("helper", None).await.is_empty(), !open);
        let door = desk.at(T0);
        assert_eq!(door.guests(AGENT).await.unwrap().is_some(), open);
        assert_eq!(desk.found("helper", Some(desk.user())).await, ["helper"]);
    }
    desk.fixture.member_switch(false).await;
    assert!(desk.found("helper", Some(desk.user())).await.is_empty());
}
