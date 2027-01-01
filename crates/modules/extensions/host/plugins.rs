//! Ability plugins that call back into the app through declared host requests
//! (`requests_v1`, see `webagent_extensions::requests`). Dev builds run each call in the
//! plugin's own process from the published release, under the engine sandbox; stable
//! builds (`stable-abilities`) link the plugin. Either way a host request must be declared
//! in the plugin's `plugin.json`, and it runs as the chatting user with that user's
//! permissions.
use crate::store::StoreRootExt;
use crate::tools::native::orchestration;
use crate::{ability_controls, digest, modules, now, shared_chat, tools, App};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use tokio_util::sync::CancellationToken;
use webagent_abilities::package::RequestsPlugin;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_extensions::plugin::Request;
use webagent_extensions::providers::{self, Method, ProviderCall, Providers};
use webagent_extensions::requests::{self, Declaration, Kind, ReviewAction, SkillAction};

/// Longest a plugin call may run, host requests included.
const CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
const MAX_WATCH_PROMPT: usize = 16_000;
const MAX_WATCH_SECONDS: u64 = 30 * 86_400;
/// Largest provider reply returned to a plugin.
const MAX_PROVIDER_BODY: usize = 1024 * 1024;

/// One tool call routed to a plugin. `ability` is its `Group/ability_id` folder.
pub(crate) struct Call<'a> {
    pub app: &'a App,
    pub sid: &'a str,
    pub run_id: &'a str,
    pub generation: &'a str,
    pub pending: &'a str,
    pub name: &'a str,
    pub args: &'a Value,
    pub cancel: CancellationToken,
    pub ability: &'static str,
}

/// The abilities folder of the release this process runs.
fn abilities_root() -> PathBuf {
    crate::live_assets::published_root()
        .map(|root| root.join("abilities"))
        .unwrap_or_else(|| {
            std::env::var_os("V3_ABILITIES_ROOT").map_or_else(
                || webagent_configuration::paths::app().join("abilities"),
                PathBuf::from,
            )
        })
}

/// Authorize and run one plugin tool call.
pub(crate) async fn execute(call: Call<'_>) -> Result<Value> {
    let Call {
        app,
        sid,
        run_id,
        generation,
        pending,
        name,
        args,
        ..
    } = call;
    tools::core_authority::enter(
        app,
        sid,
        run_id,
        generation,
        pending,
        name,
        args,
        &call.cancel,
    )
    .await?;
    let id = call.ability.rsplit('/').next().unwrap_or(call.ability);
    let root = abilities_root().join(call.ability);
    let folders = webagent_abilities::tool_definitions::folder_names(&root).unwrap_or_default();
    let plugin = RequestsPlugin::load(&root, id, &folders)?;
    if !plugin.tools.iter().any(|tool| tool == name) {
        return Err(anyhow!("Tool is not served by its plugin"));
    }
    let actor = shared_chat::actor(app).to_owned();
    let request_id = digest(&json!([actor, sid, run_id, pending]));
    let context = json!({"request_id": request_id, "now_ms": now().saturating_mul(1000)});
    let host = Host {
        call: &call,
        ability: id,
        actor: &actor,
        request_id: &request_id,
        declared: &plugin.requests,
        providers: &plugin.providers,
    };
    let output = tokio::time::timeout(CALL_TIMEOUT, run(&plugin, id, &host, &context))
        .await
        .map_err(|_| anyhow!("Plugin call timed out"))??;
    // A plugin reports a tool failure as an error output carrying its code and hint.
    if output["status"] == "error" {
        return Ok(output);
    }
    // A result the app built for the plugin (a `Review` request) passes through whole, so
    // its denied or rejected status reaches the engine unchanged.
    if let Some(result) = output
        .get("tool_result")
        .filter(|result| result["status"].is_string())
    {
        return Ok(result.clone());
    }
    Ok(json!({"status": "success", "output": output}))
}

/// Dev: the plugin's own process from the published release, in the engine sandbox.
#[cfg(not(feature = "stable-abilities"))]
async fn run(
    plugin: &RequestsPlugin,
    _id: &str,
    host: &Host<'_>,
    context: &Value,
) -> Result<Value> {
    spawn(plugin, host, context).await
}

/// One call in the plugin's own process from the published release, in the engine sandbox.
async fn spawn(plugin: &RequestsPlugin, host: &Host<'_>, context: &Value) -> Result<Value> {
    let executable =
        plugin.executable(&webagent_configuration::paths::app().join("assets/artifacts"))?;
    let sandbox = crate::engine_sandbox::prepare(&executable)?;
    let mut command = std::process::Command::new(&executable);
    // SAFETY: `prepare` built every rule in the parent; the closure only applies that
    // Landlock/seccomp/descriptor fence and allocates nothing between fork and exec.
    #[cfg(unix)]
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(&mut command, move || sandbox.apply());
    }
    #[cfg(not(unix))]
    let _ = sandbox;
    let mut child = tokio::process::Command::from(command)
        .current_dir("/")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let input = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("Plugin input unavailable"))?;
    let output = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("Plugin output unavailable"))?;
    let tool = host.call.name;
    let result = webagent_extensions::plugin::drive(
        tokio::io::BufReader::new(output),
        input,
        tool,
        host.call.args,
        context,
        |request| host.answer(request),
    )
    .await;
    let _ = child.kill().await;
    let _ = child.wait().await;
    result.map_err(|error| anyhow!("{error}"))
}

/// Stable: linked plugins run in this binary; the rest (the optional Administrator pack)
/// run as in dev.
#[cfg(feature = "stable-abilities")]
async fn run(plugin: &RequestsPlugin, id: &str, host: &Host<'_>, context: &Value) -> Result<Value> {
    let now_ms = context["now_ms"].as_u64().unwrap_or_default();
    match id {
        "agent_management" => {
            let call = webagent_agent_management::Call {
                tool: host.call.name,
                arguments: host.call.args,
                request_id: host.request_id,
                now_ms,
            };
            webagent_agent_management::call(&Linked(host), call)
                .await
                .map_err(|error| anyhow!(error))
        }
        "web_search" => {
            let call = webagent_web_search::Call {
                tool: host.call.name,
                arguments: host.call.args,
                request_id: host.request_id,
                now_ms,
            };
            webagent_web_search::call(&Linked(host), call)
                .await
                .map_err(|error| anyhow!(error))
        }
        "widget_control" => {
            let call = webagent_widget_control::Call {
                tool: host.call.name,
                arguments: host.call.args,
                request_id: host.request_id,
                now_ms,
            };
            webagent_widget_control::call(&Linked(host), call)
                .await
                .map_err(|error| anyhow!(error))
        }
        _ => spawn(plugin, host, context).await,
    }
}

#[cfg(feature = "stable-abilities")]
struct Linked<'a, 'b>(&'a Host<'b>);

#[cfg(feature = "stable-abilities")]
impl webagent_agent_management::Host for Linked<'_, '_> {
    fn request(
        &self,
        name: &str,
        params: Value,
        body: Value,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send {
        self.0.answer(Request {
            name: name.to_owned(),
            params,
            body,
        })
    }
}

#[cfg(feature = "stable-abilities")]
impl webagent_widget_control::Host for Linked<'_, '_> {
    fn request(
        &self,
        name: &str,
        params: Value,
        body: Value,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send {
        self.0.answer(Request {
            name: name.to_owned(),
            params,
            body,
        })
    }
}

#[cfg(feature = "stable-abilities")]
impl webagent_web_search::Host for Linked<'_, '_> {
    fn request(
        &self,
        name: &str,
        params: Value,
        body: Value,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send {
        self.0.answer(Request {
            name: name.to_owned(),
            params,
            body,
        })
    }
}

/// HTTPS only, no redirects, bounded time: a declared origin is the only host reached.
fn provider_client() -> Result<&'static reqwest::Client> {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let client = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(5))
        .timeout(std::time::Duration::from_secs(20))
        .user_agent(webagent_configuration::brand::user_agent())
        .build()?;
    Ok(CLIENT.get_or_init(|| client))
}

/// A provider reply as text, refused past `MAX_PROVIDER_BODY`.
async fn bounded_text(mut response: reqwest::Response) -> Result<String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() + chunk.len() > MAX_PROVIDER_BODY {
            bail!("provider_error: the reply is larger than 1 MiB");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The ability whose host requests are bound to the current chat's agent.
const WIDGET_CONTROL: &str = "widget_control";
/// Most of a checked page's HTML given back to Widget Control.
const MAX_SITE_BODY: usize = 512 * 1024;

/// Widget Control `widget_verify`: one GET of a public https page (`body.url`) through the
/// public-address guard, no redirect followed. Gives back the status, the redirect target, the
/// Content-Security-Policy headers and the start of the HTML; never sends a cookie or a key.
async fn site_check(body: &Value) -> Result<Value> {
    let url = body["url"].as_str().unwrap_or("");
    let url = reqwest::Url::parse(url)
        .map_err(|_| anyhow!("invalid_arguments: url must be an https address"))?;
    if url.scheme() != "https" || url.username() != "" || url.password().is_some() {
        bail!("invalid_arguments: url must be a plain https address");
    }
    let (answer, headers) = webagent_web_egress::send_keeping_headers(
        &url,
        webagent_web_egress::HeaderMap::new(),
        None,
        std::time::Duration::from_secs(15),
        MAX_SITE_BODY,
    )
    .await
    .map_err(|failure| anyhow!("site_unreachable: {failure}"))?;
    let header = |name: &str| -> Vec<String> {
        headers
            .get_all(name)
            .iter()
            .filter_map(|value| value.to_str().ok().map(str::to_owned))
            .collect()
    };
    Ok(json!({
        "status": answer.status,
        "location": header("location").into_iter().next(),
        "content_security_policy": header("content-security-policy"),
        "content_security_policy_report_only": header("content-security-policy-report-only"),
        "html": String::from_utf8_lossy(&answer.body),
        "truncated": answer.body.len() >= MAX_SITE_BODY,
    }))
}

/// Answers one call's host requests.
struct Host<'a> {
    call: &'a Call<'a>,
    ability: &'a str,
    actor: &'a str,
    request_id: &'a str,
    declared: &'a Declaration,
    providers: &'a Providers,
}

impl Host<'_> {
    async fn answer(&self, mut request: Request) -> Result<Value, String> {
        let kind = self
            .declared
            .kind(&request.name)
            .map_err(|error| error.to_string())?;
        // Widget Control acts only on the agent of the current chat: whatever agent the plugin
        // names, the app puts this session's agent in its place.
        if self.ability == WIDGET_CONTROL {
            let agent = crate::session_agent_id(self.call.app, self.call.sid)
                .await
                .map_err(|error| format!("{error:#}"))?;
            match &mut request.params {
                Value::Object(params) if params.contains_key("agent_id") => {
                    params.insert("agent_id".into(), json!(agent));
                }
                _ => {}
            }
        }
        for part in [&mut request.params, &mut request.body] {
            if let Some(wanted) = part["agent_id"].as_str() {
                let (app, sid) = (self.call.app, Some(self.call.sid));
                let id = tools::core_agent_management::agent_named(app, sid, wanted)
                    .await
                    .map_err(|error| format!("{error:#}"))?;
                part["agent_id"] = json!(id);
            }
        }
        let result = match kind {
            Kind::Route(method, template) => {
                // manage_session reaches only sessions in the agent's session scope.
                if request.name.starts_with("sessions.")
                    && request.name != "sessions.read"
                    && request.name != "sessions.watch"
                {
                    tools::native::orchestration::in_scope(
                        &tools::native_host::Host(self.call.app),
                        self.call.sid,
                        request.params["session_id"].as_str().unwrap_or(""),
                    )
                    .await
                    .map_err(|error| format!("{error:#}"))?;
                }
                self.within_reach(&request.name, &request.params, &request.body)
                    .await
                    .map_err(|error| format!("{error:#}"))?;
                let path =
                    requests::path(template, &request.params).map_err(|error| error.to_string())?;
                let body = object(request.body)?;
                if request.name == "agents.list" {
                    self.agents(method, path, &body).await
                } else {
                    tools::core_agent_management::request(self.call.app, method, path, body).await
                }
            }
            Kind::Skills(action) => self.skills(action, &request.params, &request.body).await,
            Kind::Settings => ability_controls(self.call.app, self.call.sid)
                .await
                .map(|(_, visibility, _)| visibility["settings"][self.ability].clone()),
            Kind::Watch => self.watch(&request.params, &request.body).await,
            Kind::ProviderRequest => self.provider_request(&request.params, &request.body).await,
            Kind::Review(action) => Ok(self.review(action, &request.params, &request.body).await),
            Kind::TestLogin => Ok(self.test_login(&request.body).await),
            Kind::SiteCheck => site_check(&request.body).await,
        };
        result.map_err(|error| format!("{error:#}"))
    }

    /// PERSONAL-REACH: a route request reaches the person's agents and sessions only within
    /// this agent's reach (`orchestration::reach`). An agent a request names must have its
    /// owner in reach; what else the route needs is [`route_need`], which fails closed.
    async fn within_reach(&self, name: &str, params: &Value, body: &Value) -> Result<()> {
        let host = tools::native_host::Host(self.call.app);
        let sid = self.call.sid;
        let mut named = false;
        for agent in [&params["agent_id"], &body["agent_id"]] {
            if let Some(agent) = agent.as_str() {
                if !orchestration::agent_in_reach(&host, sid, agent).await? {
                    bail!("invalid_arguments: Agent unavailable");
                }
                named = true;
            }
        }
        match route_need(name, named) {
            RouteNeed::Checked => Ok(()),
            RouteNeed::Session => {
                let target = params["session_id"].as_str().unwrap_or("");
                orchestration::session_in_reach(&host, sid, target).await
            }
            RouteNeed::Whole if orchestration::reach(&host, sid).await?.all() => Ok(()),
            RouteNeed::Whole => {
                bail!(
                    "invalid_arguments: {name} works only on the person's own agents and the \
                     app's agents"
                )
            }
        }
    }

    /// The person's agents within this agent's reach, those with every word of `find` when given.
    async fn agents(&self, method: &str, path: String, body: &Value) -> Result<Value> {
        let (app, sid) = (self.call.app, self.call.sid);
        let list = tools::core_agent_management::request(app, method, path, json!({})).await?;
        let mut list = tools::core_agent_management::agents_in_reach(app, sid, list).await?;
        if let (Some(agents), Some(find)) = (list["agents"].as_array_mut(), body["find"].as_str()) {
            tools::native::agents_called::keep(agents, find);
        }
        Ok(list)
    }

    /// Whether the caller holds administrator authority in this session.
    async fn administrator(&self) -> Result<bool> {
        let app = self.call.app;
        let agent = crate::session_agent_id(app, self.call.sid).await?;
        let access =
            shared_chat::live_access(&app.store, self.actor, self.call.sid, &agent).await?;
        Ok(access.admitted() && access.principal.administrator())
    }

    /// A diagnostics or review-log request for this call's own session and run. Every
    /// outcome is a finished tool result; a store failure reads as unavailable.
    async fn review(&self, action: ReviewAction, params: &Value, body: &Value) -> Value {
        let (app, sid, run_id) = (self.call.app, self.call.sid, self.call.run_id);
        let unavailable = |output: &str| json!({"status":"error","error_kind":"diagnostics_unavailable","output":output});
        let denied =
            |output: &str| json!({"status":"denied","error_kind":"denied","output":output});
        match action {
            ReviewAction::Progress => {
                let run = match requests::diagnostics_target(&params["run_id"], run_id) {
                    Some(target) => app.run(target).await.ok(),
                    None => None,
                };
                match run.filter(|run| run["session_id"].as_str() == Some(sid)) {
                    Some(run) => {
                        json!({"status":"success","output":crate::task_progress::project(&run)})
                    }
                    None => unavailable(
                        "Diagnostics unavailable in this session; omit run_id or use current",
                    ),
                }
            }
            ReviewAction::Issues => {
                let whole = body["scope"].as_str() == Some("all") || body["user_id"].is_string();
                let view = if !whole {
                    app.store.issues(Some(sid), 0).await
                } else {
                    match self.administrator().await {
                        Ok(true) => {
                            app.store
                                .issues_all(
                                    body["user_id"].as_str(),
                                    body["since"].as_i64().unwrap_or(0),
                                    body["include_resolved"] == true,
                                )
                                .await
                        }
                        Ok(false) => {
                            return denied("Only an administrator reads the whole review log")
                        }
                        Err(error) => Err(error),
                    }
                };
                match view {
                    Ok(issues) => json!({"status":"success","output":issues}),
                    Err(_) => unavailable("Issue groups are unavailable for this session"),
                }
            }
            ReviewAction::Note | ReviewAction::Open | ReviewAction::Resolve => {
                if !self.administrator().await.unwrap_or(false) {
                    return denied("agent_review is administrator-only");
                }
                let (result, failed) = match action {
                    ReviewAction::Resolve => (
                        app.store.resolve_issue(sid, body).await,
                        "The resolution could not be recorded",
                    ),
                    ReviewAction::Open => (
                        app.store.open_issue(sid, run_id, body).await,
                        "The review issue could not be recorded",
                    ),
                    _ => (
                        app.store.note_issue(sid, run_id, body).await,
                        "The review note could not be recorded",
                    ),
                };
                result.unwrap_or_else(|_| unavailable(failed))
            }
        }
    }

    /// Diagnostics `test_login` for this call's own session and run, administrators only.
    /// Every outcome is a finished tool result; none carries the sign-in cookie.
    async fn test_login(&self, body: &Value) -> Value {
        if !self.administrator().await.unwrap_or(false) {
            return json!({"status":"denied","error_kind":"denied",
                "output":"test_login is administrator-only"});
        }
        let arguments: webagent_accounts::TestLoginArguments =
            match serde_json::from_value(body.clone()) {
                Ok(arguments) => arguments,
                Err(error) => {
                    return json!({"status":"error","error_kind":"invalid_arguments",
                    "output":format!("Invalid test_login arguments: {error}")})
                }
            };
        match crate::browser::test_persona_sign_in(
            self.call.app,
            self.actor,
            self.call.sid,
            self.call.run_id,
            &arguments.tier,
        )
        .await
        {
            Ok(output) => json!({"status":"success","output":output}),
            Err(error) => json!({"status":"error","error_kind":"test_login_unavailable",
                "output":format!("{error:#}")}),
        }
    }

    /// One call to a provider the plugin declared, made as the caller. The caller's vault
    /// key goes into the declared header and is never returned to the plugin; a monthly
    /// cap the plugin passes is checked against the caller's own counter. Refusals read
    /// `code: message` so the plugin can map them to its error codes.
    async fn provider_request(&self, params: &Value, body: &Value) -> Result<Value> {
        let call = ProviderCall::parse(params, body)
            .map_err(|error| anyhow!("invalid_request: {error}"))?;
        let (provider, endpoint) = self
            .providers
            .endpoint(&call.provider, &call.endpoint)
            .ok_or_else(|| anyhow!("invalid_request: undeclared provider endpoint"))?;
        if call.json.is_some() && endpoint.method != Method::Post {
            bail!("invalid_request: a JSON body needs a POST endpoint");
        }
        let store = self.call.app.store.for_user(self.actor).await?;
        // PERSONAL-REACH: on another owner's agent only a key saved through that owner's
        // agents, and a usage counter of that owner's agents alone.
        let (reach, _) =
            tools::native::personal_reach(&tools::native_host::Host(self.call.app), self.call.sid)
                .await?;
        let credential = match &provider.credential {
            Some(credential) => {
                let name = provider_key_name(&credential.name, &reach);
                let record = store
                    .get(&format!("core_vault:{name}"))
                    .await?
                    .filter(|record| is_provider_key(record, &reach))
                    .unwrap_or(Value::Null);
                let key = record["value"]
                    .as_str()
                    .filter(|key| !key.is_empty())
                    .ok_or_else(|| anyhow!("credential_missing: no {name} credential is saved"))?;
                Some((credential, format!("{}{key}", credential.prefix)))
            }
            None => None,
        };
        // Attempts count, not successes; concurrent calls may pass a cap by a few.
        let counter = providers::usage_key(
            self.ability,
            &provider_key_name(&call.provider, &reach),
            &providers::month(now()),
        );
        let used = store
            .get(&counter)
            .await?
            .and_then(|value| value["count"].as_u64())
            .unwrap_or_default();
        if call.monthly_cap > 0 && used >= call.monthly_cap {
            bail!(
                "quota_exhausted: {} reached its monthly cap of {}",
                call.provider,
                call.monthly_cap
            );
        }
        store.put(&counter, &json!({"count": used + 1})).await?;
        let url = format!("{}{}", provider.origin, endpoint.path);
        let client = provider_client()?;
        let mut request = match endpoint.method {
            Method::Get => client.get(&url),
            Method::Post => client.post(&url),
        }
        .query(&call.query)
        .header("accept", "application/json, text/html;q=0.9");
        if let Some(json) = &call.json {
            request = request.json(json);
        }
        if let Some((credential, value)) = &credential {
            request = request.header(credential.header.as_str(), value.as_str());
        }
        let response = tokio::select! {
            _ = self.call.cancel.cancelled() => bail!("tool execution cancelled"),
            sent = request.send() => sent
                .map_err(|_| anyhow!("provider_unreachable: {} could not be reached", call.provider))?,
        };
        let status = response.status().as_u16();
        Ok(json!({"status": status, "body": bounded_text(response).await?}))
    }

    /// The caller's own skills on an agent they administer.
    async fn skills(&self, action: SkillAction, params: &Value, body: &Value) -> Result<Value> {
        let text = |name: &str| {
            params[name]
                .as_str()
                .filter(|value| requests::valid_id(value))
        };
        let agent = text("agent_id").ok_or_else(|| anyhow!("Invalid agent"))?;
        if params
            .as_object()
            .is_some_and(|params| params.keys().any(|key| key != "agent_id" && key != "name"))
        {
            return Err(anyhow!("Unexpected skill parameter"));
        }
        let app = self.call.app;
        if app.store.agent_authority(self.actor, agent).await?["can_manage"] != true {
            return Err(anyhow!("invalid_arguments: Agent administration required"));
        }
        // PERSONAL-REACH: only agents whose owner is within this agent's reach.
        if !orchestration::agent_in_reach(&tools::native_host::Host(app), self.call.sid, agent)
            .await?
        {
            return Err(anyhow!("invalid_arguments: Agent administration required"));
        }
        let store = app
            .store
            .for_user(self.actor)
            .await?
            .for_agent(agent)
            .await?;
        let name = || text("name").ok_or_else(|| anyhow!("Invalid skill name"));
        match action {
            SkillAction::List => store.list_own_skills().await,
            SkillAction::Read => store
                .load_own_skill(name()?)
                .await?
                .ok_or_else(|| anyhow!("Skill not found")),
            SkillAction::Save | SkillAction::Remove => {
                let revision = body["expected_revision"]
                    .as_i64()
                    .ok_or_else(|| anyhow!("Skill revision required"))?;
                let attempt = digest(&json!([self.actor, agent, self.call.sid, self.call.run_id]));
                store
                    .mutate_own_skill(
                        name()?,
                        body["description"].as_str(),
                        body["instructions"].as_str(),
                        Some("selectable"),
                        revision,
                        action == SkillAction::Remove,
                        self.request_id,
                        &attempt,
                    )
                    .await
            }
        }
    }

    /// Subscribe this session to another of the caller's sessions, after re-authorizing the
    /// tool call and its Automation dependency.
    async fn watch(&self, params: &Value, body: &Value) -> Result<Value> {
        let Call {
            app,
            sid,
            run_id,
            generation,
            pending,
            name,
            args,
            ..
        } = *self.call;
        let target = params["session_id"]
            .as_str()
            .filter(|value| requests::valid_uuid(value))
            .ok_or_else(|| anyhow!("Invalid session"))?;
        // PERSONAL-REACH: a watched session's agent must be within this agent's reach.
        orchestration::session_in_reach(&tools::native_host::Host(app), sid, target).await?;
        let prompt = body["prompt"]
            .as_str()
            .filter(|prompt| !prompt.trim().is_empty() && prompt.len() <= MAX_WATCH_PROMPT)
            .ok_or_else(|| anyhow!("Bounded watch prompt required"))?;
        let expires = body["expires_ms"]
            .as_u64()
            .filter(|value| *value > now() * 1000 && *value <= (now() + MAX_WATCH_SECONDS) * 1000)
            .ok_or_else(|| anyhow!("Watch expiry must be within 30 days"))?;
        let run = tools::core_authority::check(
            app,
            sid,
            run_id,
            generation,
            pending,
            name,
            args,
            &self.call.cancel,
        )
        .await?;
        tools::core_authority::dependency(app, sid, &run, "event_subscribe").await?;
        let subscription = json!({"request_id": self.request_id, "source": "session_settled",
            "filter": {"session_id": target}, "prompt": prompt,
            "destination": {"kind": "existing_chat", "session_id": sid},
            "expires_ms": expires, "daily_cap": 100});
        modules::tool_call(
            app,
            sid,
            run_id,
            "event_subscribe",
            &subscription,
            pending,
            self.call.cancel.clone(),
        )
        .await
    }
}

/// A route body: an object, empty when omitted.
fn object(body: Value) -> Result<Value, String> {
    match body {
        Value::Null => Ok(Value::Object(Map::new())),
        Value::Object(_) => Ok(body),
        _ => Err("Request body must be an object".into()),
    }
}

/// What a route request needs of the calling agent's reach (PERSONAL-REACH).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RouteNeed {
    /// Nothing more: an agent it names is already in reach, or the route is checked before
    /// (`in_scope` for session changes) or filtered after (`agents_in_reach` for agents.list).
    Checked,
    /// The session it names must be in reach.
    Session,
    /// The whole reach: the person's own agent or an administrator's.
    Whole,
}

/// The reach route `name` needs; `named` is whether it named an agent (already found in
/// reach). Creating an agent the person would own, listing or creating the person's sessions,
/// and every route this list does not know, need the whole reach.
fn route_need(name: &str, named: bool) -> RouteNeed {
    match name {
        "agents.create" | "sessions.list" | "sessions.create" => RouteNeed::Whole,
        "sessions.read" => RouteNeed::Session,
        "agents.list" | "sessions.update" | "sessions.archive" | "sessions.unarchive" => {
            RouteNeed::Checked
        }
        _ if named => RouteNeed::Checked,
        _ => RouteNeed::Whole,
    }
}

/// Whether a plugin may send the vault entry `record` to its provider: one in reach, and never a
/// website sign-in saved from the app's browser (docs/browser-sign-ins.md).
fn is_provider_key(record: &Value, reach: &tools::native::PersonalReach) -> bool {
    reach.admits(record["owner"].as_str()) && record["purpose"] != "sign_in"
}

/// The vault name a provider key is read under. On another owner's agent (a limited reach) it
/// carries a short digest of that owner, so each owner's agents use their own key and the
/// person's own key under the plain name stays theirs (PERSONAL-REACH).
fn provider_key_name(name: &str, reach: &tools::native::PersonalReach) -> String {
    match reach {
        tools::native::PersonalReach::All => name.to_owned(),
        tools::native::PersonalReach::Owner(owner) => {
            format!("{name}-{}", &digest(&json!(["provider_key", owner]))[..8])
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    #[test]
    fn provider_keys_are_named_per_owner_on_other_owners_agents() {
        use crate::tools::native::PersonalReach;
        assert_eq!(
            super::provider_key_name("tavily_api_key", &PersonalReach::All),
            "tavily_api_key"
        );
        let bob = super::provider_key_name("tavily_api_key", &PersonalReach::Owner("bob".into()));
        let carol =
            super::provider_key_name("tavily_api_key", &PersonalReach::Owner("carol".into()));
        assert!(bob.starts_with("tavily_api_key-") && bob.len() == "tavily_api_key-".len() + 8);
        assert_ne!(bob, carol);
        assert!(bob
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')));
    }

    /// The monthly counter follows the key: a search on another owner's agent counts against
    /// that owner's key, never against the person's own counter, and two owners stay apart.
    #[test]
    fn a_search_on_another_owners_agent_leaves_the_persons_own_counter_alone() {
        use crate::tools::native::PersonalReach;
        let month = super::providers::month(0);
        let counter = |reach: &PersonalReach| {
            super::providers::usage_key(
                "web_search",
                &super::provider_key_name("tavily", reach),
                &month,
            )
        };
        let own = counter(&PersonalReach::All);
        assert_eq!(
            own,
            super::providers::usage_key("web_search", "tavily", &month)
        );
        let bob = counter(&PersonalReach::Owner("bob".into()));
        let carol = counter(&PersonalReach::Owner("carol".into()));
        assert_ne!(own, bob);
        assert_ne!(bob, carol);
    }
    use super::*;

    /// PERSONAL-REACH: every offered route either names its agent (checked against the reach)
    /// or is one route_need knows; anything else, a new route included, needs the whole reach.
    #[test]
    fn routes_fail_closed_to_the_whole_reach() {
        for name in ["agents.create", "sessions.list", "sessions.create"] {
            assert_eq!(route_need(name, true), RouteNeed::Whole, "{name}");
        }
        assert_eq!(route_need("sessions.read", false), RouteNeed::Session);
        for name in [
            "agents.list",
            "sessions.update",
            "sessions.archive",
            "sessions.unarchive",
        ] {
            assert_eq!(route_need(name, false), RouteNeed::Checked, "{name}");
        }
        assert_eq!(
            route_need("agents.identity.update", true),
            RouteNeed::Checked
        );
        for name in [
            "agents.identity.update",
            "agents.new_route",
            "sessions.export",
            "x",
        ] {
            assert_eq!(route_need(name, false), RouteNeed::Whole, "{name}");
        }
        // Every offered route without an agent in its path is one route_need knows by name, so
        // a new route has to be placed there on purpose.
        let known = [
            "agents.create",
            "sessions.list",
            "sessions.create",
            "sessions.read",
            "agents.list",
            "sessions.update",
            "sessions.archive",
            "sessions.unarchive",
        ];
        for (name, kind) in requests::OFFERED {
            if let Kind::Route(_, template) = kind {
                assert!(
                    template.contains("{agent_id}") || known.contains(&name),
                    "{name} {template}"
                );
            }
        }
    }

    #[tokio::test]
    async fn host_requests_must_be_declared_and_run_as_the_caller() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let declared =
            Declaration::parse(&json!({"requests": ["sessions.read", "agents.list"]})).unwrap();
        let args = json!({});
        let call = Call {
            app: &app,
            sid: &sid,
            run_id: "run",
            generation: "generation",
            pending: "pending",
            name: "get_agent",
            args: &args,
            cancel: CancellationToken::new(),
            ability: "Core/agent_management",
        };
        let actor = shared_chat::actor(&app).to_owned();
        let host = Host {
            call: &call,
            ability: "agent_management",
            actor: &actor,
            request_id: "request",
            declared: &declared,
            providers: &Providers::default(),
        };
        let request = |name: &str, params: Value| Request {
            name: name.into(),
            params,
            body: Value::Null,
        };
        let read = host
            .answer(request("sessions.read", json!({"session_id": sid})))
            .await
            .unwrap();
        assert_eq!(read["session"]["id"], sid);
        assert!(read["messages"].is_null(), "the session row only");
        let listed = host
            .answer(request("agents.list", Value::Null))
            .await
            .unwrap();
        assert!(listed["agents"].is_array(), "{listed}");
        assert!(
            listed.get("stopped").is_none(),
            "reasons are for people only"
        );
        let undeclared = host
            .answer(request("sessions.list", Value::Null))
            .await
            .unwrap_err();
        assert!(undeclared.contains("Undeclared"), "{undeclared}");
        assert!(host
            .answer(request(
                "sessions.read",
                json!({"session_id": "../accounts"})
            ))
            .await
            .is_err());
        assert!(host
            .answer(request("agents.list", json!({"extra": "x"})))
            .await
            .is_err());
        assert!(host
            .answer(request("accounts.delete", Value::Null))
            .await
            .is_err());
    }

    /// PERSONAL-REACH through Host::answer: on Bob's agent agents.list shows only Bob's
    /// agents, sessions.read reads only chats with them, and agents.create (the whole reach)
    /// is refused.
    #[tokio::test]
    async fn host_requests_on_another_owners_agent_stay_within_reach() {
        use crate::personal_reach_moved_tests::{as_user, chat_with, people};
        let (_root, app) = crate::runtime_tests::fixture().await;
        let p = people(&app).await;
        let view = as_user(&app, &p.alice).await;
        let on_bobs = chat_with(&view, &p.bobs).await;
        let other_bobs = chat_with(&view, &p.bobs).await;
        let on_own = chat_with(&view, &p.own).await;
        let declared = Declaration::parse(
            &json!({"requests": ["sessions.read", "agents.list", "agents.create", "agents.abilities.read"]}),
        )
        .unwrap();
        let args = json!({});
        let call = Call {
            app: &view,
            sid: &on_bobs,
            run_id: "run",
            generation: "generation",
            pending: "pending",
            name: "get_agent",
            args: &args,
            cancel: CancellationToken::new(),
            ability: "Core/agent_management",
        };
        let actor = shared_chat::actor(&view).to_owned();
        let host = Host {
            call: &call,
            ability: "agent_management",
            actor: &actor,
            request_id: "request",
            declared: &declared,
            providers: &Providers::default(),
        };
        let request = |name: &str, params: Value, body: Value| Request {
            name: name.into(),
            params,
            body,
        };
        let listed = host
            .answer(request("agents.list", Value::Null, Value::Null))
            .await
            .unwrap();
        let ids: Vec<&str> = listed["agents"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|agent| agent["id"].as_str())
            .collect();
        for hidden in [p.own.as_str(), p.carols.as_str(), "shared_default"] {
            assert!(!ids.contains(&hidden), "{hidden}: {listed}");
        }
        // A short name finds the agent, but not one outside the reach.
        let short = |id: &str| {
            let (pool, id) = (app.store.app_pool.clone(), id.to_owned());
            async move {
                let name = webagent_storage::agent_short_names::ensure(&pool, &id, "Any").await;
                name.unwrap()
            }
        };
        let named = |wanted: String| {
            let (view, sid) = (view.clone(), on_bobs.clone());
            async move { tools::core_agent_management::agent_named(&view, Some(&sid), &wanted).await }
        };
        assert_eq!(named(short(&p.bobs).await).await.unwrap(), p.bobs);
        let own = short(&p.own).await;
        assert!(named(own.clone()).await.is_err());
        let params = json!({"agent_id": own});
        let refused = host
            .answer(request("agents.abilities.read", params, Value::Null))
            .await
            .unwrap_err();
        assert!(refused.contains("No agent here"), "{refused}");
        let none = json!({"find": "no-such-words"});
        let found = host
            .answer(request("agents.list", Value::Null, none))
            .await
            .unwrap();
        assert_eq!(found["agents"], json!([]));
        let read = host
            .answer(request(
                "sessions.read",
                json!({"session_id": other_bobs}),
                Value::Null,
            ))
            .await
            .unwrap();
        assert_eq!(read["session"]["id"], json!(other_bobs), "{read}");
        let hidden = host
            .answer(request(
                "sessions.read",
                json!({"session_id": on_own}),
                Value::Null,
            ))
            .await
            .unwrap_err();
        assert!(hidden.contains("Session unavailable"), "{hidden}");
        let created = host
            .answer(request(
                "agents.create",
                Value::Null,
                json!({"display_name": "Copy"}),
            ))
            .await
            .unwrap_err();
        assert!(
            created.contains("works only on the person's own agents"),
            "{created}"
        );
    }

    #[tokio::test]
    async fn review_requests_stay_in_the_calls_session() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let run_id = crate::runtime_tests::queued(&app, &sid).await;
        let other = crate::runtime_tests::conversation(&app).await;
        let foreign = crate::runtime_tests::queued(&app, &other).await;
        let declared = Declaration::parse(&json!({"requests": [
            "diagnostics.progress", "diagnostics.issues", "review.note"]}))
        .unwrap();
        let args = json!({});
        let call = Call {
            app: &app,
            sid: &sid,
            run_id: &run_id,
            generation: "generation",
            pending: "pending",
            name: "read_diagnostics",
            args: &args,
            cancel: CancellationToken::new(),
            ability: "Administrator/diagnostics",
        };
        let actor = shared_chat::actor(&app).to_owned();
        let host = Host {
            call: &call,
            ability: "diagnostics",
            actor: &actor,
            request_id: "request",
            declared: &declared,
            providers: &Providers::default(),
        };
        let ask = |name: &str, params: Value, body: Value| Request {
            name: name.into(),
            params,
            body,
        };
        let own = host
            .answer(ask(
                "diagnostics.progress",
                json!({"run_id": null}),
                Value::Null,
            ))
            .await
            .unwrap();
        assert_eq!(own["status"], "success", "{own}");
        let current = host
            .answer(ask(
                "diagnostics.progress",
                json!({"run_id": "current"}),
                Value::Null,
            ))
            .await
            .unwrap();
        assert_eq!(current, own);
        for run in [json!("nope"), json!(foreign)] {
            let refused = host
                .answer(ask(
                    "diagnostics.progress",
                    json!({"run_id": run}),
                    Value::Null,
                ))
                .await
                .unwrap();
            assert_eq!(
                refused["error_kind"], "diagnostics_unavailable",
                "{refused}"
            );
        }
        let issues = host
            .answer(ask(
                "diagnostics.issues",
                Value::Null,
                json!({"issues": true}),
            ))
            .await
            .unwrap();
        assert_eq!(issues["status"], "success", "{issues}");
        let administrator = host.administrator().await.unwrap();
        let whole = host
            .answer(ask(
                "diagnostics.issues",
                Value::Null,
                json!({"scope": "all"}),
            ))
            .await
            .unwrap();
        let note = host
            .answer(ask("review.note", Value::Null, json!({"note": ""})))
            .await
            .unwrap();
        if administrator {
            assert_eq!(whole["status"], "success", "{whole}");
            assert_eq!(note["status"], "rejected", "{note}");
        } else {
            assert_eq!(whole["status"], "denied", "{whole}");
            assert_eq!(note["status"], "denied", "{note}");
        }
        assert!(host
            .answer(ask("review.open", Value::Null, Value::Null))
            .await
            .unwrap_err()
            .contains("Undeclared"));
    }

    #[tokio::test]
    async fn provider_requests_add_the_callers_key_and_enforce_the_cap() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let manifest = json!({"requests": ["web.provider_request"], "providers": {
            "fixture": {"origin": "https://provider.invalid",
                "credential": {"name": "fixture_key", "header": "X-Fixture", "prefix": ""},
                "endpoints": {"search": {"method": "GET", "path": "/search"}}}}});
        let declared = Declaration::parse(&manifest).unwrap();
        let providers = Providers::parse(&manifest, &declared).unwrap();
        let args = json!({});
        let call = Call {
            app: &app,
            sid: &sid,
            run_id: "run",
            generation: "generation",
            pending: "pending",
            name: "web_search",
            args: &args,
            cancel: CancellationToken::new(),
            ability: "Web/web_search",
        };
        let actor = shared_chat::actor(&app).to_owned();
        let host = Host {
            call: &call,
            ability: "web_search",
            actor: &actor,
            request_id: "request",
            declared: &declared,
            providers: &providers,
        };
        let ask = |endpoint: &str, body: Value| Request {
            name: "web.provider_request".into(),
            params: json!({"provider": "fixture", "endpoint": endpoint}),
            body,
        };
        // No saved key: refused before counting or any network call.
        let missing = host
            .answer(ask("search", json!({"monthly_cap": 5})))
            .await
            .unwrap_err();
        assert!(missing.starts_with("credential_missing:"), "{missing}");
        let store = app.store.for_user(&actor).await.unwrap();
        let key = ["fixture", "provider", "value"].join("-");
        store
            .put("core_vault:fixture_key", &json!({"value": key}))
            .await
            .unwrap();
        let counter = providers::usage_key("web_search", "fixture", &providers::month(now()));
        store.put(&counter, &json!({"count": 5})).await.unwrap();
        let capped = host
            .answer(ask("search", json!({"monthly_cap": 5})))
            .await
            .unwrap_err();
        assert!(capped.starts_with("quota_exhausted:"), "{capped}");
        // Under the cap the attempt is counted and made; its failure never echoes the key.
        let failed = host
            .answer(ask(
                "search",
                json!({"monthly_cap": 10, "query": {"q": "x"}}),
            ))
            .await
            .unwrap_err();
        assert!(
            failed.starts_with("provider_unreachable:") && !failed.contains(&key),
            "{failed}"
        );
        assert_eq!(store.get(&counter).await.unwrap().unwrap()["count"], 6);
        for (endpoint, body) in [
            ("extract", json!({})),
            ("search", json!({"json": {"q": "x"}})),
        ] {
            let refused = host.answer(ask(endpoint, body)).await.unwrap_err();
            assert!(refused.starts_with("invalid_request:"), "{refused}");
        }
    }

    #[test]
    fn a_website_sign_in_is_no_provider_key() {
        use crate::tools::native::PersonalReach;
        use serde_json::{json, Value};
        let entry = |purpose: Value| json!({"value":"v","owner":"bob","purpose":purpose});
        for reach in [PersonalReach::All, PersonalReach::Owner("bob".into())] {
            assert!(super::is_provider_key(&entry(Value::Null), &reach));
            assert!(!super::is_provider_key(&entry(json!("sign_in")), &reach));
        }
        let carol = PersonalReach::Owner("carol".into());
        assert!(!super::is_provider_key(&entry(Value::Null), &carol));
    }
}
