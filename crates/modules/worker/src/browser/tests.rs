//! The browser service against a scripted WebDriver, ported from the Python package's
//! `test_runner.py`: every rule, message and result shape the Python tests pinned.
use super::rules::{
    compares_value, origin_of, valid_origin, validate_args, validate_trusted, validate_url, Scope,
    Sites,
};
use super::service::{read_artifact, Limits, Service};
use super::webdriver::{Driver, Factory, Fut, Launch};
use super::{scripts, Fault, Settings, PAGE_UNREACHABLE, SITE_NOT_ALLOWED};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

const ELEMENT: &str = "element-6066-11e4-a52e-4f735466cecf";
const ORIGIN: &str = "https://dev.webagent.live";
const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aJ4cAAAAASUVORK5CYII=";
const CREDENTIAL_FIELDS: [&str; 3] = ["#password", "#user", "#code"];

type ScriptHook = Box<dyn Fn(&str, &[Value]) -> Option<Result<Value, Fault>> + Send + Sync>;
type CdpHook = Box<dyn Fn(&str, &Value) -> Option<Value> + Send + Sync>;

/// What the scripted browser has seen and will answer.
#[derive(Default)]
struct Page {
    current_url: String,
    identity: String,
    csrf: String,
    cookies: Vec<Value>,
    jar: Vec<Value>,
    cdp: Vec<(String, Value)>,
    clicks: u32,
    typed: Vec<String>,
    ready: String,
    escape_on_click: bool,
    /// Where a click takes the page, as an app link or its own routing would.
    click_url: Option<String>,
    /// WebDriver errors the next clicks answer with, before dispatching anything.
    click_errors: Vec<&'static str>,
    closed: bool,
    failure: bool,
    signin: bool,
    /// Asks to sign in until this value has been typed.
    signin_until_typed: Option<String>,
    masked: Option<Vec<Value>>,
    log: Option<Vec<Value>>,
    refuse: Option<String>,
    crash: bool,
    /// The page the app's shell draws once it has started, and whether it has.
    route: String,
    booted: bool,
}

struct Mock {
    page: Mutex<Page>,
    script: Mutex<Option<ScriptHook>>,
    cdp: Mutex<Option<CdpHook>>,
}

impl Mock {
    fn page(&self) -> std::sync::MutexGuard<'_, Page> {
        self.page.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn on_script(&self, hook: ScriptHook) {
        *self.script.lock().unwrap_or_else(PoisonError::into_inner) = Some(hook);
    }

    fn on_cdp(&self, hook: CdpHook) {
        *self.cdp.lock().unwrap_or_else(PoisonError::into_inner) = Some(hook);
    }

    fn element(id: &str) -> Value {
        json!({ELEMENT: id})
    }

    fn script(&self, source: &str, args: &[Value]) -> Result<Value, Fault> {
        if let Some(hook) = &*self.script.lock().unwrap_or_else(PoisonError::into_inner) {
            if let Some(answer) = hook(source, args) {
                return answer;
            }
        }
        let mut page = self.page();
        if page.crash {
            return Err(Fault::Backend {
                name: "WebDriverException".into(),
                crashed: true,
            });
        }
        let arg = |index: usize| args.get(index).and_then(Value::as_str).unwrap_or("");
        Ok(if source.contains("V3_BOOT") {
            page.booted = true;
            json!(page.ready)
        } else if source.contains("V3_ROUTE") {
            json!(if page.booted { page.route.as_str() } else { "" })
        } else if source.contains("V3_READ") {
            json!({"text":format!("Visible bounded text {} {}", arg(1), page.csrf),
                "missing":false,"truncated":false})
        } else if source.contains("V3_TEXTS") {
            json!({"texts":[[11,format!("Visible bounded text {}", page.csrf)]],
                "missing":false,"truncated":false,"matches":1})
        } else if source.contains("V3_TARGET") {
            json!({"allowed":true,"secret":arg(0) == "#password",
                "credential":CREDENTIAL_FIELDS.contains(&arg(0)),
                "href":if arg(0) == "#external" {"https://outside.invalid/"} else {""},"tag":"input"})
        } else if source.contains("V3_SIGNIN") {
            match &page.signin_until_typed {
                Some(value) => json!(!page.typed.contains(value)),
                None => json!(page.signin),
            }
        } else if source.contains("V3_CREDENTIAL") {
            let id = args[0][ELEMENT].as_str().unwrap_or("");
            let password_only = args.get(1) == Some(&json!(true));
            json!(CREDENTIAL_FIELDS.contains(&id) && (!password_only || id == "#password"))
        } else if source.contains("V3_SECRET_FIELD") {
            json!(args[0][ELEMENT] == "#code")
        } else if source.contains("V3_CHECK") {
            json!(true)
        } else if source.contains("V3_MUTATIONS_START") {
            json!({"missing":arg(0) == "#none"})
        } else if source.contains("V3_MUTATIONS_READ") {
            json!({"total":3,"kinds":{"attributes":2,"childList":1},"attributes":{"class":2},
                "elements":[{"tag":"span","changes":3}],"elements_truncated":false})
        } else if source.contains("V3_MASK") {
            page.masked = Some(args.to_vec());
            json!(1)
        } else if source.contains("V3_UNMASK") {
            Value::Null
        } else if source.contains("V3_AREAS") {
            json!([{"selector":"main","label":"main","chars":120}])
        } else {
            panic!("Unexpected native script");
        })
    }

    fn answer(&self, method: &str, path: &str, body: &Value) -> Result<Value, Fault> {
        if path == "execute/sync" {
            let args = body["args"].as_array().cloned().unwrap_or_default();
            return self.script(body["script"].as_str().unwrap_or(""), &args);
        }
        if path == "goog/cdp/execute" {
            let command = body["cmd"].as_str().unwrap_or("").to_owned();
            let params = body["params"].clone();
            self.page().cdp.push((command.clone(), params.clone()));
            if let Some(hook) = &*self.cdp.lock().unwrap_or_else(PoisonError::into_inner) {
                if let Some(answer) = hook(&command, &params) {
                    return Ok(answer);
                }
            }
            let mut page = self.page();
            return Ok(match command.as_str() {
                "Network.getAllCookies" => json!({"cookies":page.jar}),
                "Network.setCookies" => {
                    let cookies = params["cookies"].as_array().cloned().unwrap_or_default();
                    page.jar.extend(cookies);
                    json!({})
                }
                "Network.clearBrowserCookies" => {
                    page.jar.clear();
                    json!({})
                }
                _ => json!({}),
            });
        }
        let mut page = self.page();
        let element = path
            .strip_prefix("element/")
            .and_then(|rest| rest.split_once('/'));
        Ok(match (method, path, element) {
            ("POST", "url", _) => {
                let url = body["url"].as_str().unwrap_or("").to_owned();
                page.booted = false;
                page.current_url = match &page.refuse {
                    Some(host) if url.contains(host.as_str()) => {
                        "chrome-error://chromewebdata/".into()
                    }
                    // The preview address takes a good pass and shows the preview.
                    _ if url.contains("/open?pass=good") => {
                        format!("{}/app?tab=agents", super::rules::origin_of(&url))
                    }
                    _ => url,
                };
                Value::Null
            }
            ("GET", "url", _) => json!(page.current_url),
            ("POST", "cookie", _) => {
                page.cookies.push(body["cookie"].clone());
                Value::Null
            }
            ("POST", "element", _) => {
                if page.failure {
                    return Err(Fault::backend("RuntimeError"));
                }
                Self::element(body["value"].as_str().unwrap_or(""))
            }
            ("POST", "elements", _) => {
                json!([Self::element(body["value"].as_str().unwrap_or(""))])
            }
            ("GET", "element/active", _) => Self::element("active"),
            ("GET", _, Some((_, "text"))) => {
                json!(json!({"user_id":page.identity,"csrf_token":page.csrf}).to_string())
            }
            ("GET", _, Some((_, "displayed" | "enabled"))) => json!(true),
            ("POST", _, Some((_, "click"))) => {
                if !page.click_errors.is_empty() {
                    return Err(Fault::backend(page.click_errors.remove(0)));
                }
                page.clicks += 1;
                if page.escape_on_click {
                    page.current_url = "https://outside.invalid/".into();
                }
                if let Some(url) = page.click_url.clone() {
                    page.current_url = url;
                }
                Value::Null
            }
            ("POST", _, Some((_, "value"))) => {
                let text = body["text"].as_str().unwrap_or("").to_owned();
                page.typed.push(text);
                Value::Null
            }
            ("GET", "screenshot", _) => json!(PNG),
            ("POST", "se/log", _) => match &page.log {
                Some(entries) => json!(entries),
                None => return Err(Fault::backend("WebDriverException")),
            },
            _ => panic!("unexpected WebDriver command {method} {path}"),
        })
    }
}

impl Driver for Mock {
    fn command<'a>(&'a self, method: &'static str, path: &'a str, body: Value) -> Fut<'a, Value> {
        Box::pin(async move { self.answer(method, path, &body) })
    }

    fn pid(&self) -> Option<i32> {
        None
    }

    fn quit(&self) -> Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            self.page().closed = true;
        })
    }
}

/// How the next scripted browser starts.
#[derive(Default)]
struct Start {
    identity: Option<String>,
    broken: bool,
    refuse: Option<String>,
    route: String,
}

type Drivers = Arc<Mutex<Vec<Arc<Mock>>>>;
type Launches = Arc<Mutex<Vec<(Option<String>, Launch)>>>;

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    sid: String,
    base: PathBuf,
    trusted: Value,
    service: Arc<Service>,
    drivers: Drivers,
    launches: Launches,
    start: Arc<Mutex<Start>>,
}

fn scripted(drivers: &Drivers, launches: &Launches, start: &Arc<Mutex<Start>>) -> Factory {
    let (drivers, launches, start) = (Arc::clone(drivers), Arc::clone(launches), Arc::clone(start));
    Arc::new(move |_profile, origin, launch| {
        let (drivers, launches, start) = (
            Arc::clone(&drivers),
            Arc::clone(&launches),
            Arc::clone(&start),
        );
        Box::pin(async move {
            let start = start.lock().unwrap_or_else(PoisonError::into_inner);
            if start.broken {
                return Err(Fault::backend("RuntimeError"));
            }
            launches
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((origin, launch));
            let mock = Arc::new(Mock {
                page: Mutex::new(Page {
                    identity: start.identity.clone().unwrap_or_else(|| "admin".into()),
                    csrf: uuid::Uuid::new_v4().to_string(),
                    ready: "ready".into(),
                    refuse: start.refuse.clone(),
                    route: start.route.clone(),
                    ..Page::default()
                }),
                script: Mutex::new(None),
                cdp: Mutex::new(None),
            });
            drivers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(Arc::clone(&mock));
            Ok(mock as Arc<dyn Driver>)
        })
    })
}

fn fixture_with(limits: Limits) -> Fixture {
    let dir = tempfile::tempdir().expect("temporary directory");
    let root = dir.path().to_owned();
    let sid = uuid::Uuid::new_v4().to_string();
    let base = root.join("workspace").join(&sid);
    std::fs::create_dir_all(&base).expect("workspace");
    let trusted = json!({"session_id":sid,"user_id":"admin","agent_id":"shared_default",
        "cookie":uuid::Uuid::new_v4().to_string(),"generation":"first",
        "expires_at":super::now() + 300.0,"allowed_session_ids":[sid],
        "pages":{"landing_tab":"session-metrics","app_pages":[{"tab":"*"}]}});
    let drivers = Drivers::default();
    let launches = Launches::default();
    let start = Arc::new(Mutex::new(Start::default()));
    let settings = Settings {
        root: root.join("private"),
        origin: ORIGIN.into(),
        host: None,
        sandbox: false,
    };
    Fixture {
        service: Service::new(&settings, scripted(&drivers, &launches, &start), limits),
        _dir: dir,
        root,
        sid,
        base,
        trusted,
        drivers,
        launches,
        start,
    }
}

fn fixture() -> Fixture {
    fixture_with(Limits::default())
}

impl Fixture {
    /// Input actions belong to browser_input; signed-in routes are passed as `path`.
    async fn call(&self, args: Value) -> Value {
        self.call_with(args, &self.trusted).await
    }

    async fn call_with(&self, mut args: Value, trusted: &Value) -> Value {
        let input = ["click", "type", "press", "save_login"]
            .iter()
            .any(|action| args["action"] == *action);
        let name = if input {
            "browser_input"
        } else {
            "browser_read"
        };
        if let Some(path) = args.as_object_mut().and_then(|args| args.remove("path")) {
            if name == "browser_read" {
                args["url"] = path;
            } else {
                args["path"] = path;
            }
        }
        self.service.call(name, &args, &self.base, trusted).await
    }

    async fn tool(&self, name: &str, args: Value, trusted: &Value) -> Value {
        self.service.call(name, &args, &self.base, trusted).await
    }

    fn driver(&self, index: usize) -> Arc<Mock> {
        Arc::clone(&self.drivers.lock().unwrap_or_else(PoisonError::into_inner)[index])
    }

    fn last(&self) -> Arc<Mock> {
        let drivers = self.drivers.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(drivers.last().expect("a browser started"))
    }

    fn started(&self) -> usize {
        self.drivers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    fn cookie(&self) -> String {
        self.trusted["cookie"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    fn signed_out(&self, extra: Value) -> Value {
        let mut public = self.trusted.clone();
        if let Some(public) = public.as_object_mut() {
            public.remove("cookie");
        }
        public["sites"] = json!({"allow":["example.com","example.org","refused.test"],"block":[]});
        if let (Value::Object(public), Value::Object(extra)) = (&mut public, extra) {
            public.extend(extra);
        }
        public
    }

    fn read(&self, artifact: &Value) -> Result<Vec<u8>, Fault> {
        read_artifact(
            &self.root.join("private"),
            self.service.limits(),
            &self.base,
            &self.trusted,
            artifact,
        )
    }
}

fn png() -> Vec<u8> {
    super::base64::decode(PNG).expect("fixture")
}

fn output(result: &Value) -> &str {
    result["output"].as_str().unwrap_or_default()
}

fn pair(left: &Value, right: &Value) -> (Value, Value) {
    (left.clone(), right.clone())
}

#[test]
fn script_budget_grows_with_steps_within_bounds() {
    assert_eq!(Service::script_budget(1).as_secs(), 25);
    assert_eq!(Service::script_budget(5).as_secs(), 50);
    assert_eq!(Service::script_budget(20).as_secs(), 120);
}

/// Pins the page scripts' bytes. They began as the Python adapter's; CHECK has since
/// gained selector-scoped quiet waits and MUTATIONS_* are new.
#[test]
fn page_scripts_are_pinned() {
    let mut digest = Sha256::new();
    for script in [
        scripts::READ,
        scripts::TEXTS,
        scripts::MEASURE,
        scripts::ANIMATIONS,
        scripts::CHECK,
        scripts::MUTATIONS_START,
        scripts::MUTATIONS_READ,
        scripts::READY,
        scripts::SCROLL,
        scripts::FOCUS,
        scripts::PERFORMANCE,
        scripts::CENTER,
        scripts::TARGET,
        scripts::CREDENTIAL,
        scripts::SECRET_FIELD,
        scripts::SIGNIN,
        scripts::MASK,
        scripts::UNMASK,
    ] {
        digest.update(script.as_bytes());
    }
    assert_eq!(
        hex::encode(digest.finalize()),
        "bb00b5c4eb6b59b46fd11e2e76061cedc8094e1e591f81ccfdda92be064454c8"
    );
    // The page sees a JavaScript newline escape, not a raw newline in a string literal.
    assert!(scripts::READ.contains("text+=chunk+'\\n';"));
}

#[tokio::test]
async fn optional_action_schema_defaults_preserve_boundaries() {
    let f = fixture();
    let opened = f.call(json!({"action":"navigate","url":"/app"})).await;
    assert_eq!(opened["status"], "success", "{opened}");
    for action in ["read", "screenshot", "close"] {
        let result = f
            .call(json!({"action":action,"path":"","selector":"","text":""}))
            .await;
        assert_eq!(result["status"], "success", "{action} {result}");
    }
    let result = f
        .call(json!({"action":"navigate","path":"/api/v3/auth/me","selector":"","text":null}))
        .await;
    assert_eq!(result["status"], "success", "{result}");
    for args in [
        json!({"action":"screenshot","path":"/app","selector":"","text":""}),
        json!({"action":"read","path":"","selector":"","text":"substantive"}),
        json!({"action":"click","path":"","selector":"","text":""}),
        json!({"action":"navigate","path":"","selector":"","text":""}),
        json!({"action":"close","unknown":""}),
    ] {
        assert_eq!(f.call(args.clone()).await["status"], "error", "{args}");
    }
    let object =
        |value: Value| -> Map<String, Value> { serde_json::from_value(value).expect("object") };
    let mut args = object(json!({"action":"read","selector":null,"url":null,"text":null}));
    assert_eq!(validate_args("browser_read", &mut args).ok(), Some("read"));
    assert_eq!(Value::Object(args), json!({"action":"read"}));
    for sequence in [0, 1] {
        let mut args = object(json!({"action":"read","expected_sequence":sequence}));
        assert!(matches!(
            validate_args("browser_read", &mut args),
            Err(Fault::Rejected(_))
        ));
    }
}

#[tokio::test]
async fn identity_csrf_is_masked_in_read_and_screenshot() {
    let f = fixture();
    f.call(json!({"action":"navigate","url":"/api/v3/auth/me"}))
        .await;
    let csrf = f.driver(0).page().csrf.clone();
    let read = f.call(json!({"action":"read"})).await;
    let text = read["text"].as_str().expect("text");
    assert!(
        !text.contains(&csrf) && !text.contains(&f.cookie()),
        "{text}"
    );
    let shot = f.call(json!({"action":"screenshot"})).await;
    assert_eq!(shot["status"], "success", "{shot}");
    assert_eq!(
        f.driver(0).page().masked,
        Some(vec![json!(f.cookie()), json!(csrf)])
    );
}

#[tokio::test]
async fn login_private_cookie_fixed_origin_and_current_routes() {
    let f = fixture();
    let result = f
        .call(json!({"action":"navigate",
            "url":"/app?tab=agents&agent=shared_default&agentView=abilities"}))
        .await;
    assert_eq!(result["status"], "success", "{result}");
    assert!(!result.to_string().contains(&f.cookie()));
    assert_eq!(result["ready"], true);
    let cookie = f.driver(0).page().cookies[0].clone();
    assert_eq!(cookie["name"], "v3_session");
    assert_eq!(
        pair(&cookie["httpOnly"], &cookie["secure"]),
        (json!(true), json!(true))
    );
    assert!(f
        .root
        .join("private")
        .join(&f.sid)
        .join("owner.json")
        .exists());
    for path in [
        "https://outside.invalid/".to_owned(),
        "//outside.invalid/".into(),
        "file:///etc/passwd".into(),
        // Only this browser's own conversation opens, never another of the same user's.
        "/app?session_id=not-a-session".into(),
        format!("/app?session_id={}", uuid::Uuid::new_v4()),
        "/app?tab=agents&agent=another".into(),
        format!("/api/v3/sessions/{}", uuid::Uuid::new_v4()),
        "/app?tab=account&cookie=x".into(),
    ] {
        let result = f.call(json!({"action":"navigate","path":path})).await;
        assert_eq!(result["status"], "error", "{path}");
    }
    let me = f
        .call(json!({"action":"navigate","path":"/api/v3/auth/me"}))
        .await;
    assert_eq!(me["status"], "success");
}

/// A chat's address has no `#` part, so what the shell drew decides: a computer draws All
/// sessions beside the chat, a phone the chat itself.
#[tokio::test]
async fn a_chat_address_opens_only_where_the_app_shows_the_chat() {
    let open = |route: &'static str, persona: bool| async move {
        let mut f = fixture();
        f.trusted["pages"] = json!({"landing_tab":"session-metrics",
            "app_pages":[{"tab":"session-metrics"},{"tab":"chat"}]});
        if persona {
            f.trusted["pages"]["persona"] = json!(true);
        }
        f.start.lock().unwrap_or_else(PoisonError::into_inner).route = route.into();
        let mut results = Vec::new();
        for path in [
            "/app?tab=chat".to_owned(),
            format!("/agent/basil/chat/{}", f.sid),
        ] {
            let result = f.call(json!({"action":"navigate","path":path})).await;
            let closed = f.last().page().closed;
            results.push((result, closed));
        }
        results
    };
    for (result, closed) in open("/sessions", false).await {
        assert_eq!(result["error_kind"], "browser_page_blocked", "{result}");
        assert!(output(&result).contains("(#sessions)"), "{result}");
        assert!(closed, "the browser closes on a page it may not use");
    }
    for (route, persona) in [("/chat", false), ("/sessions", true)] {
        for (result, closed) in open(route, persona).await {
            assert_eq!(result["status"], "success", "{route} {result}");
            assert!(!closed);
        }
    }
}

#[tokio::test]
async fn current_app_routes_viewport_page_errors_and_named_rejections() {
    let f = fixture();
    f.call(json!({"action":"navigate","url":"/app"})).await;
    for path in [
        "/app?tab=app",
        "/app?tab=builds&job_id=job-1",
        "/app?tab=agents&agent=shared_default&agentView=identity&agentScope=sessions",
        "/app?tab=app&appView=files&path=/notes/today.md",
        "/app?tab=session-metrics",
    ] {
        let result = f.call(json!({"action":"navigate","path":path})).await;
        assert_eq!(result["status"], "success", "{path} {result}");
    }
    for (path, reason) in [
        (
            "/app?tab=app&chat_invite=x",
            "Unsupported app route parameters; allowed: agent, agentScope",
        ),
        (
            "/app?tab=app&embed_auth=x",
            "Unsupported app route parameters",
        ),
        ("/app?tab=Agents%20x", "Unsupported development page"),
        ("/app?agent=another", "Another agent is unavailable"),
    ] {
        let result = f.call(json!({"action":"navigate","path":path})).await;
        assert!(
            output(&result).starts_with(&format!("Private browser request rejected: {reason}")),
            "{path} {result}"
        );
    }
    // A page that drifted outside the routes blocks reads but navigation recovers.
    let driver = f.driver(0);
    driver.page().current_url = format!("{ORIGIN}/app?tab=agents&agent=another");
    let drifted = f.call(json!({"action":"read"})).await;
    assert_eq!(drifted["error_kind"], "browser_page_blocked", "{drifted}");
    assert!(output(&drifted).contains("Another agent is unavailable"));
    assert!(
        driver.page().closed,
        "the browser closes on a page it may not use"
    );
    let back = f
        .call(json!({"action":"navigate","path":"/app?tab=app"}))
        .await;
    assert_eq!(back["status"], "success");
    // The navigation opened a fresh browser.
    let driver = f.last();
    driver.page().cdp.clear();
    let phone = f
        .call(json!({"action":"screen_size","preset":"phone"}))
        .await;
    assert_eq!(
        pair(&phone["width"], &phone["height"]),
        (json!(390), json!(844))
    );
    assert_eq!(phone["navigate_required"], true);
    assert_eq!(
        driver.page().cdp,
        vec![
            (
                "Emulation.setDeviceMetricsOverride".into(),
                json!({"width":390,"height":844,"deviceScaleFactor":1,"mobile":true})
            ),
            (
                "Emulation.setTouchEmulationEnabled".into(),
                json!({"enabled":true})
            )
        ]
    );
    let desktop = f
        .call(json!({"action":"screen_size","preset":"desktop"}))
        .await;
    assert_eq!(desktop["width"], 1280);
    let watch = f
        .call(json!({"action":"screen_size","preset":"watch"}))
        .await;
    assert!(output(&watch).contains("one of phone"));
    let tablet = f
        .call(json!({"action":"screen_size","preset":"tablet"}))
        .await;
    assert_eq!(tablet["width"], 768);
    assert_eq!(
        driver.page().cdp.last().cloned(),
        Some((
            "Emulation.setTouchEmulationEnabled".into(),
            json!({"enabled":true})
        ))
    );
    // The preset is re-applied after navigation and before a screenshot.
    driver.page().cdp.clear();
    f.call(json!({"action":"navigate","path":"/app?tab=app"}))
        .await;
    assert_eq!(driver.page().cdp[0].1["width"], 768);
    driver.page().cdp.clear();
    f.call(json!({"action":"screenshot"})).await;
    assert_eq!(driver.page().cdp[0].1["width"], 768);
    assert_eq!(
        f.call(json!({"action":"screen_size"})).await["status"],
        "error"
    );
    driver.page().log = Some(vec![
        json!({"level":"SEVERE","message":format!("app.js 455 Uncaught TypeError {}", f.cookie())}),
        json!({"level":"INFO","message":"ignored"}),
        json!({"level":"SEVERE","message":"x".repeat(400)}),
    ]);
    let errors = f.call(json!({"action":"read"})).await["page_errors"].clone();
    assert_eq!(errors[0], "app.js 455 Uncaught TypeError [redacted]");
    assert_eq!(errors.as_array().map(Vec::len), Some(2));
    assert_eq!(errors[1].as_str().map(str::len), Some(300));
    assert!(!errors.to_string().contains(&f.cookie()));
    let negative = f.call(json!({"action":"read","offset":-1})).await;
    assert!(output(&negative).contains("whole number"));
    let far = f.call(json!({"action":"read","offset":12000})).await;
    assert_eq!(far["status"], "success");
    let clicked = f.call(json!({"action":"click","selector":"#button"})).await;
    assert_eq!(
        clicked["target"],
        json!({"tag":"input","label":""}),
        "{clicked}"
    );
}

#[tokio::test]
async fn touch_drags_with_trusted_events_and_reports_focus() {
    let f = fixture();
    f.call(json!({"action":"navigate","url":"/app"})).await;
    let desktop = f
        .tool(
            "browser_input",
            json!({"action":"touch","selector":"#button"}),
            &f.trusted,
        )
        .await;
    assert!(output(&desktop).contains("touch screen"), "{desktop}");
    f.call(json!({"action":"screen_size","preset":"phone"}))
        .await;
    let driver = f.driver(0);
    let scrolled = Arc::new(Mutex::new(0));
    {
        let scrolled = Arc::clone(&scrolled);
        driver.on_script(Box::new(move |source, _args| {
            if source.contains("V3_TOUCH_TARGET") {
                let mut left = lock(&scrolled);
                let value = json!({"x":100,"y":700,"scroll_left":*left,"scroll_top":0});
                *left += 80;
                Some(Ok(value))
            } else if source.contains("V3_FOCUS") {
                Some(Ok(
                    json!({"tag":"textarea","id":"chat-input","label":"","secret":false}),
                ))
            } else if source.contains("V3_GESTURE_WATCH") {
                Some(Ok(json!(true)))
            } else if source.contains("V3_GESTURE_READ") {
                Some(Ok(
                    json!({"pointercancel":1,"touchmove":10,"uncancelable":9,"prevented":0}),
                ))
            } else {
                None
            }
        }));
    }
    f.call(json!({"action":"read"})).await;
    let before = driver.page().cdp.len();
    let dragged = f
        .tool(
            "browser_input",
            json!({"action":"touch","selector":"#button","dx":-80}),
            &f.trusted,
        )
        .await;
    assert_eq!(dragged["applied"], true, "{dragged}");
    assert_eq!(dragged["focused"]["id"], "chat-input", "{dragged}");
    assert_eq!(dragged["scroll_after"]["left"], 80, "{dragged}");
    assert_eq!(dragged["gesture"]["owner"], "browser", "{dragged}");
    assert_eq!(dragged["gesture"]["uncancelable_touchmove"], 9, "{dragged}");
    let touches: Vec<String> = driver.page().cdp[before..]
        .iter()
        .filter(|(command, _)| command == "Input.dispatchTouchEvent")
        .map(|(_, params)| params["type"].as_str().unwrap_or("").to_owned())
        .collect();
    assert_eq!(touches.first().map(String::as_str), Some("touchStart"));
    assert_eq!(touches.last().map(String::as_str), Some("touchEnd"));
    assert_eq!(
        touches.iter().filter(|kind| *kind == "touchMove").count(),
        10
    );
    let far = f
        .tool(
            "browser_input",
            json!({"action":"touch","selector":"#button","dx":5000}),
            &f.trusted,
        )
        .await;
    assert!(output(&far).contains("within 2000"), "{far}");
}

#[tokio::test]
async fn wheel_hover_and_pinch_send_trusted_events() {
    let f = fixture();
    f.call(json!({"action":"navigate","url":"/app"})).await;
    let driver = f.driver(0);
    driver.on_script(Box::new(|source, _args| {
        if source.contains("V3_TOUCH_TARGET") {
            Some(Ok(json!({"x":100,"y":700,"scroll_left":0,"scroll_top":0})))
        } else if source.contains("V3_HOVER") {
            Some(Ok(json!({"tag":"button","id":"pop","label":"Details"})))
        } else {
            None
        }
    }));
    f.call(json!({"action":"read"})).await;
    let start = driver.page().cdp.len();
    let wheel = f
        .tool(
            "browser_input",
            json!({"action":"wheel","selector":"#button","dy":-120}),
            &f.trusted,
        )
        .await;
    assert_eq!(wheel["applied"], true, "{wheel}");
    assert_eq!(wheel["delta"]["y"].as_f64(), Some(-120.0), "{wheel}");
    let events: Vec<(String, Value)> = driver.page().cdp[start..].to_vec();
    let wheel_event = events
        .iter()
        .find(|(command, params)| {
            command == "Input.dispatchMouseEvent" && params["type"] == "mouseWheel"
        })
        .expect("a wheel event");
    assert_eq!(wheel_event.1["x"].as_f64(), Some(100.0), "{wheel}");
    assert_eq!(wheel_event.1["y"].as_f64(), Some(700.0), "{wheel}");
    assert_eq!(wheel_event.1["deltaY"].as_f64(), Some(-120.0), "{wheel}");

    f.call(json!({"action":"read"})).await;
    let start = driver.page().cdp.len();
    let hover = f
        .tool(
            "browser_input",
            json!({"action":"hover","selector":"#button"}),
            &f.trusted,
        )
        .await;
    assert_eq!(hover["hovered"]["label"], "Details", "{hover}");
    assert!(
        driver.page().cdp[start..]
            .iter()
            .any(|(command, params)| command == "Input.dispatchMouseEvent"
                && params["type"] == "mouseMoved"),
        "a mouse move reached the page"
    );

    let desktop = f
        .tool(
            "browser_input",
            json!({"action":"pinch","selector":"#button","dx":60}),
            &f.trusted,
        )
        .await;
    assert!(output(&desktop).contains("touch screen"), "{desktop}");
    f.call(json!({"action":"screen_size","preset":"phone"}))
        .await;
    f.call(json!({"action":"read"})).await;
    let start = driver.page().cdp.len();
    let pinch = f
        .tool(
            "browser_input",
            json!({"action":"pinch","selector":"#button","dx":60}),
            &f.trusted,
        )
        .await;
    assert_eq!(pinch["applied"], true, "{pinch}");
    assert_eq!(pinch["spread_before"].as_f64(), Some(40.0), "{pinch}");
    assert_eq!(pinch["spread_after"].as_f64(), Some(160.0), "{pinch}");
    let touches: Vec<(String, Value)> = driver.page().cdp[start..].to_vec();
    let kinds: Vec<&str> = touches
        .iter()
        .filter(|(command, _)| command == "Input.dispatchTouchEvent")
        .map(|(_, params)| params["type"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(kinds.len(), 12, "{kinds:?}");
    assert_eq!(kinds.first().copied(), Some("touchStart"));
    assert_eq!(kinds.last().copied(), Some("touchEnd"));
    let points = |kind: &str, index: usize| -> Value {
        touches
            .iter()
            .filter(|(command, params)| {
                command == "Input.dispatchTouchEvent" && params["type"] == kind
            })
            .map(|(_, params)| params["touchPoints"].clone())
            .nth(index)
            .expect("a touch event")
    };
    let first = points("touchStart", 0);
    assert_eq!(first.as_array().map(Vec::len), Some(2));
    assert_eq!(first[0]["x"].as_f64(), Some(80.0), "{first}");
    assert_eq!(first[1]["x"].as_f64(), Some(120.0), "{first}");
    let last = points("touchMove", 9);
    assert_eq!(last[0]["x"].as_f64(), Some(20.0), "{last}");
    assert_eq!(last[1]["x"].as_f64(), Some(180.0), "{last}");

    let still = f
        .tool(
            "browser_input",
            json!({"action":"wheel","selector":"#button"}),
            &f.trusted,
        )
        .await;
    assert!(output(&still).contains("needs a distance"), "{still}");
}

#[tokio::test]
async fn keyboard_shrinks_the_touch_viewport_from_the_bottom() {
    let f = fixture();
    f.call(json!({"action":"navigate","url":"/app"})).await;
    let desktop = f.call(json!({"action":"keyboard","height":300})).await;
    assert!(output(&desktop).contains("touch screen"), "{desktop}");
    f.call(json!({"action":"screen_size","preset":"phone"}))
        .await;
    let driver = f.driver(0);
    driver.on_script(Box::new(|source, _args| {
        source
            .contains("V3_FOCUS")
            .then(|| Ok(json!({"tag":"textarea","id":"chat-input","label":"","secret":false})))
    }));
    let heights = |from: usize| -> Vec<Value> {
        driver.page().cdp[from..]
            .iter()
            .filter(|(command, _)| command == "Emulation.setDeviceMetricsOverride")
            .map(|(_, params)| params["height"].clone())
            .collect()
    };
    let start = driver.page().cdp.len();
    let open = f.call(json!({"action":"keyboard","height":300})).await;
    assert_eq!(open["keyboard_height"], 300, "{open}");
    assert_eq!(heights(start), vec![json!(544)]);
    let start = driver.page().cdp.len();
    f.call(json!({"action":"keyboard","height":0})).await;
    assert_eq!(heights(start), vec![json!(844)]);
    let tall = f.call(json!({"action":"keyboard","height":700})).await;
    assert!(output(&tall).contains("0 (closed) to 600"), "{tall}");
}

fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

#[tokio::test]
async fn measure_wait_animations_scroll_press_pixels_and_emulate() {
    let f = fixture();
    f.call(json!({"action":"navigate","url":"/app"})).await;
    let driver = f.driver(0);
    let cookie = f.cookie();
    let polls: Arc<Mutex<Vec<Vec<Value>>>> = Arc::default();
    let measured: Arc<Mutex<Vec<Vec<Value>>>> = Arc::default();
    let focus = Arc::new(Mutex::new(
        json!({"tag":"button","id":"next","label":"Next","secret":false}),
    ));
    {
        let (polls, measured, focus, cookie) = (
            Arc::clone(&polls),
            Arc::clone(&measured),
            Arc::clone(&focus),
            cookie.clone(),
        );
        driver.on_script(Box::new(move |source, args| {
            let arg = |index: usize| args.get(index).and_then(Value::as_str).unwrap_or("");
            let label = format!("Save {cookie}");
            Some(Ok(if source.contains("V3_MEASURE") {
                lock(&measured).push(args.to_vec());
                json!({"checks":{"viewport":{"width":390,"height":844},"page_overflow_x":0,
                    "matches":1,"rendered":1,"under_44px":{"count":1,
                    "smallest":[{"label":label,"width":40,"height":32}]},"outside_viewport":0,
                    "content_overflowing":{"count":0,"first":[]}},
                    "elements":[{"tag":"button","label":label,
                    "box":{"x":0,"y":0,"width":40,"height":32}}],"next_offset":null})
            } else if source.contains("V3_CENTER") {
                if arg(0) == "#none" {
                    Value::Null
                } else {
                    json!({"x":20,"y":16})
                }
            } else if source.contains("V3_PERFORMANCE") {
                json!({"time_to_first_byte_ms":80,"first_contentful_paint_ms":420})
            } else if source.contains("V3_ANIMATIONS") {
                json!({"missing":false,"count":1,
                    "animations":[{"type":"CSSTransition","name":"opacity","duration_ms":200}]})
            } else if source.contains("V3_CHECK") {
                let mut polls = lock(&polls);
                polls.push(args.to_vec());
                json!(polls.len() >= 3)
            } else if source.contains("V3_SCROLL") {
                json!({"missing":arg(0) == "#none","scroll_y":args[2]})
            } else if source.contains("V3_FOCUS") {
                lock(&focus).clone()
            } else {
                return None;
            }))
        }));
    }
    let bare = f.call(json!({"action":"measure"})).await;
    assert!(output(&bare).contains("requires a selector"));
    let result = f
        .call(json!({"action":"measure","selector":"button"}))
        .await;
    assert_eq!(result["elements"][0]["box"]["height"], 32, "{result}");
    assert_eq!(result["elements"][0]["label"], "Save [redacted]");
    assert_eq!(
        result["checks"]["under_44px"]["smallest"][0]["label"],
        "Save [redacted]"
    );
    assert_eq!(
        lock(&measured).last().cloned(),
        Some(vec![
            json!("button"),
            json!(20),
            json!(0),
            json!(false),
            json!(0)
        ])
    );
    f.call(json!({"action":"measure","selector":"button","offset":20,"styles":true}))
        .await;
    assert_eq!(
        lock(&measured).last().cloned(),
        Some(vec![
            json!("button"),
            json!(5),
            json!(20),
            json!(true),
            json!(0)
        ])
    );
    let styled = f
        .call(json!({"action":"measure","selector":"button","styles":"yes"}))
        .await;
    assert!(output(&styled).contains("styles must be"));
    let timing = f.call(json!({"action":"performance"})).await;
    assert_eq!(timing["first_contentful_paint_ms"], 420);
    // Pixels: one 1x1 capture per point, decoded from the PNG, under the screenshot masks.
    let one = super::png::tests::one_pixel(&[
        0x78, 0x9c, 0x63, 0x11, 0x32, 0x09, 0xfb, 0x0f, 0x00, 0x02, 0xa8, 0x01, 0xa0,
    ]);
    let encoded = super::base64::encode(&one);
    driver.on_cdp(Box::new(move |command, _| {
        (command == "Page.captureScreenshot").then(|| json!({"data":encoded}))
    }));
    let shot = f
        .call(json!({"action":"pixels","points":[{"x":5,"y":7},{"x":0,"y":0}]}))
        .await;
    let colors: Vec<Value> = shot["pixels"]
        .as_array()
        .expect("pixels")
        .iter()
        .map(|pixel| pixel["color"].clone())
        .collect();
    assert_eq!(colors, vec![json!("#123456"), json!("#123456")], "{shot}");
    let capture = driver
        .page()
        .cdp
        .iter()
        .find(|(command, _)| command == "Page.captureScreenshot")
        .map(|(_, params)| params["clip"].clone());
    assert_eq!(
        capture,
        Some(json!({"x":5,"y":7,"width":1,"height":1,"scale":1}))
    );
    let csrf = driver.page().csrf.clone();
    assert_eq!(driver.page().masked, Some(vec![json!(cookie), json!(csrf)]));
    let centred = f.call(json!({"action":"pixels","selector":"button"})).await;
    assert_eq!(centred["pixels"][0]["x"], 20);
    let missing = f.call(json!({"action":"pixels","selector":"#none"})).await;
    assert!(output(&missing).contains("No rendered element"));
    let outside = f
        .call(json!({"action":"pixels","points":[{"x":-1,"y":0}]}))
        .await;
    assert!(output(&outside).contains("points must be"));
    let nothing = f.call(json!({"action":"pixels"})).await;
    assert!(output(&nothing).contains("points or a selector"));
    let animations = f.call(json!({"action":"animations"})).await;
    assert_eq!(animations["animations"][0]["duration_ms"], 200);
    let visible = f
        .call(json!({"action":"wait_for","condition":"visible"}))
        .await;
    assert!(output(&visible).contains("requires a selector"));
    let long = f
        .call(json!({"action":"wait_for","condition":"quiet","timeout_ms":99999}))
        .await;
    assert!(output(&long).contains("timeout_ms"));
    let forever = f
        .call(json!({"action":"wait_for","condition":"forever"}))
        .await;
    assert!(output(&forever).contains("one of"));
    let waited = f
        .call(json!({"action":"wait_for","condition":"quiet","quiet_ms":200}))
        .await;
    assert_eq!(
        pair(&waited["met"], &waited["last_action"]),
        (json!(true), json!("navigate"))
    );
    assert_eq!(lock(&polls).len(), 3);
    assert!(waited["since_last_action_ms"].is_i64(), "{waited}");
    assert_eq!(
        lock(&polls)[0],
        vec![json!("quiet"), json!(""), json!(""), json!(200)]
    );
    let longest = f
        .call(json!({"action":"wait_for","condition":"quiet","quiet_ms":10000,"timeout_ms":10000}))
        .await;
    assert_eq!(longest["met"], true, "{longest}");
    let too_quiet = f
        .call(json!({"action":"wait_for","condition":"quiet","quiet_ms":10001}))
        .await;
    assert!(output(&too_quiet).contains("quiet_ms"));
    let paused = f.call(json!({"action":"delay","ms":40})).await;
    assert_eq!(paused["status"], json!("success"), "{paused}");
    assert!(
        paused["waited_ms"].as_i64().is_some_and(|ms| ms >= 30),
        "{paused}"
    );
    let defaulted = f.call(json!({"action":"delay"})).await;
    assert!(
        defaulted["waited_ms"].as_i64().is_some_and(|ms| ms >= 250),
        "{defaulted}"
    );
    // A wait needs no page: before the first navigate it only waits, and a read is still refused.
    let fresh = fixture();
    let public = fresh.signed_out(json!({}));
    let first = fresh
        .call_with(json!({"action":"delay","ms":40}), &public)
        .await;
    assert_eq!(first["status"], json!("success"), "{first}");
    fresh.last().page().current_url = "data:,".into();
    let unread = fresh.call_with(json!({"action":"read"}), &public).await;
    assert!(output(&unread).contains("No page is open"), "{unread}");
    let again = fresh
        .call_with(json!({"action":"delay","ms":40}), &public)
        .await;
    assert_eq!(again["status"], json!("success"), "{again}");
    let too_long = f.call(json!({"action":"delay","ms":10001})).await;
    assert!(output(&too_long).contains("ms"), "{too_long}");
    let counted = f
        .call(json!({"action":"mutations","selector":"#chat","duration_ms":100}))
        .await;
    assert_eq!(counted["total"], 3, "{counted}");
    assert_eq!(counted["elements"][0]["tag"], "span");
    let absent = f
        .call(json!({"action":"mutations","selector":"#none","duration_ms":100}))
        .await;
    assert!(output(&absent).contains("does not exist"));
    let endless = f
        .call(json!({"action":"mutations","duration_ms":10001}))
        .await;
    assert!(output(&endless).contains("duration_ms"));
    let none = f.call(json!({"action":"scroll","selector":"#none"})).await;
    assert!(output(&none).contains("does not exist"));
    let still = f.call(json!({"action":"scroll"})).await;
    assert!(output(&still).contains("selector to bring into view"));
    assert_eq!(
        f.call(json!({"action":"scroll","dy":600})).await["scroll_y"],
        600
    );
    let unread = f.call(json!({"action":"press","key":"Tab"})).await;
    assert!(output(&unread).contains("Read the current page"));
    f.call(json!({"action":"read"})).await;
    let letter = f.call(json!({"action":"press","key":"a"})).await;
    assert!(output(&letter).contains("Key must be one of"));
    let pressed = f.call(json!({"action":"press","key":"Tab"})).await;
    assert_eq!(
        pair(&pressed["applied"], &pressed["focused"]["label"]),
        (json!(true), json!("Next")),
        "{pressed}"
    );
    assert_eq!(
        driver.page().typed.last().map(String::as_str),
        Some("\u{e004}")
    );
    let again = f.call(json!({"action":"press","key":"Tab"})).await;
    assert!(output(&again).contains("Read the current page"));
    // A key types nothing, so Enter may submit a password field; its label stays private.
    *lock(&focus) = json!({"tag":"input","id":"pw","label":"secret label","secret":true});
    f.call(json!({"action":"read"})).await;
    let pressed = f.call(json!({"action":"press","key":"Enter"})).await;
    assert_eq!(
        pair(&pressed["applied"], &pressed["target"]["label"]),
        (json!(true), json!(""))
    );
    let sepia = f
        .call(json!({"action":"display_preferences","color_scheme":"sepia"}))
        .await;
    assert!(output(&sepia).contains("color_scheme must be"));
    let empty = f.call(json!({"action":"display_preferences"})).await;
    assert!(output(&empty).contains("needs color_scheme"));
    let emulated = f
        .call(
            json!({"action":"display_preferences","color_scheme":"dark","reduced_motion":"reduce"}),
        )
        .await;
    assert_eq!(
        pair(&emulated["color_scheme"], &emulated["reduced_motion"]),
        (json!("dark"), json!("reduce"))
    );
    assert_eq!(
        driver.page().cdp.last().cloned(),
        Some((
            "Emulation.setEmulatedMedia".into(),
            json!({"features":[{"name":"prefers-color-scheme","value":"dark"},
                {"name":"prefers-reduced-motion","value":"reduce"}]})
        ))
    );
    // Media emulation is re-applied after navigation, like the viewport.
    driver.page().cdp.clear();
    f.call(json!({"action":"navigate","path":"/app?tab=app"}))
        .await;
    assert_eq!(
        driver.page().cdp.last().map(|(command, _)| command.clone()),
        Some("Emulation.setEmulatedMedia".into())
    );
}

#[tokio::test]
async fn signed_out_public_urls_site_policy_guard_and_tool_split() {
    let f = fixture();
    let sites = Sites {
        allow: Vec::new(),
        block: vec!["blocked-by-policy.test".into()],
    };
    let credentialed = format!(
        concat!("https://", "{}:{}", "@example.com/"),
        "name", "value"
    );
    for (url, reason) in [
        ("http://localhost/", "Private and internal"),
        ("https://10.0.0.1/", "Private and internal"),
        (credentialed.as_str(), "user name or password"),
        ("ftp://example.com/", "full http"),
        ("https://example.com:8080/", "ports 80 and 443"),
        ("/app", "full http"),
        ("https://sub.blocked-by-policy.test/", "blocks"),
        ("https://example.com/", "no allowed sites"),
        ("https://dev.webagent.live/app", "no allowed sites"),
        ("https://dev.webagent.live/handover#link", "for the person"),
    ] {
        let result = validate_url(&json!(url), &Scope::SignedOut { sites: &sites }, ORIGIN);
        // A site outside the policy has a kind of its own: retrying never opens it.
        let site = matches!(reason, "blocks" | "no allowed sites");
        assert!(
            match &result {
                Err(Fault::Rejected(message)) => !site && message.contains(reason),
                Err(Fault::Refused { kind, message }) => {
                    site && *kind == SITE_NOT_ALLOWED && message.contains(reason)
                }
                _ => false,
            },
            "{url} {result:?}"
        );
    }
    let allow = Sites {
        allow: vec!["example.com".into()],
        block: Vec::new(),
    };
    let scope = Scope::SignedOut { sites: &allow };
    assert_eq!(
        validate_url(&json!("https://www.example.com/a?b=1"), &scope, ORIGIN).ok(),
        Some("https://www.example.com/a?b=1".into())
    );
    assert!(matches!(
        validate_url(&json!("https://other.test/"), &scope, ORIGIN),
        Err(Fault::Refused { kind, message })
            if kind == SITE_NOT_ALLOWED && message.contains("may only open: example.com")
    ));
    // Any public website, but not a blocked one, a private one or the app's own address.
    let any = Sites {
        allow: vec!["*".into(), "example.com".into()],
        block: vec!["blocked-by-policy.test".into()],
    };
    let scope = Scope::SignedOut { sites: &any };
    for url in ["https://other.test/", "https://www.example.com/"] {
        assert!(validate_url(&json!(url), &scope, ORIGIN).is_ok(), "{url}");
    }
    for (url, reason) in [
        ("https://sub.blocked-by-policy.test/", "blocks"),
        ("https://blocked-by-policy.test./", "blocks"),
        ("https://blocked-by-p%6flicy.test/", "plain letters"),
        ("https://blocked-by-policy\u{3002}test/", "plain letters"),
        ("https://b\u{fc}cher.test/", "plain letters"),
        ("https://dev.webagent.live/app", "own address"),
        ("https://webagent.live/", "own address"),
        ("https://a.dev.webagent.live/", "own address"),
        ("http://10.0.0.1/", "Private"),
        ("http://localhost/", "Private"),
    ] {
        let result = validate_url(&json!(url), &scope, ORIGIN);
        assert!(
            matches!(&result, Err(Fault::Rejected(why) | Fault::Refused { message: why, .. }) if why.contains(reason)),
            "{url} {result:?}"
        );
    }
    let open = f.signed_out(json!({"sites":{"allow":["*","example.com"],"block":[]}}));
    assert!(validate_trusted(&f.base, &open).is_ok());
    let listed = f.call_with(json!({"action":"allowed_sites"}), &open).await;
    assert_eq!(
        (&listed["unrestricted"], &listed["allowed"]),
        (&json!(true), &json!(["example.com"])),
        "{listed}"
    );
    let bad = f.signed_out(json!({"sites":{"allow":["Bad Host"],"block":[]}}));
    assert!(validate_trusted(&f.base, &bad).is_err());
    let bad = f.signed_out(json!({"sites":{"allow":[],"block":["*"]}}));
    assert!(validate_trusted(&f.base, &bad).is_err());
    let public = f.signed_out(json!({"sites":{"allow":["example.com","example.org","refused.test"],"block":["blocked-by-policy.test"]}}));
    lock(&f.start).refuse = Some("refused.test".into());
    let opened = f
        .tool(
            "browser_read",
            json!({"action":"navigate","url":"https://example.com/"}),
            &public,
        )
        .await;
    assert_eq!(opened["status"], "success", "{opened}");
    assert_eq!(
        pair(&opened["app_signed_in"], &opened["url"]),
        (json!(false), json!("https://example.com/"))
    );
    let guard = f.service.egress().await.expect("guard");
    let (origin, launch) = lock(&f.launches)[0].clone();
    assert!(origin.is_none());
    assert_eq!(launch.proxy, Some(guard.port()));
    assert!(f.last().page().cookies.is_empty());
    guard.refused(
        "refused.test",
        "it resolves to a private or internal address",
    );
    let blocked = f
        .tool(
            "browser_read",
            json!({"action":"navigate","url":"https://refused.test/"}),
            &public,
        )
        .await;
    assert!(
        output(&blocked).contains("Blocked: refused.test"),
        "{blocked}"
    );
    assert_eq!(blocked["error_kind"], PAGE_UNREACHABLE, "{blocked}");
    // Only the kind is new: status and text read to the model as before Auto-plus A.
    assert_eq!(blocked["status"], "error", "{blocked}");
    assert!(
        output(&blocked).starts_with("Private browser request rejected: Blocked: refused.test"),
        "{blocked}"
    );
    let read = f
        .tool("browser_read", json!({"action":"read"}), &public)
        .await;
    assert!(output(&read).contains("navigate to another URL"));
    let next = f
        .tool(
            "browser_read",
            json!({"action":"navigate","url":"https://example.com/next"}),
            &public,
        )
        .await;
    assert_eq!(next["status"], "success");
    let read = f
        .tool("browser_read", json!({"action":"read"}), &public)
        .await;
    assert!(read["text"]
        .as_str()
        .is_some_and(|text| text.starts_with("Visible bounded text")));
    let misrouted = f
        .tool(
            "browser_read",
            json!({"action":"click","selector":"#button"}),
            &public,
        )
        .await;
    assert!(output(&misrouted).contains("browser_input"));
    let misrouted = f
        .tool("browser_input", json!({"action":"read"}), &public)
        .await;
    assert!(output(&misrouted).contains("browser_read"));
    let clicked = f
        .tool(
            "browser_input",
            json!({"action":"click","selector":"#button"}),
            &public,
        )
        .await;
    assert_eq!(clicked["status"], "success", "{clicked}");
    let typed = f
        .tool(
            "browser_read",
            json!({"action":"navigate","url":"https://example.com/","signed_in":"yes"}),
            &public,
        )
        .await;
    assert!(output(&typed).contains("signed_in must be"));
    // Signing in replaces the signed-out browser with one locked to the development origin.
    let signed = f.call(json!({"action":"navigate","url":"/app"})).await;
    assert_eq!(signed["status"], "success", "{signed}");
    assert_eq!(signed["app_signed_in"], true);
    let outside = f
        .call(json!({"action":"navigate","url":"https://example.com/"}))
        .await;
    assert!(output(&outside).contains("full address with an /app route"));
    for url in ["/handover", "/api/v3/handover/waiting"] {
        let handover = f.call(json!({"action":"navigate","url":url})).await;
        assert!(output(&handover).contains("for the person"), "{handover}");
    }
}

#[tokio::test]
async fn fresh_read_before_each_input_and_secret_targets_blocked() {
    let f = fixture();
    let status = |value: Value| value["status"].clone();
    assert_eq!(
        status(f.call(json!({"action":"click","selector":"#button"})).await),
        "error"
    );
    let read = f.call(json!({"action":"read"})).await;
    assert_eq!(read["status"], "success");
    assert!(!read["text"]
        .as_str()
        .unwrap_or_default()
        .contains(&f.cookie()));
    assert_eq!(read["fresh_for_input"], true);
    assert_eq!(
        status(f.call(json!({"action":"click","selector":"#button"})).await),
        "success"
    );
    assert_eq!(
        status(
            f.call(json!({"action":"type","selector":"#text","text":"x"}))
                .await
        ),
        "error"
    );
    f.call(json!({"action":"read"})).await;
    assert_eq!(
        status(f.call(json!({"action":"click","selector":"#button"})).await),
        "success"
    );
    f.call(json!({"action":"read"})).await;
    assert_eq!(
        status(
            f.call(json!({"action":"type","selector":"#password","text":"secret"}))
                .await
        ),
        "error"
    );
    f.call(json!({"action":"read"})).await;
    assert_eq!(
        status(
            f.call(json!({"action":"click","selector":"#external"}))
                .await
        ),
        "error"
    );
    f.call(json!({"action":"read"})).await;
    assert_eq!(
        status(
            f.call(json!({"action":"type","selector":"#text","text":"literal"}))
                .await
        ),
        "success"
    );
    assert_eq!(f.driver(0).page().typed, vec!["literal".to_owned()]);
}

#[tokio::test]
async fn input_escape_is_uncertain_not_replayed_and_closes_profile() {
    let f = fixture();
    f.call(json!({"action":"read"})).await;
    f.driver(0).page().escape_on_click = true;
    let result = f.call(json!({"action":"click","selector":"#button"})).await;
    assert_eq!(result["status"], "uncertain", "{result}");
    assert_eq!(f.driver(0).page().clicks, 1);
    assert!(f.driver(0).page().closed);
    // The next call opens a fresh browser.
    f.call(json!({"action":"read"})).await;
    assert_eq!(f.started(), 2);
}

#[tokio::test]
async fn redrawn_target_is_found_again_and_refusals_keep_the_browser() {
    let f = fixture();
    f.call(json!({"action":"read"})).await;
    f.driver(0).page().click_errors = vec!["StaleElementReferenceException"];
    let result = f.call(json!({"action":"click","selector":"#button"})).await;
    assert_eq!(result["status"], "success", "{result}");
    assert_eq!(f.driver(0).page().clicks, 1);
    f.call(json!({"action":"read"})).await;
    f.driver(0).page().click_errors = vec![
        "StaleElementReferenceException",
        "StaleElementReferenceException",
    ];
    let result = f.call(json!({"action":"click","selector":"#button"})).await;
    assert_eq!(result["error_kind"], "browser_invalid_request", "{result}");
    f.call(json!({"action":"read"})).await;
    f.driver(0).page().click_errors = vec!["ElementClickInterceptedException"];
    let result = f.call(json!({"action":"click","selector":"#button"})).await;
    assert_eq!(result["error_kind"], "browser_invalid_request", "{result}");
    assert_eq!(f.driver(0).page().clicks, 1);
    assert!(!f.driver(0).page().closed);
    assert_eq!(f.started(), 1);
}

#[tokio::test]
async fn artifacts_are_real_private_pngs_owner_checked_and_bounded() {
    let f = fixture();
    let shot = f.call(json!({"action":"screenshot"})).await;
    assert_eq!(shot["status"], "success", "{shot}");
    assert_eq!(
        pair(&shot["media_type"], &shot["width"]),
        (json!("image/png"), json!(1))
    );
    assert!(!shot
        .to_string()
        .contains(&f.root.to_string_lossy().into_owned()));
    assert_eq!(f.read(&shot["artifact_id"]).ok(), Some(png()));
    let mut other = f.trusted.clone();
    other["user_id"] = json!("other");
    assert!(read_artifact(
        &f.root.join("private"),
        f.service.limits(),
        &f.base,
        &other,
        &shot["artifact_id"]
    )
    .is_err());
    assert!(matches!(
        f.read(&json!("../secret")),
        Err(Fault::Rejected(_))
    ));
    // A service bounded to 24-byte screenshots refuses the same capture.
    let small = fixture_with(Limits {
        png: 24,
        ..Limits::default()
    });
    assert_eq!(
        small.call(json!({"action":"screenshot"})).await["status"],
        "error"
    );
}

#[tokio::test]
async fn full_screenshot_folder_drops_the_oldest() {
    let f = fixture_with(Limits {
        artifacts: 3,
        ..Limits::default()
    });
    // Another chat's full folder never takes this chat's room.
    let other = f.root.join("private").join("other").join("artifacts");
    std::fs::create_dir_all(&other).expect("other chat");
    std::fs::File::create(other.join("large.png"))
        .and_then(|image| image.set_len(65 * 1024 * 1024))
        .expect("large screenshot");
    let mut shots = Vec::new();
    for _ in 0..5 {
        let shot = f.call(json!({"action":"screenshot"})).await;
        assert_eq!(shot["status"], "success", "{shot}");
        shots.push(shot["artifact_id"].clone());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let folder = f.root.join("private").join(&f.sid).join("artifacts");
    let mut kept: Vec<String> = std::fs::read_dir(&folder)
        .expect("artifacts")
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".json").map(str::to_owned)
        })
        .collect();
    kept.sort();
    let mut expected: Vec<String> = shots[2..]
        .iter()
        .map(|shot| shot.as_str().unwrap_or_default().to_owned())
        .collect();
    expected.sort();
    assert_eq!(kept, expected);
    assert!(matches!(f.read(&shots[0]), Err(Fault::Backend { .. })));
    assert_eq!(f.read(&shots[4]).ok(), Some(png()));
}

#[test]
fn origins_normalize_and_only_https_vault_origins_are_valid() {
    assert_eq!(
        origin_of("https://Example.com:443/a?b"),
        "https://example.com"
    );
    assert_eq!(
        origin_of("http://example.com:8080/"),
        "http://example.com:8080"
    );
    assert_eq!(origin_of("ftp://example.com/"), "");
    assert!(valid_origin(&json!("https://example.com")));
    assert!(!valid_origin(&json!("http://example.com")));
    assert!(!valid_origin(&json!("https://example.com/")));
}

#[test]
fn a_selector_may_not_compare_a_value() {
    for selector in [
        "input[value^=a]",
        "input[ VALUE *= 'x' i]",
        "[data-value=\"a\"]",
        "[*|value=a]",
        r"[v\61lue=a]",
        "[/**/value=a]",
        "a, :is(div, [id='x]'][value$='b'])",
        ":not([value=''])",
        "[/*]*/value^='h']",
        "[\n/*]*/value^='h']",
    ] {
        assert!(compares_value(selector, false), "{selector}");
    }
    for selector in [
        "#password",
        "input[value]",
        "[name='value']",
        "a[href*='value=']",
        r".md\:flex",
        ".value",
        "[id='[value=a]']",
        "[aria-label=\"Set value\"]",
        "/* [value=a] */ b",
        "\\",
    ] {
        assert!(!compares_value(selector, true), "{selector}");
    }
}

#[test]
fn after_a_vault_value_only_plain_attributes_are_compared() {
    for selector in ["[aria-label^=h]", "[placeholder*='h']", "[alt|=h]"] {
        assert!(!compares_value(selector, false), "{selector}");
        assert!(compares_value(selector, true), "{selector}");
    }
    assert!(!compares_value("[aria-label=\"Sign in\"]", true));
    for selector in ["[ng-reflect-model^=h]", "[title^=h]", "[*|data-x|='h']"] {
        assert!(!compares_value(selector, false), "{selector}");
        assert!(compares_value(selector, true), "{selector}");
    }
    assert!(!compares_value("a[HREF $= '/x'], [*|id|=b]", true));
}

#[test]
fn literal_text_holds_no_keys() {
    for text in ["bob\u{e004}x", "bob\tx"] {
        let Value::Object(mut args) = json!({"action":"type","selector":"#user","text":text})
        else {
            unreachable!()
        };
        assert!(validate_args("browser_input", &mut args).is_err());
    }
}

#[tokio::test]
async fn the_app_itself_takes_made_up_codes() {
    let f = fixture();
    f.call(json!({"action":"navigate","url":"/app"})).await;
    f.call(json!({"action":"read"})).await;
    let typed = f
        .call(json!({"action":"type","selector":"#code","text":"123456"}))
        .await;
    assert_eq!(typed["status"], "success", "{typed}");
}

#[tokio::test]
async fn vault_values_go_only_into_sign_in_fields_on_their_site_and_never_come_back() {
    let f = fixture();
    let value = format!("Pa55-{}", "PRIVATE");
    let trusted = f.signed_out(json!({"secrets":{
        "site_password":{"value":value,"origin":"https://example.com"},
        "site_totp":{"value":"GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ","origin":"https://example.com"}}}));
    let read = || f.tool("browser_read", json!({"action":"read"}), &trusted);
    let input = |args: Value| f.tool("browser_input", args, &trusted);
    let opened = f
        .tool(
            "browser_read",
            json!({"action":"navigate","url":"https://example.com/login"}),
            &trusted,
        )
        .await;
    assert_eq!(opened["status"], "success", "{opened}");
    let both =
        input(json!({"action":"type","selector":"#password","text":"x","vault":"site_password"}))
            .await;
    assert!(output(&both).contains("literal text or a vault"));
    let loose = input(json!({"action":"type","selector":"#user","text":"me","totp":true})).await;
    assert!(output(&loose).contains("goes with a vault"));
    read().await;
    let search = input(json!({"action":"type","selector":"#search","vault":"site_password"})).await;
    assert!(output(&search).contains("sign-in field"));
    read().await;
    let missing = input(json!({"action":"type","selector":"#password","vault":"missing"})).await;
    assert!(output(&missing).contains("unavailable"));
    read().await;
    let typed =
        input(json!({"action":"type","selector":"#password","vault":"site_password"})).await;
    assert_eq!(
        pair(&typed["status"], &typed["vault"]),
        (json!("success"), json!("site_password")),
        "{typed}"
    );
    let driver = f.last();
    assert_eq!(driver.page().typed.last(), Some(&value));
    read().await;
    let code =
        input(json!({"action":"type","selector":"#code","vault":"site_totp","totp":true})).await;
    assert_eq!(code["status"], "success", "{code}");
    let last = driver.page().typed.last().cloned().unwrap_or_default();
    assert!(last.len() == 6 && last.bytes().all(|b| b.is_ascii_digit()));
    // Literal text never goes into a code field, and no selector may ask what a field holds.
    read().await;
    let count = driver.page().typed.len();
    let literal = input(json!({"action":"type","selector":"#code","text":"123456"})).await;
    assert!(output(&literal).contains("one-time code"), "{literal}");
    assert_eq!(driver.page().typed.len(), count);
    for (tool, args) in [
        (
            "browser_read",
            json!({"action":"read","selector":"input[value^=a]"}),
        ),
        (
            "browser_read",
            json!({"action":"measure","selector":"#password[value^='P']"}),
        ),
    ] {
        let asked = f.tool(tool, args, &trusted).await;
        assert!(output(&asked).contains("value attribute"), "{asked}");
    }
    read().await;
    let name = input(json!({"action":"type","selector":"#user","text":"me"})).await;
    assert_eq!(name["status"], "success", "{name}");
    // A page that echoes the value anywhere has it scrubbed, in plain and URL-encoded form.
    driver.page().log = Some(vec![
        json!({"level":"SEVERE","message":format!("bad login for {value} / Pa55-PRIVATE")}),
    ]);
    let echoed = read().await;
    assert!(!echoed.to_string().contains(&value));
    assert!(echoed["page_errors"][0]
        .as_str()
        .unwrap_or_default()
        .contains("[redacted]"));
    // Another site never receives it.
    f.tool(
        "browser_read",
        json!({"action":"navigate","url":"https://other.example.org/login"}),
        &trusted,
    )
    .await;
    read().await;
    let elsewhere =
        input(json!({"action":"type","selector":"#password","vault":"site_password"})).await;
    assert!(output(&elsewhere).contains("only for https://example.com"));
    let http = f.signed_out(json!({"secrets":{"x":{"value":"v","origin":"http://example.com"}}}));
    assert!(validate_trusted(&f.base, &http).is_err());
}

/// A password the person saved from the app's browser is typed where the page hides it and nowhere
/// else, by the agent and by the saved steps (docs/browser-sign-ins.md).
#[tokio::test]
async fn a_password_from_the_apps_browser_goes_only_into_a_password_field() {
    let f = fixture();
    let value = format!("Pa55-{}", "PRIVATE");
    let secrets =
        json!({"app_password":{"value":value,"origin":"https://example.com","password_only":true}});
    let trusted = f.signed_out(json!({"secrets":secrets}));
    let open = json!({"action":"navigate","url":"https://example.com/login"});
    f.tool("browser_read", open.clone(), &trusted).await;
    for (selector, typed) in [("#user", false), ("#code", false), ("#password", true)] {
        f.tool("browser_read", json!({"action":"read"}), &trusted)
            .await;
        let args = json!({"action":"type","selector":selector,"vault":"app_password"});
        let done = f.tool("browser_input", args, &trusted).await;
        assert_eq!(done["status"] == "success", typed, "{selector} {done}");
        assert_eq!(f.last().page().typed.contains(&value), typed, "{selector}");
    }
    f.last().page().typed.clear();
    f.last().page().signin = true;
    let mut with = trusted.clone();
    with["site"] = json!({"origin":"https://example.com","cookies":[],
        "login_url":"https://example.com/login",
        "steps":[{"action":"type","selector":"#user","vault":"app_password","totp":false}]});
    let failed = f.tool("browser_read", open, &with).await;
    assert_eq!(failed["error_kind"], "signin_failed", "{failed}");
    assert!(f.last().page().typed.is_empty());
    for odd in [json!(false), json!("yes")] {
        let mut wrong = secrets.clone();
        wrong["app_password"]["password_only"] = odd;
        assert!(validate_trusted(&f.base, &f.signed_out(json!({"secrets":wrong}))).is_err());
    }
}

#[tokio::test]
async fn saved_sign_in_is_kept_restored_and_signs_in_again() {
    let owned = fixture();
    let f = &owned;
    let value = format!("Pa55-{}", "PRIVATE");
    let trusted = f.signed_out(
        json!({"secrets":{"site_password":{"value":value,"origin":"https://example.com"}}}),
    );
    let read = || f.tool("browser_read", json!({"action":"read"}), &trusted);
    let input = |args: Value| f.tool("browser_input", args, &trusted);
    let navigate = |url: &str, site: Option<&Value>| {
        let mut with = trusted.clone();
        if let Some(site) = site {
            with["site"] = site.clone();
        }
        let args = json!({"action":"navigate","url":url});
        async move { f.tool("browser_read", args, &with).await }
    };
    navigate("https://example.com/login", None).await;
    read().await;
    input(json!({"action":"type","selector":"#user","text":"me@example.com"})).await;
    read().await;
    input(json!({"action":"type","selector":"#password","vault":"site_password"})).await;
    read().await;
    input(json!({"action":"click","selector":"#submit"})).await;
    let driver = f.last();
    driver.page().jar = vec![
        json!({"name":"sid","value":"abc","domain":".example.com","path":"/","secure":true,
            "session":true,"expires":-1,"sameSite":"Lax"}),
        json!({"name":"tracker","value":"t","domain":"ads.test","path":"/"}),
    ];
    let wrong = input(json!({"action":"save_login","origin":"https://example.org"})).await;
    assert!(output(&wrong).contains("not on https://example.org"));
    let saved = input(json!({"action":"save_login","origin":"https://example.com"})).await;
    assert_eq!(saved["status"], "success", "{saved}");
    assert_eq!(
        pair(&saved["cookies"], &saved["steps"]),
        (json!(1), json!(3))
    );
    let login = saved["site_login"].clone();
    assert_eq!(
        login["cookies"],
        json!([{"name":"sid","value":"abc","domain":".example.com","path":"/","secure":true,
            "sameSite":"Lax"}])
    );
    assert_eq!(
        login["steps"][1],
        json!({"action":"type","selector":"#password","vault":"site_password","totp":false})
    );
    assert_eq!(login["login_url"], "https://example.com/login");
    assert!(!saved.to_string().contains(&value));
    // Opening another site clears the cookies; opening the saved site loads its own.
    navigate("https://other.example.org/", None).await;
    assert!(driver.page().jar.is_empty());
    let restored = navigate("https://example.com/account", Some(&login)).await;
    assert_eq!(
        pair(&restored["app_signed_in"], &restored["site_login"]),
        (json!(false), json!("restored")),
        "{restored}"
    );
    assert!(restored.get("signed_in").is_none(), "{restored}");
    assert_eq!(json!(driver.page().jar), login["cookies"]);
    // Signed out by the site: the saved steps sign in again, and the new cookies come back
    // for the API to keep.
    navigate("https://other.example.org/", None).await;
    driver.page().typed.clear();
    driver.page().signin_until_typed = Some(value.clone());
    let again = navigate("https://example.com/account", Some(&login)).await;
    assert_eq!(again["status"], "success", "{again}");
    assert_eq!(
        pair(&again["site_login"], &again["url"]),
        (
            json!("signed_in_again"),
            json!("https://example.com/account")
        )
    );
    assert_eq!(
        driver.page().typed,
        vec!["me@example.com".to_owned(), value.clone()]
    );
    assert!(again.get("site_cookies").is_some());
    assert!(!again.to_string().contains(&value));
    // Cookies are for the person's store: one that holds the typed value stays as it is.
    navigate("https://other.example.org/", None).await;
    driver.page().typed.clear();
    let mut named = login.clone();
    let cookie = format!("{}|signature", value.to_lowercase());
    named["cookies"][0]["value"] = json!(cookie);
    let renewed = navigate("https://example.com/account", Some(&named)).await;
    assert_eq!(renewed["site_login"], "signed_in_again", "{renewed}");
    assert_eq!(renewed["site_cookies"][0]["value"], json!(cookie));
    navigate("https://other.example.org/", None).await;
    driver.page().signin_until_typed = None;
    driver.page().signin = true;
    let failed = navigate("https://example.com/account", Some(&login)).await;
    assert_eq!(failed["error_kind"], "signin_failed", "{failed}");
    navigate("https://other.example.org/", None).await;
    let mut no_steps = login.clone();
    no_steps["steps"] = json!([]);
    let expired = navigate("https://example.com/", Some(&no_steps)).await;
    assert_eq!(
        pair(&expired["app_signed_in"], &expired["site_login"]),
        (json!(false), json!("expired")),
        "{expired}"
    );
    // Saved without a session: the steps sign in on the first visit, although the page asks for
    // nothing, and only then.
    navigate("https://other.example.org/", None).await;
    driver.page().signin = false;
    driver.page().typed.clear();
    let mut login_only = login.clone();
    login_only["cookies"] = json!([]);
    for how in ["signed_in_again", "restored"] {
        let visit = navigate("https://example.com/account", Some(&login_only)).await;
        assert_eq!(visit["site_login"], how, "{visit}");
        assert_eq!(driver.page().typed.len(), 2);
    }
    // One that does not sign in is typed once, also after another website was open, and is never
    // called restored, even on a page that asks for nothing.
    navigate("https://other.example.org/", None).await;
    driver.page().typed.clear();
    driver.page().signin = true;
    for asks in [true, false] {
        driver.page().signin = asks;
        let visit = navigate("https://example.com/account", Some(&login_only)).await;
        assert_eq!(visit["error_kind"], "signin_failed", "{visit}");
        assert_eq!(driver.page().typed.len(), 2);
        navigate("https://other.example.org/", None).await;
    }
    // Saved anew, it is tried.
    login_only["login_url"] = json!("https://example.com/login?new");
    let visit = navigate("https://example.com/account", Some(&login_only)).await;
    assert_eq!(visit["site_login"], "signed_in_again", "{visit}");
    assert_eq!(driver.page().typed.len(), 4);
    let signed_in = f
        .call(json!({"action":"save_login","origin":"https://example.com"}))
        .await;
    assert!(output(&signed_in).contains("for external sites"));
}

/// A page that repeats a typed vault value in its own text gives no part of it away (issue 1072).
#[tokio::test]
async fn a_repeated_vault_value_leaves_no_part_in_any_answer() {
    let f = fixture();
    let value = ["Blue", "Horse", "77"].join("-");
    let trusted =
        f.signed_out(json!({"secrets":{"pass":{"value":value,"origin":"https://example.com"}}}));
    f.tool(
        "browser_read",
        json!({"action":"navigate","url":"https://example.com/login"}),
        &trusted,
    )
    .await;
    f.tool("browser_read", json!({"action":"read"}), &trusted)
        .await;
    let typed = json!({"action":"type","selector":"#code","vault":"pass"});
    let typed = f.tool("browser_input", typed, &trusted).await;
    assert_eq!(typed["status"], "success", "{typed}");
    let shown = Arc::new(Mutex::new(true));
    let (page, secret) = (Arc::clone(&shown), value.clone());
    f.last().on_script(Box::new(move |source, args| {
        assert!(
            !json!(args).to_string().contains(&secret),
            "never told to a page"
        );
        source.contains("V3_TEXTS").then(|| {
            let echo = if *lock(&page) { secret.as_str() } else { "" };
            Ok(
                json!({"texts":[[11,"x".repeat(11_990)],[11,echo],[11,"Welcome"]],
                "missing":false,"truncated":false,"matches":1}),
            )
        })
    }));
    for offset in [0, 11_985, 11_992, 11_995, 11_999] {
        let read = json!({"action":"read","offset":offset});
        let read = f.tool("browser_read", read, &trusted).await.to_string();
        for part in ["Blue", "lue-", "Horse", "-77"] {
            assert!(!read.contains(part), "{offset} {part}");
        }
    }
    let wait = |text: &str| {
        let args = json!({"action":"wait_for","condition":"text","text":text,"timeout_ms":100});
        let (f, trusted) = (&f, &trusted);
        async move { f.tool("browser_read", args, trusted).await["met"].clone() }
    };
    for part in ["B", "Blue", "Horse-7", &value] {
        assert_eq!(wait(part).await, false, "{part}");
    }
    assert_eq!(wait("Welcome").await, true);
    let refused = f
        .tool("browser_read", json!({"action":"screenshot"}), &trusted)
        .await;
    assert!(
        output(&refused).contains("shows a typed password"),
        "{refused}"
    );
    *lock(&shown) = false;
    let taken = f
        .tool("browser_read", json!({"action":"screenshot"}), &trusted)
        .await;
    assert_eq!(taken["status"], "success", "{taken}");
}

#[tokio::test]
async fn rotation_expiry_unknown_fields_and_errors_never_echo_cookie() {
    let mut f = fixture();
    f.call(json!({"action":"navigate","url":"/app"})).await;
    let original = f.driver(0);
    f.trusted["cookie"] = json!(uuid::Uuid::new_v4().to_string());
    f.trusted["generation"] = json!("second");
    assert_eq!(f.call(json!({"action":"read"})).await["status"], "success");
    assert!(original.page().closed);
    f.last().page().failure = true;
    let result = f.call(json!({"action":"click","selector":"#button"})).await;
    assert!(!result.to_string().contains(&f.cookie()));
    let evaluate = f
        .call(json!({"action":"evaluate","js":"return document.cookie"}))
        .await;
    assert_eq!(evaluate["status"], "error");
    let foreign = f.call(json!({"action":"read","user_id":"foreign"})).await;
    assert_eq!(foreign["status"], "error");
    f.trusted["expires_at"] = json!(super::now() - 1.0);
    assert_eq!(f.call(json!({"action":"read"})).await["status"], "error");
}

#[tokio::test]
async fn signed_in_navigation_waits_for_boot_and_names_where_it_stopped() {
    let f = fixture_with(Limits {
        ready_ms: 300,
        ..Limits::default()
    });
    assert_eq!(
        f.call(json!({"action":"navigate","url":"/app"})).await["ready"],
        true
    );
    f.last().page().ready = "signed_out".into();
    let result = f
        .call(json!({"action":"navigate","url":"/app?tab=builds"}))
        .await;
    assert_eq!(result["error_kind"], "app_signed_out", "{result}");
    f.last().page().ready = "booting".into();
    let result = f
        .call(json!({"action":"navigate","url":"/app?tab=builds"}))
        .await;
    assert_eq!(result["error_kind"], "app_boot_stalled", "{result}");
    assert!(result.get("page_errors").is_some());
    // API routes are JSON, not the app, so they do not wait for boot.
    let me = f
        .call(json!({"action":"navigate","url":"/api/v3/auth/me"}))
        .await;
    assert!(me.get("ready").is_none(), "{me}");
}

#[tokio::test]
async fn crashed_tab_is_named_and_closed_and_other_failures_name_their_type() {
    let f = fixture();
    f.call(json!({"action":"navigate","url":"/app"})).await;
    let crashed = f.last();
    crashed.page().crash = true;
    let result = f.call(json!({"action":"read"})).await;
    assert_eq!(result["error_kind"], "browser_crashed", "{result}");
    assert!(crashed.page().closed);
    f.call(json!({"action":"navigate","url":"/app"})).await;
    f.last().on_script(Box::new(|source, _| {
        source
            .contains("V3_READ")
            .then(|| Err(Fault::backend("KeyError")))
    }));
    let result = f.call(json!({"action":"read"})).await;
    assert_eq!(result["error_kind"], "browser_backend_failed");
    assert!(output(&result).contains("(KeyError)"));
    assert!(!result.to_string().contains(&f.cookie()));
}

#[tokio::test]
async fn recorder_has_real_bounded_frames_and_cancellation_closes() {
    let f = fixture();
    let start = f
        .service
        .record(&json!({"action":"start"}), &f.base, &f.trusted)
        .await;
    assert_eq!(start["recording"], true, "{start}");
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let stopped = f
        .service
        .record(&json!({"action":"stop"}), &f.base, &f.trusted)
        .await;
    assert_eq!(stopped["recording"], false, "{stopped}");
    assert!(stopped["frames"].as_u64() >= Some(1));
    assert_eq!(
        pair(&stopped["video"], &stopped["format"]),
        (json!(false), json!("bounded_png_frames"))
    );
    assert_eq!(
        f.read(&stopped["artifacts"][0]["artifact_id"]).ok(),
        Some(png())
    );
    let driver = f.last();
    f.service.close_all(&f.base).await;
    assert!(driver.page().closed);
    // Closed: a read opens a new browser.
    f.call(json!({"action":"read"})).await;
    assert_eq!(f.started(), 2);
}

#[tokio::test]
async fn identity_mismatch_and_profile_symlink_fail_closed() {
    let f = fixture();
    lock(&f.start).identity = Some("another-user".into());
    let result = f.call(json!({"action":"navigate","url":"/app"})).await;
    assert_eq!(
        result["error_kind"], "browser_authentication_failed",
        "{result}"
    );
    assert!(f.last().page().closed);
    let folder = f.root.join("private").join(&f.sid).join("chrome");
    let _ = std::fs::remove_dir_all(&folder);
    std::os::unix::fs::symlink(&f.base, &folder).expect("symlink");
    let linked = f.call(json!({"action":"navigate","url":"/app"})).await;
    assert_eq!(linked["status"], "error");
    assert_eq!(std::fs::read_dir(&f.base).expect("workspace").count(), 0);
}

#[tokio::test]
async fn startup_and_authentication_errors_are_distinct_and_scrubbed() {
    let f = fixture();
    lock(&f.start).broken = true;
    let failed = f.call(json!({"action":"navigate","url":"/app"})).await;
    assert_eq!(failed["error_kind"], "browser_startup_failed", "{failed}");
    assert!(!failed.to_string().contains(&f.cookie()));
    {
        let mut start = lock(&f.start);
        start.broken = false;
        start.identity = Some("other".into());
    }
    let failed = f.call(json!({"action":"navigate","url":"/app"})).await;
    assert_eq!(failed["error_kind"], "browser_authentication_failed");
    assert!(f.last().page().closed);
}

/// The session process's frame loop over in-memory pipes.
async fn frames(f: &Fixture, requests: &[Value]) -> (i32, Vec<Value>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (mut to_session, input) = tokio::io::duplex(1 << 20);
    let (output, mut from_session) = tokio::io::duplex(1 << 20);
    let session = tokio::spawn(super::session::serve(input, output, Arc::clone(&f.service)));
    let mut text = String::new();
    for request in requests {
        text.push_str(&request.to_string());
        text.push('\n');
    }
    to_session.write_all(text.as_bytes()).await.expect("send");
    drop(to_session);
    let code = session.await.expect("session");
    let mut replies = String::new();
    from_session
        .read_to_string(&mut replies)
        .await
        .expect("replies");
    let replies = replies
        .lines()
        .map(|line| serde_json::from_str(line).expect("reply is JSON"))
        .collect();
    (code, replies)
}

fn frame(f: &Fixture, tool: &str, arguments: Value, trusted: &Value) -> Value {
    json!({"protocol":1,"invocation_id":"fixture","tool":tool,"arguments":arguments,
        "base":f.base.to_string_lossy(),"trusted":trusted})
}

#[tokio::test]
async fn session_frames_reply_in_order_and_close_ends_the_session() {
    let f = fixture();
    let (code, replies) = frames(
        &f,
        &[
            frame(
                &f,
                "browser_read",
                json!({"action":"navigate","url":"/app"}),
                &f.trusted,
            ),
            frame(
                &f,
                "browser_read",
                json!({"action":"screenshot"}),
                &f.trusted,
            ),
            frame(&f, "close", json!({}), &f.trusted),
            frame(&f, "browser_read", json!({"action":"read"}), &f.trusted),
        ],
    )
    .await;
    assert_eq!(code, 0);
    assert_eq!(replies.len(), 3, "a close ends the session");
    assert_eq!(
        pair(&replies[0]["protocol"], &replies[0]["invocation_id"]),
        (json!(1), json!("fixture"))
    );
    assert_eq!(
        replies[0]["implementation_version"],
        super::IMPLEMENTATION_VERSION
    );
    assert_eq!(replies[0]["result"]["status"], "success", "{}", replies[0]);
    assert_eq!(
        replies[2]["result"],
        json!({"status":"success","closed":true})
    );
    assert!(f.driver(0).page().closed);
}

#[tokio::test]
async fn session_frames_reject_unknown_tools_and_other_owners() {
    let f = fixture();
    let (code, replies) = frames(&f, &[frame(&f, "shell", json!({}), &f.trusted)]).await;
    assert_eq!(
        (code, replies.len()),
        (1, 0),
        "an unknown tool breaks the transport"
    );
    let mut other = f.trusted.clone();
    other["generation"] = json!("second");
    let (code, replies) = frames(
        &f,
        &[
            frame(
                &f,
                "browser_read",
                json!({"action":"navigate","url":"/app"}),
                &f.trusted,
            ),
            frame(&f, "browser_read", json!({"action":"read"}), &other),
        ],
    )
    .await;
    assert_eq!(
        (code, replies.len()),
        (0, 1),
        "another owner ends the session unanswered"
    );
    let mut expired = f.trusted.clone();
    expired["expires_at"] = json!(super::now() - 1.0);
    let (code, _) = frames(
        &f,
        &[frame(
            &f,
            "browser_read",
            json!({"action":"read"}),
            &expired,
        )],
    )
    .await;
    assert_eq!(code, 1);
    let (code, _) = frames(
        &f,
        &[frame(
            &f,
            "administrator_artifact_get",
            json!({"artifact_id":"../x"}),
            &f.trusted,
        )],
    )
    .await;
    assert_eq!(
        code, 1,
        "a refused artifact read breaks the transport, as in Python"
    );
}

#[test]
fn a_test_account_browser_names_its_account_but_the_folder_stays_the_callers() {
    let sid = "2244991a-c2e3-415b-ae5c-054570c91d32";
    let base = Path::new("/workspaces").join(sid);
    let persona = json!({"session_id":sid,"user_id":"admin","agent_id":"shared_default",
        "cookie":"9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d","generation":"g",
        "expires_at":super::now() + 60.0,"allowed_session_ids":[sid],
        "signed_in_as":"test_free",
        "pages":{"landing_tab":"app","app_pages":[{"tab":"*"}],"persona":true}});
    let trusted = validate_trusted(&base, &persona).unwrap();
    assert_eq!(trusted.user_id, "admin");
    assert_eq!(trusted.signed_in_as.as_deref(), Some("test_free"));
    // Refused: naming another account without the persona rules, or without a cookie.
    let mut plain = persona.clone();
    plain["pages"] = json!({"landing_tab":"wiki","app_pages":[{"tab":"wiki"}]});
    assert!(validate_trusted(&base, &plain).is_err());
    let mut signed_out = persona.clone();
    signed_out["cookie"] = Value::Null;
    signed_out["sites"] = json!({"allow":["example.com","example.org","refused.test"],"block":[]});
    signed_out.as_object_mut().unwrap().remove("pages");
    assert!(validate_trusted(&base, &signed_out).is_err());
    let mut bad = persona.clone();
    bad["signed_in_as"] = json!("Not An Id");
    assert!(validate_trusted(&base, &bad).is_err());
    // Without it, as before: the caller is who the browser signs in as.
    let mut ordinary = persona;
    ordinary.as_object_mut().unwrap().remove("signed_in_as");
    assert_eq!(
        validate_trusted(&base, &ordinary).unwrap().signed_in_as,
        None
    );
}

#[test]
fn trusted_authority_rules() {
    let sid = "2244991a-c2e3-415b-ae5c-054570c91d32";
    let base = Path::new("/workspaces").join(sid);
    let good = json!({"session_id":sid,"user_id":"admin","agent_id":"shared_default",
        "cookie":"9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d","generation":"g",
        "expires_at":super::now() + 60.0,"allowed_session_ids":[sid],
        "pages":{"landing_tab":"wiki","app_pages":[{"tab":"wiki"}]}});
    assert!(validate_trusted(&base, &good).is_ok());
    let rejected = |change: &dyn Fn(&mut Value), message: &str| {
        let mut trusted = good.clone();
        change(&mut trusted);
        let result = validate_trusted(&base, &trusted);
        assert!(
            matches!(&result, Err(Fault::Rejected(text)) if text == message),
            "{message}: {result:?}"
        );
    };
    rejected(
        &|t| t["session_id"] = json!(sid.to_uppercase()),
        "Browser session ownership mismatch",
    );
    rejected(&|t| t["user_id"] = json!("Admin"), "Invalid trusted caller");
    rejected(&|t| t["agent_id"] = json!(""), "Invalid trusted agent");
    rejected(
        &|t| t["cookie"] = json!("x"),
        "Invalid trusted authentication",
    );
    rejected(
        &|t| t["generation"] = json!(""),
        "Invalid trusted generation",
    );
    // Signed in, the page rules are required and checked as the live file is.
    rejected(
        &|t| {
            if let Some(t) = t.as_object_mut() {
                t.remove("pages");
            }
        },
        "Invalid trusted page rules",
    );
    rejected(
        &|t| t["pages"] = json!({"landing_tab":"builds","app_pages":[{"tab":"wiki"}]}),
        "Invalid trusted page rules",
    );
    rejected(
        &|t| t["expires_at"] = json!(super::now() + 700.0),
        "Browser authorization expired or exceeds lease",
    );
    rejected(
        &|t| t["expires_at"] = json!(true),
        "Browser authorization expired or exceeds lease",
    );
    rejected(
        &|t| t["allowed_session_ids"] = json!([sid, sid]),
        "Browser routes require the current session",
    );
    rejected(
        &|t| t["secrets"] = Value::Null,
        "Invalid trusted vault values",
    );
    rejected(
        &|t| {
            t["site"] = json!({"origin":"https://example.com","cookies":[],"steps":[],
                "login_url":"https://example.com/"});
        },
        "Invalid trusted site sign-in",
    );
    rejected(
        &|t| {
            if let Some(t) = t.as_object_mut() {
                t.remove("cookie");
            }
        },
        "Invalid trusted site policy",
    );
    assert!(matches!(
        validate_trusted(&base, &json!([])),
        Err(Fault::Rejected(text)) if text == "Trusted browser authorization required"
    ));
}

#[test]
fn private_directories_are_owner_bound() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let sid = uuid::Uuid::new_v4().to_string();
    let first = super::service::directory(dir.path(), &sid, "admin").expect("created");
    assert!(first.join("owner.json").exists() && first.join("artifacts").is_dir());
    assert!(matches!(
        super::service::directory(dir.path(), &sid, "someone"),
        Err(Fault::Rejected(text)) if text == "Private browser belongs to another caller"
    ));
}

#[tokio::test]
async fn script_runs_steps_and_returns_only_marked_screenshots() {
    let f = fixture();
    let script = f
        .tool(
            "browser_read",
            json!({"action":"script","steps":[
                {"action":"navigate","url":"/api/v3/auth/me"},
                {"action":"read"},
                {"action":"read","screenshot":true,"label":"Option A · phone"}]}),
            &f.trusted,
        )
        .await;
    assert_eq!(script["status"], "success", "{script}");
    assert_eq!(script["steps"].as_array().map(Vec::len), Some(3));
    assert_eq!(
        script["artifacts"].as_array().map(Vec::len),
        Some(1),
        "{script}"
    );
    assert_eq!(script["steps"][2]["screenshot"], 0);
    assert_eq!(script["artifacts"][0]["label"], "Option A · phone");
    assert!(script["steps"][1].get("session_id").is_none());
    // Input steps need browser_input; a bad step stops the script before it runs.
    let refused = f
        .tool(
            "browser_read",
            json!({"action":"script","steps":[{"action":"click","selector":"button"}]}),
            &f.trusted,
        )
        .await;
    assert_eq!(
        refused["error_kind"], "browser_invalid_request",
        "{refused}"
    );
    let empty = f
        .tool(
            "browser_read",
            json!({"action":"script","steps":[]}),
            &f.trusted,
        )
        .await;
    assert_eq!(empty["error_kind"], "browser_invalid_request");
    // A failed step stops the script and reports which one.
    let failed = f
        .tool(
            "browser_read",
            json!({"action":"script","steps":[
                {"action":"read"},
                {"action":"navigate","url":"/api/v3/admin/secrets"},
                {"action":"read"}]}),
            &f.trusted,
        )
        .await;
    assert_eq!(failed["failed_step"], 1, "{failed}");
    assert_eq!(failed["steps"].as_array().map(Vec::len), Some(1));
}

#[tokio::test]
async fn input_script_reads_its_target_before_clicking() {
    let f = fixture();
    let script = f
        .tool(
            "browser_input",
            json!({"action":"script","steps":[
                {"action":"navigate","url":"/api/v3/auth/me"},
                {"action":"click","selector":"#button"}]}),
            &f.trusted,
        )
        .await;
    assert_eq!(script["status"], "success", "{script}");
    assert_eq!(script["steps"][1]["action"], "click");
}

#[tokio::test]
async fn scroll_keeps_a_fresh_read_and_a_missing_target_is_named() {
    let f = fixture();
    f.call(json!({"action":"navigate","url":"/app"})).await;
    f.driver(0).on_script(Box::new(|source, args| {
        let arg = |index: usize| args.get(index).and_then(Value::as_str).unwrap_or("");
        Some(Ok(if source.contains("V3_SCROLL") {
            json!({"missing":false,"scroll_y":0})
        } else if source.contains("V3_READ") {
            json!({"text":"","missing":arg(0) == "#gone","truncated":false})
        } else {
            return None;
        }))
    }));
    // Scrolling is not a page-changing input, so the read still covers the click.
    f.call(json!({"action":"read","selector":"#button"})).await;
    let scrolled = f.call(json!({"action":"scroll","dy":200})).await;
    assert_eq!(scrolled["status"], "success", "{scrolled}");
    let clicked = f.call(json!({"action":"click","selector":"#button"})).await;
    assert_eq!(clicked["status"], "success", "{clicked}");
    // A click on a selector the last read did not find names the missing target.
    f.call(json!({"action":"read","selector":"#gone"})).await;
    let missing = f.call(json!({"action":"click","selector":"#gone"})).await;
    assert!(output(&missing).contains("`#gone` not found"), "{missing}");
    // The script's automatic read reports the same.
    let script = f
        .tool(
            "browser_input",
            json!({"action":"script","steps":[{"action":"click","selector":"#gone"}]}),
            &f.trusted,
        )
        .await;
    assert!(output(&script).contains("`#gone` not found"), "{script}");
    // Still named when the app rewrites its URL between the automatic read and the click.
    let driver = f.driver(0);
    f.driver(0).on_script(Box::new(move |source, args| {
        if !source.contains("V3_READ") {
            return None;
        }
        driver.page().current_url = format!("{ORIGIN}/app?moved=1");
        let gone = args.first().and_then(Value::as_str) == Some("#gone");
        Some(Ok(json!({"text":"","missing":gone,"truncated":false})))
    }));
    let moved = f
        .tool(
            "browser_input",
            json!({"action":"script","steps":[{"action":"click","selector":"#gone"}]}),
            &f.trusted,
        )
        .await;
    assert_eq!(moved["status"], "error", "{moved}");
    assert!(output(&moved).contains("`#gone` not found"), "{moved}");
}

#[tokio::test]
async fn uncertain_input_says_to_start_with_navigate() {
    let f = fixture();
    f.call(json!({"action":"read"})).await;
    f.driver(0).page().escape_on_click = true;
    let result = f.call(json!({"action":"click","selector":"#button"})).await;
    assert_eq!(result["status"], "uncertain", "{result}");
    assert!(output(&result).contains("start the next call or script with navigate"));
}

/// Rules like the shipped `browser-pages.json`, plus Wiki: agent settings, Administrator,
/// Builds and Host Admin pages never open, by navigation, link or the app's own routing.
#[tokio::test]
async fn app_pages_outside_the_rules_are_refused_and_close_the_browser() {
    let mut f = fixture();
    f.trusted["pages"] = json!({"landing_tab":"session-metrics",
        "app_pages":[{"tab":"session-metrics"},{"tab":"wiki"}]});
    let landed = f.call(json!({"action":"navigate","url":"/app"})).await;
    assert_eq!(landed["status"], "success", "{landed}");
    assert!(
        f.driver(0)
            .page()
            .current_url
            .contains("tab=session-metrics"),
        "a bare /app opens the landing tab"
    );
    for path in [
        "/app?tab=agents&agent=shared_default&agentView=abilities",
        "/app?tab=agents&agent=shared_default&agentView=agent-models",
        "/app?tab=agents&agent=shared_default&agentView=config",
        "/app?tab=agents&agent=shared_default",
        "/app?tab=app&appView=settings",
        "/app?tab=app&appView=users",
        "/app?tab=account",
        "/app?tab=builds",
        "/app?tab=host-admin",
        "/app?tab=notifications",
    ] {
        let refused = f.call(json!({"action":"navigate","url":path})).await;
        assert_eq!(
            refused["error_kind"], "browser_invalid_request",
            "{path} {refused}"
        );
        assert!(
            output(&refused).contains(super::rules::PAGE_BLOCKED),
            "{path} {refused}"
        );
    }
    assert_eq!(f.started(), 1, "a refused navigation starts nothing");
    let wiki = f
        .call(json!({"action":"navigate","url":"/app?tab=wiki&article=a"}))
        .await;
    assert_eq!(wiki["status"], "success", "{wiki}");
    // A link to a blocked page is refused before the click.
    let driver = f.driver(0);
    driver.on_script(Box::new(|source, _| {
        source.contains("V3_TARGET").then(|| {
            Ok(json!({"allowed":true,"secret":false,"credential":false,"tag":"a","label":"Abilities",
                "href":format!("{ORIGIN}/app?tab=agents&agent=shared_default&agentView=abilities")}))
        })
    }));
    f.call(json!({"action":"read"})).await;
    let link = f.call(json!({"action":"click","selector":"#button"})).await;
    assert!(output(&link).contains(super::rules::PAGE_BLOCKED), "{link}");
    assert_eq!(driver.page().clicks, 0);
    // A button whose app routing reaches a blocked page closes the browser after the click.
    *driver.script.lock().unwrap_or_else(PoisonError::into_inner) = None;
    driver.page().click_url = Some(format!(
        "{ORIGIN}/app?tab=agents&agent=shared_default&agentView=abilities&session_id={}",
        f.sid
    ));
    f.call(json!({"action":"read"})).await;
    let routed = f.call(json!({"action":"click","selector":"#button"})).await;
    assert_eq!(routed["error_kind"], "browser_page_blocked", "{routed}");
    assert!(driver.page().closed);
    // A fresh browser opens again on an allowed page.
    let again = f.call(json!({"action":"navigate","url":"/app"})).await;
    assert_eq!(again["status"], "success", "{again}");
    assert_eq!(f.started(), 2);
}

/// Signed out, the app's own address is refused even when allowed, so no typed credential
/// signs a browser in.
#[tokio::test]
async fn signed_out_browsers_never_open_the_app() {
    let f = fixture();
    let public = f.signed_out(json!({"sites":{"allow":["dev.webagent.live"],"block":[]}}));
    for url in [
        format!("{ORIGIN}/"),
        format!("{ORIGIN}/app?tab=agents"),
        "https://DEV.webagent.live/setup.html".to_owned(),
    ] {
        let refused = f
            .call_with(json!({"action":"navigate","url":url}), &public)
            .await;
        assert!(
            output(&refused).contains(super::rules::APP_SIGNED_OUT),
            "{url} {refused}"
        );
    }
    assert_eq!(f.started(), 0);
}

const PREVIEW: &str = "https://previews.example.net";

impl Fixture {
    /// The authority of a browser locked to one preview; `pass` only for the call opening it.
    fn preview(&self, look: &str, pass: Option<&str>) -> Value {
        let mut preview = json!({"origin":PREVIEW,"look":look});
        if let Some(pass) = pass {
            preview["link"] = json!(format!("{PREVIEW}/open?pass={pass}"));
        }
        self.signed_out(json!({"sites":{"allow":[],"block":[]},"preview":preview}))
    }

    async fn look(&self, look: &str) -> Value {
        let trusted = self.preview(look, Some("good0123"));
        let args = json!({"action":"preview","variant":"option-a"});
        self.call_with(args, &trusted).await
    }
}

#[tokio::test]
async fn each_preview_gets_a_fresh_browser_that_reaches_only_the_preview() {
    let f = fixture();
    let (first, second) = (
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
    );
    let opened = f.look(&first).await;
    assert_eq!(opened["status"], "success", "{opened}");
    assert_eq!(opened["url"], "/app?tab=agents");
    assert_eq!(opened["app_signed_in"], false);
    assert_eq!(opened["ready"], true);
    let text = opened.to_string();
    assert!(
        !text.contains("good0123") && !text.contains(PREVIEW),
        "{text}"
    );
    // Signed out: no sign-in is set, and every connection goes through the locked guard.
    assert!(f.last().page().cookies.is_empty());
    let guard = f.service.egress().await.expect("guard");
    assert_eq!(lock(&f.launches)[0].1.proxy, Some(guard.port()));
    assert!(guard.admits("previews.example.net"));
    assert!(!guard.admits("dev.webagent.live") && !guard.admits("example.com"));
    // The next calls stay on it, without a link.
    let read = f
        .call_with(json!({"action":"read"}), &f.preview(&first, None))
        .await;
    assert_eq!(read["status"], "success", "{read}");
    assert_eq!(read["url"], "/app?tab=agents");
    assert_eq!(f.started(), 1);
    let clicked = f
        .call_with(
            json!({"action":"click","selector":"#button"}),
            &f.preview(&first, None),
        )
        .await;
    assert_eq!(clicked["status"], "success", "{clicked}");
    // Another look never shares the first one's browser, and a site afterwards shares neither.
    assert_eq!(f.look(&second).await["status"], "success");
    assert_eq!(f.started(), 2);
    assert!(f.driver(0).page().closed);
    let site = f
        .call_with(
            json!({"action":"navigate","url":"https://example.com/"}),
            &f.signed_out(json!({})),
        )
        .await;
    assert_eq!(site["status"], "success", "{site}");
    assert!(f.driver(1).page().closed);
    assert!(guard.admits("example.com"));
}

#[tokio::test]
async fn a_preview_page_that_moves_away_closes_the_browser_and_shows_nothing() {
    let look = uuid::Uuid::new_v4().to_string();
    // It moved between two calls.
    let f = fixture();
    f.look(&look).await;
    f.last().page().current_url = format!("{ORIGIN}/app");
    let read = f
        .call_with(json!({"action":"read"}), &f.preview(&look, None))
        .await;
    assert_eq!(read["error_kind"], "browser_page_blocked", "{read}");
    assert!(f.last().page().closed);
    let after = f
        .call_with(json!({"action":"read"}), &f.preview(&look, None))
        .await;
    assert!(output(&after).contains("No preview is open"), "{after}");
    // It moves while it is being read: what was read is withheld.
    let f = fixture();
    f.look(&look).await;
    let mock = f.last();
    let page = Arc::clone(&mock);
    mock.on_script(Box::new(move |source, _| {
        source.contains("V3_READ").then(|| {
            page.page().current_url = format!("{ORIGIN}/app");
            Ok(json!({"text":"words from elsewhere","missing":false,"truncated":false}))
        })
    }));
    let read = f
        .call_with(json!({"action":"read"}), &f.preview(&look, None))
        .await;
    assert_eq!(read["error_kind"], "browser_page_blocked", "{read}");
    assert!(!read.to_string().contains("elsewhere"));
    assert!(mock.page().closed);
    // A click takes it there.
    let f = fixture();
    f.look(&look).await;
    f.call_with(json!({"action":"read"}), &f.preview(&look, None))
        .await;
    f.last().page().click_url = Some(format!("{ORIGIN}/app"));
    let clicked = f
        .call_with(
            json!({"action":"click","selector":"#button"}),
            &f.preview(&look, None),
        )
        .await;
    assert_eq!(clicked["error_kind"], "browser_page_blocked", "{clicked}");
    assert!(f.last().page().closed);
}

#[tokio::test]
async fn a_preview_takes_no_keys_no_other_address_and_no_used_pass() {
    let f = fixture();
    let look = uuid::Uuid::new_v4().to_string();
    let args = json!({"action":"preview","variant":"option-a"});
    // Without a link of its own, for example as a script step, nothing starts.
    for trusted in [f.preview(&look, None), f.signed_out(json!({}))] {
        let refused = f.call_with(args.clone(), &trusted).await;
        assert!(output(&refused).contains("not a script step"), "{refused}");
        let script = json!({"action":"script","steps":[args]});
        let refused = f.call_with(script, &trusted).await;
        assert!(output(&refused).contains("not a script step"), "{refused}");
    }
    assert_eq!(f.started(), 0);
    f.look(&look).await;
    f.call_with(json!({"action":"read"}), &f.preview(&look, None))
        .await;
    for (args, reason) in [
        (
            json!({"action":"type","selector":"#password","vault":"site_password"}),
            "Saved keys",
        ),
        (
            json!({"action":"save_login","origin":PREVIEW}),
            "Saved keys",
        ),
        (
            json!({"action":"click","selector":"#external"}),
            "leaves the preview",
        ),
        (
            json!({"action":"navigate","url":"https://example.com/"}),
            "is not allowed",
        ),
    ] {
        let refused = f.call_with(args, &f.preview(&look, None)).await;
        assert_eq!(refused["status"], "error", "{refused}");
        assert!(output(&refused).contains(reason), "{refused}");
    }
    // An app sign-in, a saved key or a foreign link never comes with a preview.
    let good = f.preview(&look, Some("good0123"));
    assert!(validate_trusted(&f.base, &good).is_ok());
    let foreign = json!({"origin":PREVIEW,"look":look,"link":"https://example.com/open?pass=x"});
    for (key, value) in [
        ("cookie", f.trusted["cookie"].clone()),
        (
            "secrets",
            json!({"k":{"value":"v","origin":"https://example.com"}}),
        ),
        ("preview", foreign),
        ("preview", json!({"origin":PREVIEW,"look":"x"})),
    ] {
        let mut bad = good.clone();
        bad[key] = value;
        assert!(validate_trusted(&f.base, &bad).is_err(), "{key}");
    }
    // A pass that no longer works says so and is not repeated.
    let used = f.preview(&uuid::Uuid::new_v4().to_string(), Some("used0123"));
    let ended = f.call_with(args, &used).await;
    assert!(output(&ended).contains("The preview has ended"), "{ended}");
    assert!(!ended.to_string().contains("used0123"));
}

#[tokio::test]
async fn a_recording_never_replaces_the_page_opened_after_it() {
    let f = fixture();
    let look = uuid::Uuid::new_v4().to_string();
    let site = f.signed_out(json!({}));
    let navigate = json!({"action":"navigate","url":"https://example.com/"});
    f.call_with(navigate.clone(), &site).await;
    let start = json!({"action":"start"});
    let started = f.service.record(&start, &f.base, &site).await;
    assert_eq!(started["recording"], true, "{started}");
    // The preview opened over a recorded site stays, and so does a site over a recorded preview.
    f.look(&look).await;
    tokio::time::sleep(Duration::from_millis(1800)).await;
    let preview = f.preview(&look, None);
    let read = f.call_with(json!({"action":"read"}), &preview).await;
    assert_eq!(read["status"], "success", "{read}");
    assert_eq!(f.started(), 2);
    let started = f.service.record(&start, &f.base, &preview).await;
    assert_eq!(started["recording"], true, "{started}");
    f.call_with(navigate, &site).await;
    tokio::time::sleep(Duration::from_millis(1800)).await;
    let read = f.call_with(json!({"action":"read"}), &site).await;
    assert_eq!(read["status"], "success", "{read}");
    assert_eq!(f.started(), 3);
}

#[tokio::test]
async fn a_preview_opens_at_the_screen_size_set_before_it() {
    let f = fixture();
    let look = uuid::Uuid::new_v4().to_string();
    let size = json!({"action":"screen_size","preset":"phone"});
    let set = f.call_with(size, &f.signed_out(json!({}))).await;
    assert_eq!(set["status"], "success", "{set}");
    f.look(&look).await;
    assert_eq!(f.started(), 2);
    let sizes = f.last().page().cdp.clone();
    assert!(
        sizes.iter().any(|(command, size)| {
            command == "Emulation.setDeviceMetricsOverride" && size["width"] == 390
        }),
        "{sizes:?}"
    );
}
