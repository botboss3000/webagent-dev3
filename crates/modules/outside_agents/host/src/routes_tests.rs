//! The public addresses as an outside agent's app uses them.
use crate::routes::Door;
use crate::tests::{Fixture, RESOURCE, T0, VERIFIER};
use crate::{client, issue_code, Unknown};
use axum::http::{header, StatusCode};
use axum::response::Response;
use serde_json::{json, Value};
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts::LoginAttempts;
use webagent_outside_agents::Approved;

const ORIGIN: &str = "https://app.example";
const BACK: &str = "http://127.0.0.1:5000/back";

struct Site {
    fixture: Fixture,
    attempts: LoginAttempts,
}

impl Site {
    async fn new() -> Self {
        Self {
            fixture: Fixture::new().await,
            attempts: LoginAttempts::default(),
        }
    }

    fn door(&self) -> Door<'_> {
        Door {
            store: &self.fixture.store,
            attempts: &self.attempts,
            origin: Some(ORIGIN.into()),
            now: u64::try_from(T0).unwrap(),
        }
    }

    async fn register(&self) -> Value {
        let sent = json!({"client_name":"Tool","redirect_uris":[BACK],"scope":"agent"});
        let answer = self.door().register(sent.to_string().as_bytes()).await;
        let (status, body) = read(answer.unwrap()).await;
        assert_eq!(status, StatusCode::CREATED);
        body
    }

    async fn token(&self, fields: &[(&str, &str)]) -> (StatusCode, Value) {
        read(self.door().token(&form(fields)).await.unwrap()).await
    }

    async fn known(&self, client_id: &str) -> Result<webagent_outside_agents::Client, Unknown> {
        let now = self.door().now;
        client(
            &self.fixture.store,
            &self.attempts,
            60,
            ORIGIN,
            client_id,
            now,
        )
        .await
    }
}

fn form(fields: &[(&str, &str)]) -> Vec<u8> {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(fields)
        .finish()
        .into_bytes()
}

async fn read(response: Response) -> (StatusCode, Value) {
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test]
async fn nothing_opens_while_the_switch_is_off_or_there_is_no_public_address() {
    let site = Site::new().await;
    let path = "agent/helper/mcp".to_owned();
    for switched_off in [false, true] {
        site.fixture.app_switch(!switched_off, 20);
        let door = Door {
            origin: switched_off.then(|| ORIGIN.into()),
            ..site.door()
        };
        let registration = json!({"redirect_uris":[BACK]}).to_string();
        for answer in [
            door.resource_document(&path),
            door.server_document(),
            door.register(registration.as_bytes()).await,
        ] {
            assert_eq!(read(answer.unwrap()).await.0, StatusCode::NOT_FOUND);
        }
        let sent = form(&[("grant_type", "refresh_token"), ("refresh_token", "x")]);
        let answer = door.token(&sent).await.unwrap();
        assert!(answer.headers().contains_key(header::RETRY_AFTER));
        let (status, body) = read(answer).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["error"], "temporarily_unavailable");
        // Giving up works all the same.
        let given_up = door.revoke(&form(&[("token", "x")])).await.unwrap();
        assert_eq!(given_up.status(), StatusCode::OK);
    }
}

#[tokio::test]
async fn the_documents_lead_to_the_sign_in_and_name_no_agent() {
    let site = Site::new().await;
    let door = site.door();
    let (status, body) = read(door.server_document().unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["issuer"], ORIGIN);
    assert_eq!(body["token_endpoint"], "https://app.example/oauth/token");
    assert_eq!(body["code_challenge_methods_supported"], json!(["S256"]));
    assert_eq!(body["client_id_metadata_document_supported"], true);

    for (path, resource) in [
        ("agent/helper/mcp".to_owned(), RESOURCE.to_owned()),
        ("mcp".into(), "https://app.example/mcp".into()),
        // An agent that does not exist is answered like one that does.
        (
            "agent/no-such-agent/a2a".into(),
            "https://app.example/agent/no-such-agent/a2a".into(),
        ),
    ] {
        let (status, body) = read(door.resource_document(&path).unwrap()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body,
            json!({"resource":resource,"authorization_servers":[ORIGIN],
                "scopes_supported":["agent"],"bearer_methods_supported":["header"]})
        );
    }
    for path in [
        "agent/x",
        "agent/x/other",
        "api/v3/sessions",
        "agent/x/mcp-tools",
    ] {
        let answer = door.resource_document(path).unwrap();
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn an_app_registers_connects_renews_and_leaves() {
    let site = Site::new().await;
    let registered = site.register().await;
    let id = registered["client_id"].as_str().unwrap();
    assert_eq!(registered["token_endpoint_auth_method"], "none");
    let app = site.known(id).await.unwrap();
    let facts = app.facts("http://127.0.0.1:6001/back").unwrap();
    assert_eq!((facts.name.as_str(), facts.checked), ("Tool", false));

    // The person allows it.
    let approved = Approved {
        client: app.facts(BACK).unwrap(),
        redirect_uri: BACK.into(),
        ..site.fixture.approved().await
    };
    let code = issue_code(&site.fixture.store, &approved, T0)
        .await
        .unwrap();
    let collect = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("client_id", id),
        ("redirect_uri", BACK),
        ("code_verifier", VERIFIER),
        ("resource", RESOURCE),
    ];
    let mut other_way = collect;
    other_way[5].1 = "https://app.example/agent/helper/a2a";
    let (status, body) = site.token(&other_way).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "invalid_target");

    let (status, body) = site.token(&collect).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["token_type"], "Bearer");
    assert_eq!(body["expires_in"], 3600);
    let renew = |token: String| {
        let site = &site;
        async move {
            site.token(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", &token),
                ("client_id", id),
            ])
            .await
        }
    };
    let first = body["refresh_token"].as_str().unwrap().to_owned();
    let (status, body) = renew(first).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let second = body["refresh_token"].as_str().unwrap().to_owned();

    let answer = site.door().revoke(&form(&[("token", &second)])).await;
    assert_eq!(answer.unwrap().status(), StatusCode::OK);
    let (status, body) = renew(second).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "invalid_grant");
}

#[tokio::test]
async fn an_app_is_known_only_by_an_id_given_out_here_or_its_document() {
    let site = Site::new().await;
    let registered = site.register().await;
    let id = registered["client_id"].as_str().unwrap();
    let last = if id.ends_with('A') { "Q" } else { "A" };
    for unknown in [
        format!("{}{last}", &id[..id.len() - 1]),
        id[..id.len() - 4].to_owned(),
        "dcr.".into(),
        "some-name".into(),
        "http://client.example/client.json".into(),
        // Anybody may be able to place a file here; it proves nothing.
        format!("{ORIGIN}/web/client.json"),
    ] {
        assert_eq!(site.known(&unknown).await, Err(Unknown::Id), "{unknown}");
    }
    // An address inside this server's network is not read.
    let inner = site.known("https://localhost/client.json").await;
    assert_eq!(inner, Err(Unknown::Document));
}

#[tokio::test]
async fn faulty_requests_are_refused_in_the_words_apps_know() {
    let site = Site::new().await;
    for (fields, error) in [
        (vec![], "invalid_request"),
        (vec![("grant_type", "password")], "unsupported_grant_type"),
        (vec![("grant_type", "refresh_token")], "invalid_request"),
        (
            vec![("grant_type", "refresh_token"), ("refresh_token", "")],
            "invalid_request",
        ),
        (vec![("grant_type", "refresh_token"); 2], "invalid_request"),
        (
            vec![
                ("grant_type", "refresh_token"),
                ("refresh_token", "unknown"),
                ("client_id", "x"),
            ],
            "invalid_grant",
        ),
    ] {
        let (status, body) = site.token(&fields).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], error, "{fields:?}");
    }
    for (sent, error) in [
        ("not json", "invalid_client_metadata"),
        (
            r#"{"redirect_uris":["app://back"]}"#,
            "invalid_redirect_uri",
        ),
        (r#"{"client_name":"Tool"}"#, "invalid_redirect_uri"),
    ] {
        let answer = site.door().register(sent.as_bytes()).await.unwrap();
        let (status, body) = read(answer).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], error);
    }
}

#[tokio::test]
async fn introductions_are_capped_for_all_callers_together() {
    let site = Site::new().await;
    let mut policy = site.fixture.store.read_access_policy().unwrap();
    policy["outside_agents"]["setups_per_minute"] = json!(1);
    site.fixture.store.write_access_policy(&policy).unwrap();
    let id = site.register().await["client_id"].clone();
    let sent = json!({"redirect_uris":[BACK]}).to_string();
    let answer = site.door().register(sent.as_bytes()).await.unwrap();
    assert_eq!(answer.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(answer.headers().contains_key(header::RETRY_AFTER));
    // Reading a document counts too; an app already registered needs no new count.
    let now = site.door().now;
    let store = &site.fixture.store;
    let document = "https://client.example/client.json";
    let read = client(store, &site.attempts, 1, ORIGIN, document, now).await;
    assert!(matches!(read, Err(Unknown::Busy(1..=60))), "{read:?}");
    assert!(site.known(id.as_str().unwrap()).await.is_ok());
}
