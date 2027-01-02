//! Root composition of the Administration module (`webagent-administration-host`): the
//! [`AdministrationHost`] it calls back into, run authority for Administrator calls, and
//! the routing of Source Control adapters that stay with their abilities.
//! Model arguments never choose identity, agent, workspace, credentials, host
//! origin or a Docker command.
use super::failure::{boundary, request, Code, Delivery, Failure, Stage};
use crate::store::participation::ParticipationStoreExt;
use crate::store::StoreRootExt;
use crate::{
    ability_controls, access, live_tool_decision, session_agent_id, session_mode, tools, App,
};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use webagent_access_host_storage::AccessPolicyStore;
#[cfg(test)]
use webagent_access_host_storage::CapabilityStore;
use webagent_administration_host::{AdministrationHost, Pending, SessionAccess};
use webagent_chat_host_storage::TaskListStore;
use webagent_configuration::digest;

/// Report a broker steward event in the background: errors are ignored and nothing waits.
pub(crate) fn steward_event(
    socket: &std::path::Path,
    user: &str,
    sid: &str,
    kind: &str,
    detail: Value,
) {
    use webagent_administration::steward;
    let Some(request) = steward::request(kind, detail) else {
        return;
    };
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let fingerprint = json!(digest(&json!(["steward_event", user, sid])));
    let identity = webagent_administration_host::trusted(user, sid, &fingerprint, false);
    let (socket, sid) = (socket.to_path_buf(), sid.to_owned());
    runtime.spawn(async move {
        let call = tools::execute_host_trusted(
            "steward_event",
            &request,
            &sid,
            &socket,
            Some(identity),
            CancellationToken::new(),
        );
        let wait = std::time::Duration::from_secs(steward::TIMEOUT_SECONDS);
        let _ = tokio::time::timeout(wait, call).await;
    });
}

/// Whether `name` is an Administrator native tool.
pub(crate) use webagent_native_catalog::administrator::{
    pack_tools, schemas, supported_schema_name,
};

/// The ability folder whose plugin serves Administrator tool `name`, if a plugin does.
pub(crate) fn plugin(name: &str) -> Option<&'static str> {
    webagent_administration::tools::plugin(name)
}

/// Whether the Administrator handlers execute `name`.
pub fn owns(name: &str) -> bool {
    webagent_administration::tools::owns(name)
}

/// Argument types of the Administrator tools decoded in the Administration module, checked
/// against their tool.json by the root registry test.
#[cfg(test)]
pub(crate) const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] = &[
    webagent_abilities::argument_type!(
        "host_admin",
        webagent_administration_host::host_tool::Arguments
    ),
    webagent_abilities::argument_type!(
        "repository_access",
        webagent_administration::arguments::RepositoryAccess
    ),
    webagent_abilities::argument_type!("test_login", webagent_accounts::TestLoginArguments),
];

/// The tool worker's live-checkout grant for `name` in this call of `run` in session `sid`:
/// `trusted` with `"checkout": true` added when the Administrator pack is installed and
/// Codebase Admin itself supplies the tool here, else `trusted` unchanged. The engine has
/// already authorized the call itself; without this grant the worker confines file tools
/// and commands to the session workspace. A lookup failure grants nothing.
pub(crate) async fn checkout_grant(
    app: &App,
    sid: &str,
    run: &Value,
    name: &str,
    trusted: Option<Value>,
) -> Option<Value> {
    if !webagent_administration::tools::installed()
        // Boxed so the lookups do not grow the shared dispatch future's stack frame.
        || !Box::pin(codebase_admin_supplies(app, sid, run, name))
            .await
            .unwrap_or(false)
    {
        return trusted;
    }
    let mut trusted = trusted.unwrap_or_else(|| json!({}));
    trusted["checkout"] = json!(true);
    Some(trusted)
}

/// Whether Codebase Admin can supply `name` to this call: it declares the tool, is not off
/// for the agent or suppressed in session `sid` (activation is not needed), and the
/// caller's live access is admitted and does not deny the ability. The same tool offered by another ability (Core's
/// `shell`) does not qualify.
async fn codebase_admin_supplies(app: &App, sid: &str, run: &Value, name: &str) -> Result<bool> {
    if !app.abilities.has_tool(CODEBASE_ADMIN, name) {
        return Ok(false);
    }
    let agent = session_agent_id(app, sid).await?;
    let mut scoped = app.clone();
    scoped.store = app.store.for_agent(&agent).await?;
    let (_, visibility, state) = ability_controls(&scoped, sid).await?;
    // A modes or Main Chat read error still withholds the grant, as when `ability_controls`
    // read the full mode (statement reduction S2 item 3).
    session_mode(&scoped, sid).await?;
    let loaded = &run["loaded_abilities"];
    if !scoped
        .abilities
        .supplies(CODEBASE_ADMIN, name, &visibility, &state, loaded)
    {
        return Ok(false);
    }
    let actor = crate::shared_chat::actor(&scoped);
    let access = crate::shared_chat::live_access(&scoped.store, actor, sid, &agent).await?;
    Ok(access.admitted() && access.ability_permission(CODEBASE_ADMIN) != access::Permission::Off)
}

const CODEBASE_ADMIN: &str = "codebase_admin";

pub fn build_socket(app: &App) -> std::path::PathBuf {
    app.build_socket.clone()
}

/// The module's view of one caller.
pub(crate) struct Host<'a>(pub(crate) &'a App);

fn refused(code: Code) -> anyhow::Error {
    Failure::new(Stage::Authorization, code, Delivery::NotSent).into()
}

/// The authority fingerprint for Administrator call `name` in run `run_id`: the caller,
/// session, agent, live access, ability controls, mode and loaded abilities. An
/// error means the caller may not run it now; a changed fingerprint revokes a running
/// job's lease.
pub(crate) async fn host_fingerprint(
    app: &App,
    sid: &str,
    run_id: &str,
    name: &str,
) -> Result<String> {
    if app.shutoff().await? {
        return Err(refused(Code::AuthorityStopped));
    }
    let agent = session_agent_id(app, sid).await?;
    let mut scoped = app.clone();
    scoped.store = app.store.for_agent(&agent).await?;
    let run = scoped.run(run_id).await?;
    if run["session_id"] != sid {
        return Err(refused(Code::ScopeChanged));
    }
    let performance = name == "performance_work";
    if performance && !webagent_administration::arguments::performance_run_live(&run) {
        return Err(refused(Code::AuthorityStopped));
    }
    let (revision, visibility, state) = ability_controls(&scoped, sid).await?;
    let mode = session_mode(&scoped, sid).await?;
    let actor = crate::shared_chat::actor(&scoped);
    let access = crate::shared_chat::live_access(&scoped.store, actor, sid, &agent).await?;
    if performance && !crate::optimization::available() {
        return Err(refused(Code::AuthorityStopped));
    }
    // A check with then_release asks the broker to finish on a pass: a finish's gate, and
    // only where that finish would not ask (build-service README "Release when passed").
    let then_release = name == "build_work_then_release";
    let work_finish = name == "build_work_finish" || then_release;
    let policy_name = if work_finish { "build_work" } else { name };
    let loaded = &run["loaded_abilities"];
    let work_permission =
        live_tool_decision(&scoped, &access, policy_name, &visibility, &state, loaded)
            .for_execution_mode(&mode)
            .permission;
    if !access.principal.administrator()
        || !access.admitted()
        || work_permission == access::Permission::Off
    {
        return Err(refused(Code::AuthorizationRejected));
    }
    // A deploy (finish or decide) asks first unless the session runs in Auto mode, even
    // when build_work itself is allowed: this gate is fixed, not a policy rule.
    let mut deploy =
        access.tool_decision_for_abilities("build_work", &["host_admin".into()], true, true);
    if deploy.permission == access::Permission::Auto {
        deploy = access::ToolDecision {
            permission: access::Permission::Ask,
            reason: access::Reason::ApprovalRequired,
        };
    }
    let deploy_gate = deploy.for_execution_mode(&mode).permission;
    if work_finish
        && (deploy_gate == access::Permission::Off
            || (deploy_gate == access::Permission::Ask
                && work_permission != access::Permission::Ask))
    {
        return Err(refused(Code::DeploymentAuthorizationRejected));
    }
    if then_release && deploy_gate != access::Permission::Auto {
        return Err(refused(Code::DeploymentAuthorizationRejected));
    }
    // An Ask finish reaches this host only after explicit approval. Its queued job keeps
    // that authorization while the scoped policy fingerprint stays valid. Any deployment
    // replaces the ability bundle while broker work (finish or check) is queued or
    // running: policy, activation and access stay in the fingerprint, but bundle bytes
    // alone cannot revoke broker work.
    // Broker work keeps running while the turn goes on, so it tracks only what decides
    // building: caller, admission, administrator, build_work permission, the deploy gate and
    // whether Codebase Admin stays active, unsuppressed and loaded. Model choice, other mode
    // settings, unrelated policy revisions and other abilities do not revoke build work.
    if policy_name == "build_work" {
        let has = |list: &Value| {
            list.as_array()
                .is_some_and(|a| a.iter().any(|id| id == "codebase_admin"))
        };
        return Ok(digest(&json!([
            actor,
            sid,
            agent,
            access.admitted(),
            access.principal.administrator(),
            has(&state["active"]),
            has(&state["suppressed"]),
            has(loaded),
            format!("{work_permission:?}"),
            format!("{deploy_gate:?}")
        ])));
    }
    let bundle = json!(scoped.abilities.live_version());
    let generation = if performance {
        crate::optimization::generation()
    } else {
        None
    };
    let loaded = loaded.clone();
    Ok(digest(&json!([
        actor,
        sid,
        agent,
        access.context_fingerprint(),
        revision,
        visibility,
        state,
        mode,
        loaded,
        bundle,
        generation
    ])))
}

/// A broker call that never got an answer (no socket, refused, write or read cut off, never
/// acknowledged) also carries `BrokerUnreachable` with its fixed stage and code (#403); refusals,
/// unreadable answers and cancellations keep their own error.
fn broker_unreachable(error: anyhow::Error) -> anyhow::Error {
    let Some(failure) = error.downcast_ref::<Failure>().cloned() else {
        return error;
    };
    if !matches!(
        failure.code,
        Code::SocketUnavailable
            | Code::ConnectionRefused
            | Code::IoFailure
            | Code::DisconnectedResponse
            | Code::NotAcknowledged
    ) {
        return error;
    }
    // Context, not a replacement: callers that read the transport failure itself still find it.
    error.context(webagent_host_core::BrokerUnreachable {
        stage: format!("{:?}", failure.stage),
        code: format!("{:?}", failure.code),
    })
}

/// Agent database (state root, agent) -> its file's mark and whether the agent takes repository notices.
type NoticeAnswers = std::collections::HashMap<
    (std::path::PathBuf, String),
    (webagent_storage_host::agent_plane::AgentFileMark, bool),
>;
static NOTICE_ANSWERS: std::sync::LazyLock<std::sync::Mutex<NoticeAnswers>> =
    std::sync::LazyLock::new(std::sync::Mutex::default);

impl AdministrationHost for Host<'_> {
    fn store(&self) -> &webagent_host_core::StoreCore {
        &self.0.store
    }
    fn actor(&self) -> &str {
        crate::shared_chat::actor(self.0)
    }
    fn gate(&self) -> &webagent_gate::Gate {
        &self.0.gate
    }
    fn session_agent<'a>(&'a self, sid: &'a str) -> Pending<'a, Result<String>> {
        Box::pin(session_agent_id(self.0, sid))
    }
    fn run<'a>(&'a self, run_id: &'a str) -> Pending<'a, Result<Value>> {
        Box::pin(self.0.run(run_id))
    }
    fn rank<'a>(
        &'a self,
        query: &'a str,
        items: Vec<Vec<String>>,
    ) -> Pending<'a, Option<Vec<f32>>> {
        Box::pin(crate::api::inference::rank(query, items))
    }
    fn session_title<'a>(&'a self, sid: &'a str) -> Pending<'a, Result<Option<String>>> {
        Box::pin(async move {
            let session = self.0.store.get(&crate::key("session", sid)).await?;
            Ok(session.and_then(|session| session["title"].as_str().map(str::to_owned)))
        })
    }
    fn session_intent<'a>(&'a self, sid: &'a str) -> Pending<'a, Result<Value>> {
        Box::pin(async move {
            let (mut rows, _) = self.0.store.chat_snapshot(sid).await?;
            // A refused, waiting or withdrawn message is not the user's request to the auditors.
            let actor = crate::shared_chat::actor(self.0);
            let mut readable = std::collections::HashMap::new();
            for row in rows.iter().filter(|row| row["role"] == "user") {
                let run = row["run_id"].as_str().unwrap_or("");
                if !readable.contains_key(run) {
                    let allowed = self.0.store.model_message_allowed(sid, run, actor).await?;
                    readable.insert(run.to_owned(), allowed);
                }
            }
            rows.retain(|row| {
                row["role"] != "user" || readable[row["run_id"].as_str().unwrap_or("")]
            });
            // message_kind (agent_message, after_stop) lives in message metadata;
            // project it so intent_record can leave those rows out of the criteria.
            crate::shared_projection::messages(self.0, &mut rows).await?;
            let task_list = self.0.store.task_list_current(sid).await?;
            // Each counted request's label (u7), keyed by its message id, so a finish can cite it.
            let labels = self
                .0
                .store
                .task_requests(sid)
                .await?
                .items
                .into_iter()
                .map(|request| (request.message, request.id))
                .collect();
            Ok(webagent_administration_host::tools::intent_record(
                &rows, task_list, &labels,
            ))
        })
    }
    /// Decisions use the caller's own live membership (`store.live_access`) and each
    /// tool's ability as the loaded set.
    fn access<'a>(
        &'a self,
        sid: &'a str,
        tools: &'a [(&'a str, &'a str)],
    ) -> Pending<'a, Result<Option<SessionAccess>>> {
        Box::pin(async move {
            let app = self.0;
            let Some(session) = app.store.get(&crate::key("session", sid)).await? else {
                return Ok(None);
            };
            let agent = session["agent_id"]
                .as_str()
                .unwrap_or("shared_default")
                .to_owned();
            let mut scoped = app.clone();
            scoped.store = app.store.for_agent(&agent).await?;
            let (revision, visibility, state) = ability_controls(&scoped, sid).await?;
            let mode = session_mode(&scoped, sid).await?;
            let user = scoped.store.current_user_id();
            let access = scoped.store.live_access(user, &agent).await?;
            let permissions = tools
                .iter()
                .map(|(tool, ability)| {
                    let loaded = json!([ability]);
                    let decision =
                        live_tool_decision(&scoped, &access, tool, &visibility, &state, &loaded);
                    decision.permission
                })
                .collect();
            let fingerprint = digest(&json!([
                app.store.current_user_id(),
                sid,
                agent,
                revision,
                visibility,
                state,
                mode,
                access.context_fingerprint()
            ]));
            Ok(Some(SessionAccess {
                active: session["status"] == "active",
                admitted: access.admitted(),
                permissions,
                settings: visibility["settings"].clone(),
                fingerprint,
                agent,
            }))
        })
    }
    fn administrator<'a>(&'a self, sid: &'a str) -> Pending<'a, Result<bool>> {
        Box::pin(async move {
            let app = self.0;
            let agent = session_agent_id(app, sid).await?;
            let actor = crate::shared_chat::actor(app);
            let access = crate::shared_chat::live_access(&app.store, actor, sid, &agent).await?;
            Ok(access.admitted() && access.principal.administrator())
        })
    }
    fn fingerprint<'a>(
        &'a self,
        sid: &'a str,
        run_id: &'a str,
        name: &'a str,
    ) -> Pending<'a, Result<String>> {
        Box::pin(async move {
            // A refusal keeps its typed failure; any other error (store, I/O) is only
            // unavailable, so renewal skips the job instead of revoking it.
            host_fingerprint(self.0, sid, run_id, name)
                .await
                .map_err(|error| {
                    if error.downcast_ref::<Failure>().is_some() {
                        error
                    } else {
                        error.context(webagent_administration_host::Unavailable)
                    }
                })
        })
    }
    fn admit<'a>(
        &'a self,
        sid: &'a str,
        run_id: &'a str,
        name: &'a str,
        args: &'a Value,
    ) -> Pending<'a, Result<String>> {
        Box::pin(async move {
            let started = std::time::Instant::now();
            host_fingerprint(self.0, sid, run_id, name)
                .await
                .map_err(|error| boundary(error, Stage::Authorization, Delivery::NotSent, started))
                .map_err(|error| request(error, args))
        })
    }
    fn worker<'a>(
        &'a self,
        name: &'a str,
        args: &'a Value,
        sid: &'a str,
        trusted: Option<Value>,
        cancel: CancellationToken,
    ) -> Pending<'a, Result<Value>> {
        Box::pin(tools::execute_trusted(
            name,
            args,
            sid,
            &self.0.tool_socket,
            trusted,
            cancel,
        ))
    }
    fn checkout<'a>(
        &'a self,
        sid: &'a str,
        run: &'a Value,
        name: &'a str,
        trusted: Option<Value>,
    ) -> Pending<'a, Option<Value>> {
        Box::pin(checkout_grant(self.0, sid, run, name, trusted))
    }
    fn broker<'a>(
        &'a self,
        name: &'a str,
        args: &'a Value,
        sid: &'a str,
        trusted: Option<Value>,
        cancel: CancellationToken,
    ) -> Pending<'a, Result<Value>> {
        Box::pin(async move {
            tools::execute_host_trusted(name, args, sid, &self.0.build_socket, trusted, cancel)
                .await
                .map_err(broker_unreachable)
        })
    }
    fn shutoff(&self) -> Pending<'_, Result<bool>> {
        Box::pin(self.0.shutoff())
    }
    fn account_administrator(&self) -> Pending<'_, Result<bool>> {
        Box::pin(async move {
            use webagent_accounts_host::AccountsStore as _;
            let store = &self.0.store;
            let account = store.account_by_id(store.current_user_id()).await?;
            Ok(account
                .is_some_and(|account| webagent_access::require_administrator(&account).is_ok()))
        })
    }
    fn record<'a>(
        &'a self,
        agent: Option<&'a str>,
        docs: Vec<(String, Value)>,
        sid: &'a str,
        kind: &'a str,
        payload: &'a Value,
    ) -> Pending<'a, Result<()>> {
        Box::pin(async move {
            match agent {
                Some(agent) => {
                    let store = self.0.store.for_agent(agent).await?;
                    store.atomic_docs_event(docs, sid, kind, payload).await
                }
                None => {
                    self.0
                        .store
                        .atomic_docs_event(docs, sid, kind, payload)
                        .await
                }
            }
        })
    }
    fn repository<'a>(&'a self, sid: &'a str) -> Pending<'a, Result<Value>> {
        Box::pin(crate::api::repository::transport(self.0, sid))
    }
    fn optimization_settings(&self, settings: Option<Value>) -> Result<Value> {
        let settings: crate::optimization_settings::OptimizationSettings = match settings {
            Some(value) => serde_json::from_value(value)?,
            None => Default::default(),
        };
        settings.validate().map_err(anyhow::Error::msg)?;
        Ok(serde_json::to_value(settings)?)
    }
    fn optimization_generation(&self) -> Option<String> {
        crate::optimization::generation()
    }
    fn abilities_version(&self) -> String {
        self.0.abilities.live_version()
    }
    fn live_ability_problems(
        &self,
        edits: Vec<(String, Option<String>)>,
    ) -> Pending<'_, Result<Vec<String>>> {
        Box::pin(async move {
            tokio::task::spawn_blocking(move || crate::abilities::live_edit_problems(&edits))
                .await?
        })
    }
    fn write_live_ability<'a>(
        &'a self,
        path: &'a str,
        body: Option<String>,
        expected: Option<Vec<u8>>,
    ) -> Pending<'a, Result<()>> {
        let path = path.to_owned();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let expected = expected.unwrap_or_default();
                match body {
                    Some(body) => {
                        webagent_configuration::live::write(&path, body.as_bytes(), &expected)
                    }
                    None => webagent_configuration::live::remove(&path, &expected),
                }
            })
            .await?
        })
    }
    fn stopping(&self) -> CancellationToken {
        self.0.stop.child_token()
    }
    fn repository_notice_agents(
        &self,
    ) -> Pending<'_, Result<Option<std::collections::HashSet<String>>>> {
        Box::pin(async move {
            let app = self.0;
            let mut agents: Vec<String> = sqlx::query_scalar("SELECT id FROM agent_directory")
                .fetch_all(&app.store.app_pool)
                .await?;
            if !agents.iter().any(|agent| agent == "shared_default") {
                agents.push("shared_default".to_owned());
            }
            let mut opted_in = std::collections::HashSet::new();
            for agent in agents {
                // A stopped agent takes no notices.
                if app.store.agent_stop(&agent).await?.is_some() {
                    continue;
                }
                // Every account asks this every 10 seconds: an agent whose database file has not
                // changed since the last answer is not opened for it again (#693).
                let place = (app.store.root.clone(), agent.clone());
                let mark = app.store.agent_file_mark(&agent);
                let known = mark.and_then(|mark| {
                    let seen = NOTICE_ANSWERS.lock().ok()?;
                    let (at, opted) = seen.get(&place).copied()?;
                    (at == mark).then_some(opted)
                });
                let opted = match known {
                    Some(opted) => opted,
                    // Any agent that cannot be read makes the whole answer unknown (look at all).
                    None => {
                        let view = app.store.for_agent(&agent).await?;
                        let opted = view.repository_notices_opted_in().await?;
                        // The mark is from before the read, so a change in between is read again.
                        if let (Some(mark), Ok(mut seen)) = (mark, NOTICE_ANSWERS.lock()) {
                            seen.insert(place, (mark, opted));
                        }
                        opted
                    }
                };
                if opted {
                    opted_in.insert(agent);
                }
            }
            Ok(Some(opted_in))
        })
    }
}

/// Run a workspace operation on the broker under a renewed lease.
pub async fn workspace_host(
    app: &App,
    sid: &str,
    name: &str,
    args: &Value,
    _trusted: Option<Value>,
    cancel: CancellationToken,
) -> Result<Value> {
    webagent_administration_host::workspace_host(&Host(app), sid, name, args, cancel).await
}

/// Run one Administrator tool call. Source Control calls go to their ability adapter;
/// everything else runs in the Administration module.
#[allow(clippy::too_many_arguments)]
pub async fn execute(
    app: &App,
    sid: &str,
    run_id: &str,
    name: &str,
    args: &Value,
    pending_id: &str,
    policy_version: u64,
    cancel: CancellationToken,
) -> Result<Value> {
    if cancel.is_cancelled() {
        bail!("Tool execution cancelled");
    }
    let agent = session_agent_id(app, sid).await?;
    let run = app.run(run_id).await?;
    if run["session_id"] != sid || run["agent_id"].as_str().unwrap_or("shared_default") != agent {
        bail!("Current run/session mismatch");
    }
    if crate::source_control::owns(name) {
        return Box::pin(crate::source_control::execute(app, sid, name, args, cancel)).await;
    }
    let call = webagent_administration_host::tools::Call {
        sid,
        run_id,
        run: &run,
        agent: &agent,
        name,
        args,
        pending_id,
        policy_version,
    };
    let reply = webagent_administration_host::tools::execute(&Host(app), call, cancel).await?;
    Box::pin(record_doc(
        app, sid, run_id, &run, name, args, pending_id, &reply,
    ))
    .await;
    Ok(reply)
}

/// Add the app doc a successful file call opened or changed to the session's task list, so
/// its section ends with a doc closeout step. Only agents Codebase Admin lets edit the
/// checkout are asked to close docs out; a failure here never fails the call itself.
#[allow(clippy::too_many_arguments)]
async fn record_doc(
    app: &App,
    sid: &str,
    run_id: &str,
    run: &Value,
    name: &str,
    args: &Value,
    pending_id: &str,
    reply: &Value,
) {
    let edited = match name {
        "file_read" => false,
        "file_edit" | "file_write" => true,
        _ => return,
    };
    if reply["status"] != "success" || !args["root"].is_null() {
        return;
    }
    let Some(path) = args["path"].as_str().map(|path| {
        path.trim()
            .trim_start_matches("/code/")
            .trim_start_matches("./")
    }) else {
        return;
    };
    if !path.starts_with("docs/") || path.split('/').any(|part| part == "..") {
        return;
    }
    if !codebase_admin_supplies(app, sid, run, "file_edit")
        .await
        .unwrap_or(false)
    {
        return;
    }
    // The agent's Task Progress setting `doc_closeout` (on unless saved false).
    let closeout_off = async {
        let agent = session_agent_id(app, sid).await.ok()?;
        let mut scoped = app.clone();
        scoped.store = app.store.for_agent(&agent).await.ok()?;
        let (_, visibility, _) = ability_controls(&scoped, sid).await.ok()?;
        Some(doc_closeout_off(&visibility))
    };
    if Box::pin(closeout_off).await.unwrap_or(false) {
        return;
    }
    let Ok(Some(document)) = app.store.task_list(sid, run_id, None).await else {
        return;
    };
    let Ok(list) =
        serde_json::from_value::<webagent_chat::task_list::List>(document["list"].clone())
    else {
        return;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64);
    let Ok(Some((next, changes))) = webagent_chat::task_list::record_doc(&list, path, edited, now)
    else {
        return;
    };
    let marks = webagent_chat::task_list::marks(&list, &next);
    // The list is only a record of the work: a lost write leaves the call's effect intact.
    let _ = app
        .store
        .task_list_write(
            sid,
            run_id,
            pending_id,
            run["generation"].as_str().unwrap_or_default(),
            "docs",
            list.revision,
            &json!(next),
            &json!(changes),
            &marks,
        )
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_control_tools_are_administrator_tools() {
        for name in crate::source_control::TOOLS {
            assert!(
                supported_schema_name(name),
                "{name} needs an Administrator tool folder"
            );
        }
    }

    /// The worker sees the live checkout only when Codebase Admin can supply the tool to
    /// this run: not off or suppressed, and not denied to the caller. Activation is not
    /// needed. Denied, the same tool stays in the workspace.
    #[tokio::test]
    #[cfg_attr(not(administrator_pack), ignore = "needs the Administrator pack")]
    async fn checkout_grant_needs_codebase_admin_to_supply_the_call() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let revision = json!({"codebase_revision":"r"});
        let loaded = json!({"loaded_abilities":["codebase_admin"]});
        let other = json!({"loaded_abilities":[]});
        let granted = Some(json!({"codebase_revision":"r","checkout":true}));
        // Not a Codebase Admin tool, whatever is loaded.
        assert_eq!(
            checkout_grant(&app, &sid, &loaded, "web_search", Some(revision.clone())).await,
            Some(revision.clone())
        );
        assert_eq!(
            checkout_grant(&app, &sid, &loaded, "read_attachment", None).await,
            None
        );
        // Allowed but neither active nor loaded: a discoverable ability still supplies it.
        assert_eq!(
            checkout_grant(&app, &sid, &other, "shell", Some(revision.clone())).await,
            granted
        );
        // Loaded by this run, or active in the session.
        assert_eq!(
            checkout_grant(&app, &sid, &loaded, "shell", Some(revision.clone())).await,
            granted
        );
        crate::runtime_tests::activate_codebase(&app, &sid).await;
        assert_eq!(
            checkout_grant(&app, &sid, &other, "file_read", None).await,
            Some(json!({"checkout":true}))
        );
        // Denied to the caller: no grant even while active and loaded.
        let mut levels = app.store.capability_levels("shared_default").await.unwrap();
        // Narrow from the bottom up: a save never leaves a lower level above a higher one.
        for id in ["visitor", "member", "operator"] {
            let mut level = levels.levels[id].clone();
            // A level narrows an ability by switching it off.
            level.ability_exposure.insert(
                "codebase_admin".into(),
                crate::access::capabilities::Exposure::Off,
            );
            levels = app
                .store
                .save_capability_level("shared_default", level, levels.revision)
                .await
                .unwrap();
        }
        assert_eq!(
            checkout_grant(&app, &sid, &loaded, "shell", Some(revision.clone())).await,
            Some(revision)
        );
    }

    #[test]
    #[cfg_attr(not(administrator_pack), ignore = "needs the Administrator pack")]
    fn process_schemas_cover_every_administrator_tool() {
        let names: Vec<_> = schemas()
            .iter()
            .map(|schema| schema["name"].clone())
            .collect();
        let expected: Vec<_> = webagent_administration::tools::TOOLS
            .map(Value::from)
            .to_vec();
        assert_eq!(names, expected);
    }
}

/// Whether an agent's ability `visibility` turns doc recording off: only a saved Task Progress
/// `doc_closeout` of false does; missing means on.
fn doc_closeout_off(visibility: &serde_json::Value) -> bool {
    visibility["settings"]["task_progress"]["doc_closeout"] == false
}

#[cfg(test)]
mod doc_closeout_tests {
    use super::doc_closeout_off;
    use serde_json::json;

    /// Doc recording is on by default and off only when Doc Closeout is saved off.
    #[test]
    fn doc_recording_stops_only_when_switched_off() {
        assert!(!doc_closeout_off(&json!({})));
        assert!(!doc_closeout_off(&json!({"settings":{"task_progress":{}}})));
        assert!(!doc_closeout_off(
            &json!({"settings":{"task_progress":{"doc_closeout":true}}})
        ));
        assert!(doc_closeout_off(
            &json!({"settings":{"task_progress":{"doc_closeout":false}}})
        ));
    }
}
