//! Sign-in from a client's own website through the real routes (docs/website-sign-in.md), with
//! made-up people. The records are tested in the accounts crate, the pass in its own.
use super::shared_choices_tests::{person, sign_in};
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use webagent_access_host_storage::{AccessRepositoryStore, AccountsInit};
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_accounts_host::groups::AccountsId;
use webagent_accounts_host::place;

const AGENT: &str = "client-agent";
const SITE: &str = "https://shop.example.test";
const PAGE: &str = "https://dev.test";

struct Site {
    _root: TempDir,
    app: App,
    group: AccountsId,
    owner: String,
}
struct Key {
    connection: String,
    kid: String,
    secret: String,
}
impl Site {
    /// An agent for visitors and members with a client's accounts and a chat on [`SITE`].
    async fn new() -> Self {
        let (root, app) = fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let store = &app.store;
        let group = place::make_group(&store.root, &store.app_pool, &store.codec, "client")
            .await
            .unwrap();
        admin_agent(&app, AGENT).await;
        let choice = json!({"visitor_access":true,"share_link":true});
        set_member_access(&app, AGENT, choice).await;
        let view = app.store.for_agent(AGENT).await.unwrap();
        sqlx::query("UPDATE agents SET accounts_id=?,revision=revision+1 WHERE id=?")
            .bind(group.as_str())
            .bind(AGENT)
            .execute(&view.agent_pool)
            .await
            .unwrap();
        for agent in [AGENT, "shared_default"] {
            let chat = json!({"revision":1,"config":{"enabled":true,"allowed_origins":[SITE]}});
            let view = app.store.for_agent(agent).await.unwrap();
            view.put(&format!("agent:{agent}:embed"), &chat)
                .await
                .unwrap();
        }
        let owner = sign_in(&app, "admin").await;
        Self {
            _root: root,
            app,
            group,
            owner,
        }
    }
    /// [`Self::new`] with the sign-in switched on.
    async fn on() -> (Self, Key) {
        let site = Self::new().await;
        let key = site.key().await;
        assert_eq!(site.switch(true).await.0, StatusCode::OK);
        (site, key)
    }
    async fn owner(&self, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let uri = format!("/api/v3/agents/{AGENT}/client-pass{path}");
        let method = method.parse().unwrap();
        ability_request(
            &self.app,
            method,
            &uri,
            Some(body),
            Some(&self.owner),
            Some("fixture"),
        )
        .await
    }
    async fn key(&self) -> Key {
        let (status, made) = self.owner("POST", "/keys", json!({})).await;
        assert_eq!(status, StatusCode::OK, "{made}");
        let text = |field: &str| made[field].as_str().unwrap().to_owned();
        Key {
            connection: text("connection_id"),
            kid: text("kid"),
            secret: text("secret"),
        }
    }
    async fn switch(&self, enabled: bool) -> (StatusCode, Value) {
        let now = self.owner("GET", "", Value::Null).await.1;
        let body = json!({"expected_revision":now["revision"],"enabled":enabled});
        self.owner("PUT", "", body).await
    }
    async fn send(&self, agent: &str, path: &str, origin: Option<&str>, body: String) -> Answer {
        let mut request = Request::post(format!("/api/v3/embed/{agent}/{path}"))
            .header("content-type", "application/json")
            .header("host", "dev.test");
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        answer(&self.app, request.body(Body::from(body)).unwrap()).await
    }
    async fn enter(&self, pass: &str) -> Answer {
        let body = json!({"origin":SITE,"pass":pass});
        self.send(AGENT, "identify", Some(PAGE), body.to_string())
            .await
    }
    /// A request of the chat with its credential.
    async fn chat(&self, token: &str, method: &str, path: &str) -> StatusCode {
        let request = Request::builder()
            .method(method)
            .uri(format!("/api/v3{path}"))
            .header("authorization", format!("Bearer {token}"))
            .header("host", "dev.test")
            .header("origin", PAGE)
            .body(Body::empty())
            .unwrap();
        answer(&self.app, request).await.status
    }
    async fn listens(&self, token: &str) -> bool {
        match self.chat(token, "GET", "/user/status").await {
            StatusCode::OK => true,
            StatusCode::UNAUTHORIZED => false,
            other => panic!("{other}"),
        }
    }
    async fn people(&self) -> usize {
        let group = GroupAccounts::open(&self.app.store, self.group.clone())
            .await
            .unwrap();
        group.repository().all_user_ids().await.unwrap().len()
    }
}

struct Answer {
    status: StatusCode,
    text: String,
    body: Value,
}
impl Answer {
    fn text(&self, field: &str) -> String {
        let value = self.body[field].as_str();
        value.unwrap_or_else(|| panic!("{}", self.text)).to_owned()
    }
    fn user(&self) -> String {
        assert_eq!(self.status, StatusCode::OK, "{}", self.text);
        self.body["user"]["user_id"].as_str().unwrap().to_owned()
    }
}
async fn answer(app: &App, request: Request<Body>) -> Answer {
    let response = router(app.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    Answer {
        status,
        text: String::from_utf8_lossy(&bytes).into_owned(),
        body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    }
}

/// A pass as the client's server makes it; `claims` replaces or adds fields.
fn pass(key: &Key, claims: Value) -> String {
    let now = crate::now();
    let mut all = json!({"aud":key.connection,"iat":now,"exp":now + 300});
    for (name, value) in claims.as_object().unwrap() {
        all[name] = value.clone();
    }
    signed(&json!({"alg":"HS256","kid":key.kid}), &all, &key.secret)
}
fn signed(header: &Value, claims: &Value, secret: &str) -> String {
    let part = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let text = format!("{}.{}", part(header), part(claims));
    let signature = webagent_accounts::hmac_sha256(secret.as_bytes(), text.as_bytes());
    format!("{text}.{}", URL_SAFE_NO_PAD.encode(signature))
}

#[tokio::test]
async fn only_the_owner_sets_it_up_and_the_secret_is_shown_once() {
    let site = Site::new().await;
    let (status, before) = site.owner("GET", "", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{before}");
    assert_eq!(
        (&before["accounts"], &before["enabled"]),
        (&json!("own"), &json!(false))
    );
    // On without a key nobody could come in.
    assert_eq!(site.switch(true).await.0, StatusCode::CONFLICT);

    let uri = format!("/api/v3/agents/{AGENT}/client-pass/keys");
    let request = Request::post(&uri)
        .header("cookie", &site.owner)
        .header("x-csrf-token", "fixture")
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let made = router(site.app.clone()).oneshot(request).await.unwrap();
    assert_eq!(made.headers()["cache-control"], "no-store");
    let made = axum::body::to_bytes(made.into_body(), 4096).await.unwrap();
    let made: Value = serde_json::from_slice(&made).unwrap();
    let secret = made["secret"].as_str().unwrap();
    for (status, later) in [
        site.owner("GET", "", Value::Null).await,
        site.switch(true).await,
        site.owner("GET", "", Value::Null).await,
    ] {
        assert_eq!(status, StatusCode::OK, "{later}");
        assert!(!later.to_string().contains(secret));
        assert_eq!(later["keys"][0]["kid"], made["kid"]);
    }
    site.key().await;
    assert_eq!(
        site.owner("POST", "/keys", json!({})).await.0,
        StatusCode::CONFLICT
    );

    // Somebody who helps the owner with the agent is refused everywhere.
    let helper = person(&site.app, "helper", false).await;
    let member = access::Relationship::Member;
    site.app
        .store
        .assign_agent_membership("admin", &helper, AGENT, member, true, 0)
        .await
        .unwrap();
    let cookie = sign_in(&site.app, &helper).await;
    for (method, path) in [
        ("GET", String::new()),
        ("PUT", String::new()),
        ("POST", "/keys".into()),
        ("DELETE", format!("/keys/{}", made["kid"].as_str().unwrap())),
    ] {
        let uri = format!("/api/v3/agents/{AGENT}/client-pass{path}");
        let (status, _) = ability_request(
            &site.app,
            method.parse().unwrap(),
            &uri,
            Some(json!({"expected_revision":0,"enabled":false})),
            Some(&cookie),
            Some("fixture"),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}");
    }
    // An agent on the app's own accounts has none of it.
    let uri = "/api/v3/agents/shared_default/client-pass";
    let (_, own) = ability_request(
        &site.app,
        "GET".parse().unwrap(),
        uri,
        None,
        Some(&site.owner),
        None,
    )
    .await;
    assert_eq!(own, json!({"accounts":"app","own_possible":false}));
}

#[tokio::test]
async fn a_pass_lets_the_same_person_in_again_without_anything_to_resume() {
    let (site, key) = Site::on().await;
    let uri = format!("/api/v3/embed/{AGENT}/descriptor?origin={SITE}");
    let look = Request::get(&uri).body(Body::empty()).unwrap();
    let look = answer(&site.app, look).await;
    assert_eq!(look.body["sign_in"]["website"], true, "{}", look.text);

    let ann = json!({"sub":"a","name":"Ann","email":"ann@example.test","role":"admin"});
    let first = site.enter(&pass(&key, ann.clone())).await;
    let user = first.user();
    assert_eq!(first.body["user"]["role"], "user");
    assert!(first.body.get("resume_token").is_none());
    assert!(first.body["expires_at"].as_u64().unwrap() <= crate::now() + 3600);
    assert_eq!(site.enter(&pass(&key, ann)).await.user(), user);
    assert_eq!(site.people().await, 1);
    let token = first.text("token");
    assert!(site.listens(&token).await);
    // The app's own accounts know nobody new, and the chat reaches nothing of the owner.
    let app = site.app.store.accounts_repository();
    assert!(!app.account_exists(&user).await.unwrap());
    let path = format!("/agents/{AGENT}/client-pass");
    assert_eq!(site.chat(&token, "GET", &path).await, StatusCode::FORBIDDEN);

    // The owner's list of people shows the name as it came. One with a character that turns the
    // direction of the text is not shown at all.
    let enter = async |sub: &str, name: &str| {
        let pass = pass(&key, json!({"sub":sub,"name":name}));
        site.enter(&pass).await.user()
    };
    let bea = enter("b", "<b>@x</b>").await;
    let turned = enter("t", "Bea\u{202e}gnp.exe").await;
    let uri = format!("/api/v3/agents/{AGENT}/members");
    let (status, list) = ability_request(
        &site.app,
        axum::http::Method::GET,
        &uri,
        None,
        Some(&site.owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let members = list["members"].as_array().unwrap();
    let shown = members.iter().find(|one| one["user_id"] == bea.as_str());
    let shown = shown.unwrap();
    assert_eq!(shown["display_name"], "<b>@x</b>", "{list}");
    // Being listed gives nothing: the agent's own rules go on deciding.
    assert_eq!(shown["access_origin"], "app_login", "{list}");
    assert_eq!(shown["effective_level_id"], "member", "{list}");
    let turned = members.iter().find(|one| one["user_id"] == turned.as_str());
    assert_eq!(turned.unwrap()["display_name"], "Website visitor");
    // Once each, however often they come in.
    let ann = members.iter().filter(|one| one["user_id"] == user.as_str());
    assert_eq!(
        ann.map(|one| one["revision"].clone()).collect::<Vec<_>>(),
        [1]
    );

    // An old pass gives what is left of its time, not a full hour.
    let now = crate::now();
    let old = json!({"sub":"a","iat":now - 250,"exp":now + 50});
    let old = site.enter(&pass(&key, old)).await;
    assert!(old.body["expires_at"].as_u64().unwrap() <= now - 250 + 3600);

    // Signing out ends this credential and no other.
    let other = site
        .enter(&pass(&key, json!({"sub":"a"})))
        .await
        .text("token");
    let out = format!("/embed/{AGENT}/sign-out");
    assert_eq!(site.chat(&token, "POST", &out).await, StatusCode::OK);
    assert!(!site.listens(&token).await && site.listens(&other).await);
    assert_ne!(
        site.chat(&other, "POST", "/embed/shared_default/sign-out")
            .await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn every_refused_pass_gets_the_same_answer_and_the_owner_the_reason() {
    let (site, key) = Site::on().await;
    let now = crate::now();
    let claims = json!({"sub":"a","aud":key.connection,"iat":now,"exp":now + 300});
    let header = json!({"alg":"HS256","kid":key.kid});
    let with = |name: &str, value: Value| {
        let mut claims = claims.clone();
        claims[name] = value;
        signed(&header, &claims, &key.secret)
    };
    let wrong_secret = "w".repeat(43);
    let refused = [
        ("malformed", "marked-text".to_owned()),
        ("too_large", "x".repeat(5000)),
        (
            "algorithm",
            signed(&json!({"alg":"none","kid":key.kid}), &claims, &key.secret),
        ),
        (
            "key_missing",
            signed(&json!({"alg":"HS256"}), &claims, &key.secret),
        ),
        (
            "key_unknown",
            signed(
                &json!({"alg":"HS256","kid":"AAAAAAAAAAAAAAAA"}),
                &claims,
                &key.secret,
            ),
        ),
        ("signature", signed(&header, &claims, &wrong_secret)),
        ("audience", with("aud", json!("site_other"))),
        ("subject_not_text", with("sub", json!(5))),
        ("too_long_lived", with("exp", json!(now + 5000))),
        ("not_yet_valid", with("iat", json!(now + 200))),
        (
            "expired",
            pass(&key, json!({"sub":"a","iat":now - 500,"exp":now - 100})),
        ),
    ];
    let mut answers = std::collections::BTreeSet::new();
    for (reason, pass) in &refused {
        let answer = site.enter(pass).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{reason}");
        answers.insert(answer.text);
    }
    assert_eq!(answers.len(), 1, "{answers:?}");
    assert_eq!(site.people().await, 0);
    let list = site.owner("GET", "", Value::Null).await.1;
    let listed: std::collections::BTreeSet<&str> = list["refused"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["reason"].as_str().unwrap())
        .collect();
    assert_eq!(listed, refused.iter().map(|(reason, _)| *reason).collect());
    assert!(!list.to_string().contains("marked-text"));
    assert!(!list.to_string().contains("AAAAAAAAAAAAAAAA"));

    // Off, and an agent on the app's own accounts: the same answer.
    let good = pass(&key, json!({"sub":"a"}));
    let body = json!({"origin":SITE,"pass":good}).to_string();
    let own = site.send("shared_default", "identify", Some(PAGE), body.clone());
    answers.insert(own.await.text);
    site.switch(false).await;
    answers.insert(site.enter(&good).await.text);
    assert_eq!(answers.len(), 1, "{answers:?}");

    // Refused before the pass is read: no page, another website, the app's own address, too much.
    site.switch(true).await;
    for origin in [None, Some("https://evil.example.test")] {
        let answer = site.send(AGENT, "identify", origin, body.clone()).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN);
    }
    let elsewhere = json!({"origin":"https://evil.example.test","pass":good}).to_string();
    let answer = site.send(AGENT, "identify", Some(PAGE), elsewhere).await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
    let large = json!({"origin":SITE,"pass":"x".repeat(1 << 20)}).to_string();
    let answer = site.send(AGENT, "identify", Some(PAGE), large).await;
    assert_eq!(answer.status, StatusCode::PAYLOAD_TOO_LARGE);
    // A body without an end is cut off; what was read of it stays small.
    let read = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = read.clone();
    let endless = futures_util::stream::repeat_with(move || {
        counted.fetch_add(1024, std::sync::atomic::Ordering::Relaxed);
        Ok::<_, std::convert::Infallible>("x".repeat(1024))
    });
    let request = Request::post(format!("/api/v3/embed/{AGENT}/identify"))
        .header("content-type", "application/json")
        .header("host", "dev.test")
        .header("origin", PAGE)
        .body(Body::from_stream(endless))
        .unwrap();
    let answer = tokio::time::timeout(TEST_TIMEOUT, self::answer(&site.app, request))
        .await
        .unwrap();
    assert_eq!(answer.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(read.load(std::sync::atomic::Ordering::Relaxed) < 64 * 1024);
    assert_eq!(site.people().await, 0);
}

#[tokio::test]
async fn refused_passes_are_limited_and_good_ones_by_person() {
    let (site, key) = Site::on().await;
    for _ in 0..29 {
        assert_eq!(site.enter("no pass").await.status, StatusCode::FORBIDDEN);
    }
    // Ann comes 20 times in a minute, from the same address; never more than four are live.
    let mut tokens = Vec::new();
    for _ in 0..20 {
        let entered = site.enter(&pass(&key, json!({"sub":"a"}))).await;
        entered.user();
        tokens.push(entered.text("token"));
    }
    let mut live = Vec::new();
    for token in &tokens {
        live.push(site.listens(token).await);
    }
    assert_eq!(live.iter().filter(|live| **live).count(), 4);
    assert!(live[16..].iter().all(|live| *live), "the newest stay");
    site.enter(&pass(&key, json!({"sub":"b"}))).await.user();
    let again = site.enter(&pass(&key, json!({"sub":"a"}))).await;
    assert_eq!(again.status, StatusCode::TOO_MANY_REQUESTS);
    // That counts for Ann alone: the office behind this address is still let in.
    site.enter(&pass(&key, json!({"sub":"c"}))).await.user();
    // The thirtieth refusal of this address.
    assert_eq!(site.enter("no pass").await.status, StatusCode::FORBIDDEN);
    let later = site.enter(&pass(&key, json!({"sub":"d"}))).await;
    assert_eq!(later.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(site.people().await, 3);
}

/// Passes sent at the same moment do not get past the limit together, and good ones are all let in.
#[tokio::test]
async fn passes_sent_together_are_counted_one_by_one() {
    let (site, key) = Site::on().await;
    let good: Vec<String> = (0..40)
        .map(|n| pass(&key, json!({"sub":format!("p{n}")})))
        .collect();
    let entered = futures_util::future::join_all(good.iter().map(|pass| site.enter(pass))).await;
    assert!(entered.iter().all(|one| one.status == StatusCode::OK));
    let sent = futures_util::future::join_all((0..80).map(|_| site.enter("no pass"))).await;
    let judged = sent
        .iter()
        .filter(|one| one.status == StatusCode::FORBIDDEN)
        .count();
    // Four are judged at once, so at most three more than thirty.
    assert!((30..=33).contains(&judged), "{judged}");
}

/// The agent got other accounts while somebody new was coming in: nobody is made in the old ones.
#[tokio::test]
async fn nobody_is_made_in_a_group_the_agent_has_left() {
    let (site, key) = Site::on().await;
    let store = &site.app.store;
    let next = place::make_group(&store.root, &store.app_pool, &store.codec, "next")
        .await
        .unwrap();
    let guard = site.app.gate.lock().await;
    let asked = site.app.gate.exclusive_count();
    let body = json!({"origin":SITE,"pass":pass(&key, json!({"sub":"a"}))}).to_string();
    let request = Request::post(format!("/api/v3/embed/{AGENT}/identify"))
        .header("content-type", "application/json")
        .header("host", "dev.test")
        .header("origin", PAGE)
        .body(Body::from(body))
        .unwrap();
    let app = site.app.clone();
    let under_way = tokio::spawn(async move { answer(&app, request).await });
    tokio::time::timeout(TEST_TIMEOUT, async {
        while site.app.gate.exclusive_count() == asked {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let view = store.for_agent(AGENT).await.unwrap();
    sqlx::query("UPDATE agents SET accounts_id=?,revision=revision+1 WHERE id=?")
        .bind(next.as_str())
        .bind(AGENT)
        .execute(&view.agent_pool)
        .await
        .unwrap();
    drop(guard);
    let refused = under_way.await.unwrap();
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);
    assert_eq!(site.people().await, 0);
}

#[tokio::test]
async fn what_a_pass_opened_ends_with_the_connection_the_key_and_the_account() {
    let (site, key) = Site::on().await;
    let enter = || async {
        let entered = site.enter(&pass(&key, json!({"sub":"a"}))).await;
        (entered.user(), entered.text("token"))
    };
    let (user, token) = enter().await;
    assert!(site.listens(&token).await);
    site.switch(false).await;
    assert!(!site.listens(&token).await);
    site.switch(true).await;
    assert!(
        !site.listens(&token).await,
        "on again does not bring it back"
    );

    let (_, token) = enter().await;
    let second = site.key().await;
    let gone = site
        .owner("DELETE", &format!("/keys/{}", key.kid), json!({}))
        .await;
    assert_eq!(gone.0, StatusCode::OK, "{}", gone.1);
    assert!(!site.listens(&token).await);
    let old = site.enter(&pass(&key, json!({"sub":"a"}))).await;
    assert_eq!(old.status, StatusCode::FORBIDDEN);

    let entered = site.enter(&pass(&second, json!({"sub":"a"}))).await;
    assert_eq!(entered.user(), user);
    let token = entered.text("token");
    assert!(site.listens(&token).await);
    // Without its row the stored record opens nothing.
    sqlx::query("DELETE FROM embed_pass")
        .execute(&site.app.store.app_pool)
        .await
        .unwrap();
    assert!(!site.listens(&token).await);

    // The client's accounts cannot be opened: refused, and nobody is made anywhere.
    let token = site
        .enter(&pass(&second, json!({"sub":"a"})))
        .await
        .text("token");
    let own = site
        .app
        .store
        .accounts_repository()
        .all_user_ids()
        .await
        .unwrap()
        .len();
    sqlx::query("UPDATE account_groups SET file_id='another' WHERE accounts_id=?")
        .bind(site.group.as_str())
        .execute(&site.app.store.app_pool)
        .await
        .unwrap();
    let refused = site.enter(&pass(&second, json!({"sub":"new"}))).await;
    assert!(!refused.status.is_success(), "{}", refused.text);
    assert!(!site.chat(&token, "GET", "/user/status").await.is_success());
    let after = site
        .app
        .store
        .accounts_repository()
        .all_user_ids()
        .await
        .unwrap();
    assert_eq!(after.len(), own);
}

/// Everybody of the website has a made-up username, so an administrator finds them by the ID the
/// website knows them by (docs/account-databases.md).
#[tokio::test]
async fn an_administrator_finds_one_of_many_by_the_websites_id_and_suspends_them() {
    let (site, key) = Site::on().await;
    let mut entered = Vec::new();
    for n in 0..60 {
        let claims = json!({"sub":format!("customer {n}"),"name":"Same Name"});
        entered.push(site.enter(&pass(&key, claims)).await);
    }
    let users: Vec<String> = entered.iter().map(Answer::user).collect();
    let admin = |method: axum::http::Method, rest: String, body: Option<Value>| {
        let (app, owner) = (site.app.clone(), site.owner.clone());
        async move {
            let path = format!("/api/v3/admin/access/client-accounts{rest}");
            ability_request(&app, method, &path, body, Some(&owner), Some("fixture")).await
        }
    };
    let find = |id: &str| {
        admin(
            axum::http::Method::GET,
            format!("?agent={AGENT}&website_id={id}"),
            None,
        )
    };
    let (_, all) = admin(axum::http::Method::GET, format!("?agent={AGENT}"), None).await;
    assert_eq!(all["people"].as_array().unwrap().len(), 50);
    assert_eq!(all["more"], true);
    // Exactly: no part of the ID and no other spelling.
    for id in ["customer", "Customer%2057", "customer%2057%20", ""] {
        let (status, body) = find(id).await;
        assert_eq!(
            (status, &body["people"]),
            (StatusCode::OK, &json!([])),
            "{id}"
        );
    }
    let (_, found) = find("customer%2057").await;
    assert_eq!(found["people"].as_array().unwrap().len(), 1);
    let person = &found["people"][0];
    assert_eq!(person["user_id"], users[57]);

    let body = json!({"expected_revision":person["access_revision"],"suspended":true});
    let (status, body) = admin(
        axum::http::Method::PUT,
        format!("/{}", users[57]),
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!site.listens(&entered[57].text("token")).await);
    let again = pass(&key, json!({"sub":"customer 57","name":"Same Name"}));
    assert_eq!(site.enter(&again).await.status, StatusCode::FORBIDDEN);
    assert_eq!(site.people().await, 60, "nobody new was made for them");
    assert!(site.listens(&entered[56].text("token")).await);
    // Also found, to be restored, while the sign-in from the website is off.
    site.switch(false).await;
    assert_eq!(
        find("customer%2057").await.1["people"][0]["status"],
        "suspended"
    );
}

#[tokio::test]
async fn a_guest_of_this_website_keeps_the_chats_and_a_stranger_is_left_alone() {
    let (site, key) = Site::on().await;
    let guest = |agent: &'static str| {
        let body = json!({"origin":SITE}).to_string();
        site.send(agent, "guest", Some(PAGE), body)
    };
    let enter = |sub: &str, token: &str| {
        let pass = pass(&key, json!({"sub":sub}));
        let body = json!({"origin":SITE,"pass":pass,"guest_token":token}).to_string();
        site.send(AGENT, "identify", Some(PAGE), body)
    };
    let mine = guest(AGENT).await;
    let resume = mine.text("resume_token");
    let ann = enter("a", &resume).await;
    assert_eq!(ann.user(), mine.user());
    assert_eq!(ann.body["user"]["is_guest"], false);
    // What the guest's browser held is over.
    assert!(!site.listens(&mine.text("token")).await);
    let back = json!({"origin":SITE,"resume_token":resume}).to_string();
    let back = site.send(AGENT, "resume", Some(PAGE), back).await;
    assert_eq!(back.status, StatusCode::UNAUTHORIZED);

    // A guest of other accounts, one of another website, one that ended and one made up.
    let app_guest = guest("shared_default").await;
    let (elsewhere, ended) = (guest(AGENT).await, guest(AGENT).await);
    let change = |token: String, field: &'static str, value: Value| {
        let store = site.app.store.clone();
        async move {
            let key = format!("embed:resume:{}", crate::digest(&json!(token)));
            let mut record = store.get(&key).await.unwrap().unwrap();
            record[field] = value;
            store.put(&key, &record).await.unwrap();
        }
    };
    let other = json!("https://other.example.test");
    change(elsewhere.text("resume_token"), "origin", other).await;
    change(ended.text("resume_token"), "expires", json!(1)).await;
    for (at, token) in [
        app_guest.text("resume_token"),
        elsewhere.text("resume_token"),
        ended.text("resume_token"),
        "0".repeat(72),
    ]
    .iter()
    .enumerate()
    {
        let person = enter(&format!("new-{at}"), token).await.user();
        for guest in [&app_guest, &elsewhere, &ended] {
            assert_ne!(person, guest.user());
        }
    }
    for guest in [&app_guest, &elsewhere, &ended] {
        let left = site.app.store.account_by_id(&guest.user()).await.unwrap();
        assert_eq!(left.unwrap()["role"], "guest");
    }
}

/// The chat's own note that somebody was let in as a guest ends with the pass; what the owner chose stays.
#[tokio::test]
async fn a_guest_who_comes_in_has_the_level_of_everybody_with_an_account() {
    let (site, key) = Site::on().await;
    let store = &site.app.store;
    let guest = async || {
        let body = json!({"origin":SITE}).to_string();
        site.send(AGENT, "guest", Some(PAGE), body).await
    };
    let enter = async |sub: &str, guest: Option<&Answer>| {
        let pass = pass(&key, json!({"sub":sub}));
        let token = guest.map(|guest| guest.text("resume_token"));
        let body = json!({"origin":SITE,"pass":pass,"guest_token":token}).to_string();
        site.send(AGENT, "identify", Some(PAGE), body).await
    };
    let uri = format!("/api/v3/agents/{AGENT}/members");
    let choose = async |user: &str, change: Value| {
        let row = store.agent_membership(user, AGENT).await.unwrap();
        let seen = row.map_or(0, |row| row["revision"].as_u64().unwrap());
        let mut body = json!({"user_id":user,"expected_revision":seen});
        let fields = change.as_object().unwrap().clone();
        body.as_object_mut().unwrap().extend(fields);
        let (put, by) = (axum::http::Method::PUT, Some(site.owner.as_str()));
        let done = ability_request(&site.app, put, &uri, Some(body), by, Some("fixture")).await;
        assert_eq!(done.0, StatusCode::OK, "{}", done.1);
    };
    let level = async |user: &str| {
        let (get, by) = (axum::http::Method::GET, Some(site.owner.as_str()));
        let (_, list) = ability_request(&site.app, get, &uri, None, by, None).await;
        let members = list["members"].as_array().unwrap();
        let person = members.iter().find(|one| one["user_id"] == user).unwrap();
        let text = |field: &str| person[field].as_str().unwrap_or_default().to_owned();
        (text("effective_level_id"), text("access_origin"))
    };
    let is = |level: &str, origin: &str| (level.to_owned(), origin.to_owned());

    let ann = guest().await;
    assert_eq!(level(&ann.user()).await.0, "visitor");
    assert_eq!(enter("a", Some(&ann)).await.user(), ann.user());
    let new = enter("new", None).await.user();
    assert_eq!(level(&ann.user()).await, is("member", "app_login"));
    assert_eq!(level(&new).await, is("member", "app_login"));

    let raised = guest().await;
    choose(&raised.user(), json!({"level_id":"member"})).await;
    assert_eq!(enter("b", Some(&raised)).await.user(), raised.user());
    assert_eq!(level(&raised.user()).await, is("member", "explicit"));

    let blocked = guest().await;
    choose(&blocked.user(), json!({"blocked":true})).await;
    for _ in 0..2 {
        let refused = enter("c", Some(&blocked)).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);
    }

    // Visitor by the owner's choice, also where nothing was written about the person before.
    for first in [false, true] {
        if first {
            let view = store.for_agent(AGENT).await.unwrap();
            let rows = view.access_repository();
            assert!(rows.remove_agent_membership(&new, AGENT).await.unwrap());
        }
        choose(&new, json!({"level_id":"visitor"})).await;
        assert_eq!(enter("new", None).await.status, StatusCode::OK);
        assert_eq!(level(&new).await, is("visitor", "explicit"));
    }
}

/// Each one in turn ends a chat that is already open; the unchanged one goes on.
#[tokio::test]
async fn an_open_chat_ends_when_the_person_or_the_time_is_over() {
    let (site, key) = Site::on().await;
    let store = &site.app.store;
    let enter = |sub: &'static str| {
        let pass = pass(&key, json!({"sub":sub}));
        let site = &site;
        async move {
            let entered = site.enter(&pass).await;
            (entered.user(), entered.text("token"))
        }
    };
    let (_, unchanged) = enter("a").await;
    let (suspended, its) = enter("b").await;
    assert!(site.listens(&its).await);
    let group = GroupAccounts::open(store, site.group.clone())
        .await
        .unwrap();
    let people = group.repository();
    let account = store.account_by_id(&suspended).await.unwrap().unwrap();
    let change = webagent_accounts::AccessMutation {
        expected_revision: account["access_revision"].as_u64().unwrap(),
        status: access::AccountStatus::Suspended,
        role: account["role"].as_str().unwrap(),
        tier_id: account["tier_id"].as_str().unwrap(),
        tier_until: None,
        sources: None,
        profile_is_admin: false,
    };
    let mut saving = people.begin().await.unwrap();
    people
        .apply_access_in(&mut saving, &suspended, change)
        .await
        .unwrap();
    saving.commit().await.unwrap();
    assert!(!site.listens(&its).await);
    let again = site.enter(&pass(&key, json!({"sub":"b"}))).await;
    assert_eq!(again.status, StatusCode::FORBIDDEN, "{}", again.text);

    let (_, its) = enter("c").await;
    let record = format!("embed:pass:{}", crate::digest(&json!(its)));
    let mut stored = store.get(&record).await.unwrap().unwrap();
    stored["expires"] = json!(crate::now());
    store.put(&record, &stored).await.unwrap();
    assert!(!site.listens(&its).await);

    // Without visitors the agent is still for everybody with an account, as these people are.
    let registered = json!({"visitor_access":false,"share_link":false});
    set_member_access(&site.app, AGENT, registered).await;
    let (blocked, its) = enter("d").await;
    assert!(site.listens(&its).await && site.listens(&unchanged).await);
    let membership = store.agent_membership(&blocked, AGENT).await.unwrap();
    let seen = membership.map_or(0, |row| row["revision"].as_u64().unwrap());
    let block = json!({"user_id":blocked,"blocked":true,"expected_revision":seen});
    let uri = format!("/api/v3/agents/{AGENT}/members");
    let (put, by) = (axum::http::Method::PUT, Some(site.owner.as_str()));
    let done = ability_request(&site.app, put, &uri, Some(block), by, Some("fixture")).await;
    assert_eq!(done.0, StatusCode::OK, "{}", done.1);
    assert!(!site.listens(&its).await && site.listens(&unchanged).await);
    let again = site.enter(&pass(&key, json!({"sub":"d"}))).await;
    assert_eq!(again.status, StatusCode::FORBIDDEN, "{}", again.text);

    // The chat page is for administrators only.
    let policy = store.read_access_policy().unwrap();
    let pages = json!({"main":{"chat":"admin"}});
    store
        .save_page_policy(pages, policy["revision"].as_u64().unwrap_or(0))
        .unwrap();
    assert!(!site.listens(&unchanged).await);
}

/// The live view of a chat closes by itself when the access ends, without a word from the page.
#[tokio::test]
async fn an_open_live_view_ends_with_the_access() {
    let (site, key) = Site::on().await;
    let token = site
        .enter(&pass(&key, json!({"sub":"a"})))
        .await
        .text("token");
    let request = |method: &str, path: &str, body: Body| {
        Request::builder()
            .method(method)
            .uri(format!("/api/v3{path}"))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .header("host", "dev.test")
            .header("origin", PAGE)
            .body(body)
            .unwrap()
    };
    let new = json!({"client_request_id":"live-view","agent_id":AGENT}).to_string();
    let made = answer(&site.app, request("POST", "/sessions", Body::from(new))).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text);

    let record = format!("embed:pass:{}", crate::digest(&json!(token)));
    let mut stored = site.app.store.get(&record).await.unwrap().unwrap();
    let ends = crate::now() + 5;
    stored["expires"] = json!(ends);
    site.app.store.put(&record, &stored).await.unwrap();
    let events = format!("/sessions/{}/events", made.text("id"));
    let view = request("GET", &events, Body::empty());
    let view = router(site.app.clone()).oneshot(view).await.unwrap();
    assert_eq!(view.status(), StatusCode::OK);
    let mut view = view.into_body().into_data_stream();
    let mut frames = 0;
    tokio::time::timeout(TEST_TIMEOUT, async {
        while let Some(frame) = view.next().await {
            frame.unwrap();
            frames += 1;
        }
    })
    .await
    .unwrap();
    assert!(frames > 0, "it was open");
    assert!(crate::now() >= ends, "it ended before its time");
}

#[derive(Clone, Default)]
struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// No pass, secret, credential or word about the person stands in the log or unsealed in a file.
#[tokio::test]
async fn neither_the_log_nor_the_files_show_a_pass_or_a_person() {
    // With a second subscriber every log line is asked of both, whatever runs beside this test.
    let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let log = Log::default();
    let writer = log.clone();
    let _logging = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(move || writer.clone())
            .finish(),
    );
    let (site, key) = Site::on().await;
    let marked = json!({"sub":"marker-person","name":"Marker Name","email":"marker@example.test"});
    let good = pass(&key, marked.clone());
    let token = site.enter(&good).await.text("token");
    let mut late = marked;
    late["exp"] = json!(crate::now() + 5000);
    let late = pass(&key, late);
    assert_eq!(site.enter(&late).await.status, StatusCode::FORBIDDEN);
    site.enter("marker-broken.pass.text").await;
    let broken = format!("{{\"origin\":\"{SITE}\",\"pass\":\"marker-body");
    site.send(AGENT, "identify", Some(PAGE), broken).await;
    assert!(site.listens(&token).await);

    let secrets = [
        key.secret.as_str(),
        token.as_str(),
        good.as_str(),
        late.as_str(),
        "marker-person",
        "Marker Name",
        "marker@example.test",
        "marker-broken",
        "marker-body",
    ];
    let text = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    for secret in secrets {
        assert!(!text.contains(secret), "{secret} is in the log");
    }
    let mut folders = vec![site.app.store.root.clone()];
    let mut read = 0;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let bytes = std::fs::read(&path).unwrap_or_default();
            read += usize::from(!bytes.is_empty());
            for secret in secrets {
                let found = bytes
                    .windows(secret.len())
                    .any(|part| part == secret.as_bytes());
                assert!(!found, "{secret} is in {}", path.display());
            }
        }
    }
    assert!(read > 3);
}
