//! The v3 tool worker. It owns the tool socket the API and loop call and accepts only the
//! application identity. File tools ([`files`]), workspace commands ([`commands`]),
//! terminals, preview tunnels, ability plugins and the private browsers ([`browser`]) all
//! run here; a request for any other tool fails as unknown.
pub mod browser;
pub mod commands;
pub mod files;
pub mod git;
pub mod jobs;
pub mod launch;
pub mod limits;
pub mod manager;
pub mod plugins;
pub mod runner;
pub mod sandbox;
pub mod sandbox_tools;
pub mod terminal;
pub mod tunnel;
pub mod workspaces;

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Notify;

/// The argument names worker tool `tool` accepts, from the same lists its runtime check
/// uses; `None` for a tool that checks no allowlist (it reads only the names it uses) or
/// is not a worker tool. A test holds these equal to each tool.json.
#[must_use]
pub fn argument_names(tool: &str) -> Option<Vec<&'static str>> {
    terminal::arguments(tool)
        .or_else(|| tunnel::arguments(tool))
        .or_else(|| git::arguments(tool))
        .map(<[&str]>::to_vec)
        .or_else(|| browser::rules::arguments(tool))
}

/// What a call answers while the shutoff switch is on, as during a release.
pub(crate) const PAUSED: &str = "Tools are switched off right now, mostly for a moment while an update goes live, so this call did nothing. Call it again in about a minute; if it stays so, tell the user.";

/// Longest request line accepted.
const REQUEST_LIMIT: u64 = 2 * 1024 * 1024;
/// A caller has this long to send its request line.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Where the worker listens and whom it serves.
#[derive(Debug, Clone)]
pub struct Config {
    /// The socket the API and loop connect to.
    pub socket: PathBuf,
    /// The only caller UID served; other callers are disconnected unanswered.
    pub client_uid: u32,
    /// Where the native file tools work.
    pub files: files::Roots,
    /// The per-command supervisor: its executable and leading arguments.
    pub runner: Vec<String>,
    /// The per-plugin supervisor: its executable and leading arguments.
    pub plugin_runner: Vec<String>,
    /// Where published ability packages live.
    pub packages: plugins::Packages,
    /// Where private browsers keep their state and which app origin they may sign in to.
    pub browser: browser::Settings,
}

impl Config {
    /// Reads `V3_TOOL_SOCKET` and `V3_TOOL_CLIENT_UID`, defaulting to the container layout.
    ///
    /// # Errors
    /// When `V3_TOOL_CLIENT_UID` is not a number.
    pub fn from_env() -> io::Result<Self> {
        let client_uid = std::env::var("V3_TOOL_CLIENT_UID")
            .unwrap_or_else(|_| "1100".into())
            .parse()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid client UID"))?;
        Ok(Self {
            socket: std::env::var_os("V3_TOOL_SOCKET").map_or_else(
                || webagent_configuration::paths::runtime().join("worker/tools.sock"),
                PathBuf::from,
            ),
            client_uid,
            files: files::Roots::container(),
            // The app executable's supervisor mode, dispatched before its async runtime.
            runner: vec!["/usr/local/bin/webagent-v3".into(), "--tool-runner".into()],
            plugin_runner: vec![
                "/usr/local/bin/webagent-v3".into(),
                "--plugin-runner".into(),
            ],
            packages: plugins::Packages::container(),
            browser: browser::Settings::container(),
        })
    }
}

/// Serves the tool socket until the listener fails.
///
/// # Errors
/// When the socket cannot be replaced, bound or given its mode.
pub fn serve(config: Config) -> impl std::future::Future<Output = io::Result<()>> + Send {
    webagent_boundary::future(serve_body(config))
}
async fn serve_body(config: Config) -> io::Result<()> {
    match std::fs::remove_file(&config.socket) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let listener = UnixListener::bind(&config.socket)?;
    std::fs::set_permissions(&config.socket, std::fs::Permissions::from_mode(0o660))?;
    let active = Arc::new(Active::default());
    let persistent = Arc::new(Persistent::new(&config));
    let jobs = Arc::new(jobs::Jobs::default());
    {
        // C6: preview ports go back once nothing runs in their workspace (checked each minute).
        let (active, persistent, files) = (
            Arc::clone(&active),
            Arc::clone(&persistent),
            config.files.clone(),
        );
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(60)).await;
                release_ports(&files, &active, &persistent).await;
            }
        });
    }
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            // Running out of descriptors is temporary; keep serving.
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        if !stream
            .peer_cred()
            .is_ok_and(|peer| peer.uid() == config.client_uid)
        {
            continue;
        }
        let config = config.clone();
        let active = Arc::clone(&active);
        let persistent = Arc::clone(&persistent);
        let jobs = Arc::clone(&jobs);
        tokio::spawn(async move {
            // A failed write means the caller left; there is nobody to tell.
            let _ = handle(stream, &config, &active, &persistent, &jobs).await;
        });
    }
}

/// Terminals, preview tunnels and private browsers outlive their calls: one registry of
/// each per worker.
struct Persistent {
    terminals: Arc<terminal::Terminals>,
    tunnels: tunnel::Tunnels,
    browsers: Arc<browser::Browsers>,
}

impl Persistent {
    fn new(config: &Config) -> Self {
        let terminals = Arc::new(terminal::Terminals::default());
        let registry = Arc::clone(&terminals);
        let claims = config.files.port_claims.clone();
        // A preview serves only one of the workspace's own ports that one of its running
        // terminals listens on.
        let validator: tunnel::Validator = Arc::new(move |base: PathBuf, port: u16| {
            let registry = Arc::clone(&registry);
            let claims = claims.clone();
            Box::pin(async move {
                let owned = {
                    let base = base.clone();
                    tokio::task::spawn_blocking(move || commands::network_ports(&claims, &base))
                        .await
                };
                if !matches!(owned, Ok(Ok(ports)) if ports.contains(&port)) {
                    return false;
                }
                let roots = registry.roots(&base).await;
                tokio::task::spawn_blocking(move || tunnel::terminal_listens(&roots, port))
                    .await
                    .unwrap_or(false)
            })
        });
        Self {
            terminals,
            tunnels: tunnel::Tunnels::new("/usr/local/bin/cloudflared".into(), validator),
            browsers: Arc::new(browser::Browsers::new(config.browser.clone())),
        }
    }
}

/// The workspace folder a control request names, when it exists. Run stop and resource
/// counts work while execution is disabled and never create a workspace.
fn existing_workspace(roots: &files::Roots, request: &Value) -> Option<PathBuf> {
    let session = request["workspace"].as_str()?;
    let parsed = uuid::Uuid::parse_str(session).ok()?;
    if parsed.hyphenated().to_string() != session {
        return None;
    }
    let path = std::fs::canonicalize(&roots.workspaces).ok()?.join(session);
    path.is_dir().then_some(path)
}

/// Releases the preview port claims of workspaces with no running command, terminal or tunnel
/// that were not used for [`commands::CLAIM_IDLE`] (see [`commands::release_idle_ports`]).
async fn release_ports(roots: &files::Roots, active: &Active, persistent: &Persistent) {
    let workspaces = {
        let root = roots.workspaces.clone();
        tokio::task::spawn_blocking(move || -> Vec<(String, PathBuf, String)> {
            let Ok(root) = std::fs::canonicalize(root) else {
                return Vec::new();
            };
            std::fs::read_dir(&root)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|entry| {
                    let base = entry.path();
                    let sid = entry.file_name().to_str()?.to_owned();
                    let name = commands::claim_name(&base).ok()?;
                    Some((sid, base, name))
                })
                .collect()
        })
        .await
        .unwrap_or_default()
    };
    let busy: std::collections::HashSet<String> = workspaces
        .into_iter()
        .filter(|(sid, base, _)| {
            active.busy(sid)
                || persistent.terminals.count(base) > 0
                || persistent.tunnels.count(base) > 0
        })
        .map(|(_, _, name)| name)
        .collect();
    let claims = roots.port_claims.clone();
    let _ = tokio::task::spawn_blocking(move || commands::release_idle_ports(&claims, &busy)).await;
}

/// Where the Sandbox ability publishes each session's folder size.
fn sandbox_usage(roots: &files::Roots) -> PathBuf {
    roots.port_claims.with_file_name("sandbox-usage.json")
}

/// Removes the workspaces of sessions `keep` does not list (see [`workspaces::orphans`]),
/// skipping any with a running command, terminal or tunnel, and drops their Sandbox usage.
/// Returns how many it removed.
async fn sweep_workspaces(
    roots: &files::Roots,
    keep: &[String],
    active: &Active,
    persistent: &Persistent,
) -> usize {
    let Ok(root) = std::fs::canonicalize(&roots.workspaces) else {
        return 0;
    };
    let candidates = {
        let (root, keep) = (root.clone(), keep.to_vec());
        tokio::task::spawn_blocking(move || workspaces::orphans(&root, &keep, workspaces::MIN_AGE))
            .await
            .unwrap_or_default()
    };
    let mut removed = 0;
    for base in candidates {
        let sid = base
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        if active.busy(&sid)
            || persistent.terminals.count(&base) > 0
            || persistent.tunnels.count(&base) > 0
        {
            continue;
        }
        // remove_dir_all never follows a symbolic link, so nothing outside the workspace
        // root is touched.
        if matches!(
            tokio::task::spawn_blocking(move || std::fs::remove_dir_all(base)).await,
            Ok(Ok(()))
        ) {
            removed += 1;
        }
    }
    let usage = sandbox_usage(roots);
    let keep = keep.to_vec();
    let _ = tokio::task::spawn_blocking(move || {
        sandbox_tools::forget_usage(&usage, |session| {
            !keep.iter().any(|kept| kept == session) && !root.join(session).is_dir()
        })
    })
    .await;
    removed
}

/// The commands running in each workspace, so a run stop can end them.
/// A running command's workspace and its stop signal.
type Running = (String, Arc<Notify>);

#[derive(Default)]
struct Active {
    /// The last call number handed out, and the running commands by number.
    calls: Mutex<(u64, HashMap<u64, Running>)>,
}

impl Active {
    fn start(&self, workspace: &str) -> (u64, Arc<Notify>) {
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        calls.0 += 1;
        let (id, stop) = (calls.0, Arc::new(Notify::new()));
        calls
            .1
            .insert(id, (workspace.to_owned(), Arc::clone(&stop)));
        (id, stop)
    }

    fn end(&self, id: u64) {
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        calls.1.remove(&id);
    }

    /// Whether a command is running in `workspace`.
    fn busy(&self, workspace: &str) -> bool {
        let calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        calls.1.values().any(|(owner, _)| owner == workspace)
    }

    /// Stops every command in `workspace`; a stop sent before the command waits is kept.
    fn stop(&self, workspace: &str) {
        let calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        for (owner, stop) in calls.1.values() {
            if owner == workspace {
                stop.notify_one();
            }
        }
    }
}

/// Removes a command from [`Active`] however its call ends.
struct Registered<'a> {
    active: &'a Active,
    id: u64,
}

impl Drop for Registered<'_> {
    fn drop(&mut self) {
        self.active.end(self.id);
    }
}

/// The `name` of a resume sent by a restarted caller (W1 part B); the call's own tool is in
/// `resume_name`. No tool has this name, so a worker without resume support refuses it.
pub const RESUME_TOOL: &str = "worker_job_resume";

/// The caller's side of one call: the socket's write half and, for an acknowledged call,
/// its entry in the job table, which stores the result before it is written.
struct Reply<'a> {
    writer: tokio::net::unix::OwnedWriteHalf,
    job: Option<jobs::Entry<'a>>,
}

async fn write_reply(reply: &mut Reply<'_>, id: &Value, result: Value) -> io::Result<()> {
    let envelope = json!({"version":2,"id":id,"result":result});
    let mut line = envelope.to_string().into_bytes();
    if let Some(job) = reply.job.take() {
        job.finish(&envelope["result"], line.len());
    }
    line.push(b'\n');
    reply.writer.write_all(&line).await?;
    reply.writer.shutdown().await
}

/// The acknowledgement line: the call is registered and has not started.
async fn acknowledge(reply: &mut Reply<'_>, id: &str, instance: &str) -> io::Result<()> {
    let mut line = json!({"version":2,"id":id,"ack":true,"instance":instance})
        .to_string()
        .into_bytes();
    line.push(b'\n');
    reply.writer.write_all(&line).await?;
    reply.writer.flush().await
}

/// Answers one call. A caller that hangs up (or sends more) before the reply stops its
/// command, plugin or browser call. A file call always completes, so a write is never
/// left half done. An unknown tool or a request outside protocol 2 fails unanswered by
/// any tool. A request with `"ack": true` is registered in [`jobs`] and acknowledged
/// before anything runs; when the acknowledgement cannot be written nothing runs. A
/// `"resume": true` request, or a repeat of a known id, never runs: it gets the earlier
/// call's result.
async fn handle(
    client: UnixStream,
    config: &Config,
    active: &Active,
    persistent: &Persistent,
    jobs: &jobs::Jobs,
) -> io::Result<()> {
    let (client_read, client_write) = client.into_split();
    let mut client_write = Reply {
        writer: client_write,
        job: None,
    };
    let mut client_read = BufReader::new(client_read);
    let mut request = Vec::new();
    let problem = {
        let mut limited = (&mut client_read).take(REQUEST_LIMIT + 1);
        let read = limited.read_until(b'\n', &mut request);
        match tokio::time::timeout(REQUEST_TIMEOUT, read).await {
            Err(_) => Some(""),
            Ok(Err(_)) => Some("Request unreadable"),
            Ok(Ok(_)) if request.len() as u64 > REQUEST_LIMIT => Some("Request too large"),
            Ok(Ok(_)) => None,
        }
    };
    if let Some(problem) = problem {
        return reply(&mut client_write, None, problem).await;
    }
    let parsed = serde_json::from_slice::<Value>(&request)
        .ok()
        .filter(|request| request["version"] == 2);
    let name = parsed
        .as_ref()
        .and_then(|request| request["name"].as_str())
        .unwrap_or_default();
    let tracked = parsed
        .as_ref()
        .filter(|request| request["ack"] == true || request["resume"] == true);
    if let Some((request, id)) = tracked.and_then(|r| Some((r, r["id"].as_str()?))) {
        jobs.limit(&request["job_table"]);
        let workspace = request["workspace"].as_str().unwrap_or_default();
        let resume = request["resume"] == true;
        // A caller resuming after its own restart (W1 part B) names the call's tool in
        // `resume_name` and sends `name` [`RESUME_TOOL`], which no worker runs: a worker that
        // ignores `resume` answers "Unknown tool" instead of running the call again.
        let job_name = match request["resume_name"].as_str() {
            Some(original) if resume => original,
            _ => name,
        };
        match jobs.admit(id, workspace, job_name, resume) {
            jobs::Admission::Run(entry) => {
                if acknowledge(&mut client_write, id, jobs.instance())
                    .await
                    .is_err()
                {
                    // The caller is gone and saw no acknowledgement: nothing runs.
                    entry.not_started();
                    return Ok(());
                }
                client_write.job = Some(entry);
            }
            jobs::Admission::Resume(resume) => {
                acknowledge(&mut client_write, id, jobs.instance()).await?;
                // A resume's hang-up ends only its wait, never the call it waits for.
                let result = tokio::select! {
                    result = jobs.outcome(id, resume) => result,
                    () = hang_up(&mut client_read) => return Ok(()),
                };
                return write_reply(&mut client_write, &request["id"], result).await;
            }
        }
    }
    if let Some(parsed) = parsed.as_ref().filter(|_| files::handles(name)) {
        let roots = config.files.clone();
        let request = parsed.clone();
        let result = tokio::task::spawn_blocking(move || files::call(&roots, &request))
            .await
            .unwrap_or_else(|_| json!({"status":"failed","output":"File tool failed"}));
        return write_reply(&mut client_write, &parsed["id"], result).await;
    }
    if let Some(parsed) = parsed.as_ref().filter(|_| git::handles(name)) {
        let workspace = parsed["workspace"].as_str().unwrap_or_default();
        let (id, stop) = active.start(workspace);
        let _registered = Registered { active, id };
        let result = tokio::select! {
            result = git_call(&config.files, parsed) => result,
            () = hang_up(&mut client_read) => return Ok(()),
            // A call its workspace's run stop cancelled.
            () = stop.notified() => json!({"status":"failed","output":"Session not found"}),
        };
        return write_reply(&mut client_write, &parsed["id"], result).await;
    }
    if let Some(parsed) = parsed.as_ref().filter(|_| {
        matches!(
            name,
            "administrator_file_manager" | "administrator_file_git"
        )
    }) {
        let workspace = parsed["workspace"].as_str().unwrap_or_default();
        let (id, stop) = active.start(workspace);
        let _registered = Registered { active, id };
        let result = tokio::select! {
            result = file_manager_call(&config.files, parsed) => result,
            () = hang_up(&mut client_read) => return Ok(()),
            () = stop.notified() => json!({"status":"failed","output":"Session not found"}),
        };
        return write_reply(&mut client_write, &parsed["id"], result).await;
    }
    if let Some(parsed) = parsed.as_ref().filter(|_| sandbox_tools::handles(name)) {
        let workspace = parsed["workspace"].as_str().unwrap_or_default();
        let (id, stop) = active.start(workspace);
        let _registered = Registered { active, id };
        let result = tokio::select! {
            result = sandbox_tools::call(&config.files, &config.runner, parsed) => result,
            () = hang_up(&mut client_read) => return Ok(()),
            () = stop.notified() => json!({"status":"failed","output":"Session not found"}),
        };
        return write_reply(&mut client_write, &parsed["id"], result).await;
    }
    if let Some(parsed) = parsed.as_ref().filter(|_| commands::handles(name)) {
        let workspace = parsed["workspace"].as_str().unwrap_or_default();
        let (id, stop) = active.start(workspace);
        let _registered = Registered { active, id };
        // Dropping the call (hang-up or run stop) ends the command's session.
        let result = tokio::select! {
            result = commands::call(&config.files, &config.runner, parsed) => result,
            () = hang_up(&mut client_read) => return Ok(()),
            // A call its workspace's run stop cancelled.
            () = stop.notified() => json!({"status":"failed","output":"Session not found"}),
        };
        return write_reply(&mut client_write, &parsed["id"], result).await;
    }
    if let Some(parsed) = parsed.as_ref().filter(|_| name == plugins::TOOL) {
        let workspace = parsed["workspace"].as_str().unwrap_or_default();
        let (id, stop) = active.start(workspace);
        let _registered = Registered { active, id };
        let result = tokio::select! {
            result = plugin_call(config, parsed) => result,
            () = hang_up(&mut client_read) => return Ok(()),
            () = stop.notified() => json!({"status":"failed","output":"Session not found"}),
        };
        return write_reply(&mut client_write, &parsed["id"], result).await;
    }
    if let Some(parsed) = parsed
        .as_ref()
        .filter(|_| terminal::handles(name) || tunnel::handles(name))
    {
        // Bounded calls (a wait lasts at most 30 s); an open is never abandoned halfway.
        let result = persistent_call(config, persistent, parsed).await;
        return write_reply(&mut client_write, &parsed["id"], result).await;
    }
    if let Some(parsed) = parsed.as_ref().filter(|_| browser::handles(name)) {
        if name == "browser_protocol" {
            let output = json!({"protocol":1,"interface":1,"stateful":true});
            let result = protocol(&config.files, output).await;
            return write_reply(&mut client_write, &parsed["id"], result).await;
        }
        let workspace = parsed["workspace"].as_str().unwrap_or_default();
        let (id, stop) = active.start(workspace);
        let _registered = Registered { active, id };
        // A call that ends early closes the session's browser; a screenshot read holds no
        // browser.
        let cancel = || async {
            if name != "administrator_artifact_get" {
                persistent.browsers.close(workspace).await;
            }
        };
        let result = tokio::select! {
            result = browser_call(config, persistent, parsed) => result,
            () = hang_up(&mut client_read) => {
                cancel().await;
                return Ok(());
            }
            () = stop.notified() => {
                cancel().await;
                json!({"status":"failed","output":"Session not found"})
            }
        };
        return write_reply(&mut client_write, &parsed["id"], result).await;
    }
    if let Some(parsed) = parsed
        .as_ref()
        .filter(|_| name == "administrator_resources")
    {
        // Counts the resources that survive a conversation stop.
        let (terminals, tunnels) = match existing_workspace(&config.files, parsed) {
            Some(base) => (
                persistent.terminals.count(&base),
                persistent.tunnels.count(&base),
            ),
            None => (0, 0),
        };
        let result = json!({"status":"success","output":{"terminals":terminals,"tunnels":tunnels}});
        return write_reply(&mut client_write, &parsed["id"], result).await;
    }
    if let Some(parsed) = parsed
        .as_ref()
        .filter(|_| name == "administrator_browser_purge")
    {
        // The chat session was deleted: its private browser folder and its workspace go
        // with it, after its commands, terminals and tunnels stop.
        if let Some(sid) = parsed["workspace"].as_str() {
            active.stop(sid);
            persistent.browsers.purge(sid).await;
        }
        let mut result = json!({"status":"success"});
        if let Some(sid) = parsed["workspace"].as_str().map(str::to_owned) {
            let usage = sandbox_usage(&config.files);
            let _ = tokio::task::spawn_blocking(move || {
                sandbox_tools::forget_usage(&usage, |session| session == sid)
            })
            .await;
        }
        if let Some(base) = existing_workspace(&config.files, parsed) {
            persistent.terminals.close_all(&base).await;
            persistent.tunnels.close_workspace(&base).await;
            // remove_dir_all never follows a symbolic link, so nothing outside the
            // workspace root is touched.
            let removed = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(base)).await;
            if !matches!(removed, Ok(Ok(()))) {
                result = json!({"status":"failed","output":"Workspace could not be removed"});
            }
        }
        return write_reply(&mut client_write, &parsed["id"], result).await;
    }
    if let Some(parsed) = parsed
        .as_ref()
        .filter(|_| name == "administrator_browser_sweep")
    {
        // Every chat session that still exists, from the API at startup; other folders
        // are orphans of deletions made before folders were deleted with their session.
        let keep: Option<Vec<String>> = parsed["arguments"]["keep"].as_array().map(|keep| {
            keep.iter()
                .filter_map(|sid| sid.as_str().map(str::to_owned))
                .collect()
        });
        let result = match keep {
            Some(keep) => {
                let removed = persistent.browsers.sweep(&keep).await;
                let workspaces = sweep_workspaces(&config.files, &keep, active, persistent).await;
                json!({"status":"success","output":{"removed":removed,"workspaces_removed":workspaces}})
            }
            None => json!({"status":"error","output":"keep list required"}),
        };
        return write_reply(&mut client_write, &parsed["id"], result).await;
    }
    if let Some(parsed) = parsed
        .as_ref()
        .filter(|_| name == "ability_plugins_protocol")
    {
        // The ability plugin contract the broker checks before a hot swap.
        let output = json!({"protocol":1,"catalog":1,"dispatch":1});
        let result = protocol(&config.files, output).await;
        return write_reply(&mut client_write, &parsed["id"], result).await;
    }
    if let Some(parsed) = parsed.as_ref().filter(|_| name == "run_stop") {
        // Stops the workspace's commands, terminals, tunnels and browsers.
        if let Some(workspace) = parsed["workspace"].as_str() {
            active.stop(workspace);
        }
        if let Some(base) = existing_workspace(&config.files, parsed) {
            persistent.terminals.close_all(&base).await;
            persistent.tunnels.close_workspace(&base).await;
            if let Some(sid) = base.file_name().and_then(|name| name.to_str()) {
                persistent.browsers.close(sid).await;
            }
        }
        return write_reply(
            &mut client_write,
            &parsed["id"],
            json!({"status":"success"}),
        )
        .await;
    }
    let id = serde_json::from_slice::<Value>(&request)
        .ok()
        .and_then(|value| value.get("id").cloned());
    let problem = if parsed.is_some() {
        "Unknown tool"
    } else {
        "Worker RPC protocol 2 required; no operation dispatched"
    };
    reply(&mut client_write, id, problem).await
}

/// Admits and runs one Git Control request or repository watch.
async fn git_call(roots: &files::Roots, request: &Value) -> Value {
    let admitted = {
        let roots = roots.clone();
        let request = request.clone();
        tokio::task::spawn_blocking(move || {
            files::admit(&roots, &request)
                .map(|(base, _, _)| base)
                .map_err(|failure| files::failed(&failure))
        })
        .await
    };
    let base = match admitted {
        Ok(Ok(base)) => base,
        Ok(Err(failed)) => return failed,
        Err(_) => return json!({"status":"failed","output":"Git admission failed"}),
    };
    if request["name"] == "administrator_git_watch" {
        return git::watch(&base).await;
    }
    let name = request["name"].as_str().unwrap_or_default();
    let empty = json!({});
    let args = request.get("arguments").unwrap_or(&empty);
    git::execute(
        &base,
        name,
        args,
        request.get("trusted").unwrap_or(&Value::Null),
    )
    .await
}

/// Admits and runs one administrator File Manager request on the live checkout. The host
/// admits only an administrator; the worker confines every path to the checkout.
async fn file_manager_call(roots: &files::Roots, request: &Value) -> Value {
    let admitted = {
        let roots = roots.clone();
        let request = request.clone();
        tokio::task::spawn_blocking(move || {
            files::admit(&roots, &request)
                .map(|_| ())
                .map_err(|failure| files::failed(&failure))
        })
        .await
    };
    match admitted {
        Ok(Ok(())) => {}
        Ok(Err(failed)) => return failed,
        Err(_) => return json!({"status":"failed","output":"File Manager admission failed"}),
    }
    let empty = json!({});
    let args = request.get("arguments").unwrap_or(&empty);
    let root = roots.live_checkout.clone();
    if request["name"] == "administrator_file_git" {
        return git::manager::action(&root, args, request.get("trusted").unwrap_or(&Value::Null))
            .await;
    }
    let args = args.clone();
    tokio::task::spawn_blocking(move || manager::execute(&root, &args))
        .await
        .unwrap_or_else(|_| json!({"status":"error","output":"File Manager operation failed"}))
}

/// A contract the broker checks before a hot swap, `output`, behind the same shutoff
/// switch as every call.
async fn protocol(roots: &files::Roots, output: Value) -> Value {
    let control = roots.control.clone();
    let admitted = tokio::task::spawn_blocking(move || -> io::Result<bool> {
        let lock = std::fs::File::open(control.join("dispatch.lock"))?;
        rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive)?;
        Ok(std::fs::read_to_string(control.join("shutoff"))?.trim() == "0")
    })
    .await;
    match admitted {
        Ok(Ok(true)) => json!({"status":"success","output":output}),
        Ok(Ok(false)) => {
            json!({"status":"failed","error_kind":"execution_disabled","output":PAUSED})
        }
        Ok(Err(error)) => json!({"status":"failed","output":error.to_string()}),
        Err(_) => json!({"status":"failed","output":"Protocol admission failed"}),
    }
}

/// Admits and runs one browser request in the session's private browser.
async fn browser_call(config: &Config, persistent: &Persistent, request: &Value) -> Value {
    let admitted = {
        let roots = config.files.clone();
        let request = request.clone();
        tokio::task::spawn_blocking(move || {
            files::admit(&roots, &request)
                .map(|(base, _, _)| base)
                .map_err(|failure| files::failed(&failure))
        })
        .await
    };
    let base = match admitted {
        Ok(Ok(base)) => base,
        Ok(Err(failed)) => return failed,
        Err(_) => return json!({"status":"failed","output":"Browser admission failed"}),
    };
    let name = request["name"].as_str().unwrap_or_default();
    let empty = json!({});
    let args = request.get("arguments").unwrap_or(&empty);
    let Some(supervisor) = config.runner.first() else {
        return json!({"status":"failed","output":"Browser supervisor not configured"});
    };
    persistent
        .browsers
        .call(
            supervisor,
            name,
            args,
            &base,
            request.get("trusted").unwrap_or(&Value::Null),
        )
        .await
}

/// Admits and runs one terminal or preview tunnel request.
async fn persistent_call(config: &Config, persistent: &Persistent, request: &Value) -> Value {
    let admitted = {
        let roots = config.files.clone();
        let request = request.clone();
        tokio::task::spawn_blocking(move || {
            files::admit(&roots, &request)
                .map(|(base, _, _)| base)
                .map_err(|failure| files::failed(&failure))
        })
        .await
    };
    let base = match admitted {
        Ok(Ok(base)) => base,
        Ok(Err(failed)) => return failed,
        Err(_) => return json!({"status":"failed","output":"Terminal admission failed"}),
    };
    let name = request["name"].as_str().unwrap_or_default();
    let empty = json!({});
    let args = request.get("arguments").unwrap_or(&empty);
    if tunnel::handles(name) {
        return persistent.tunnels.execute(name, args, &base).await;
    }
    let ports = {
        let claims = config.files.port_claims.clone();
        let base = base.clone();
        tokio::task::spawn_blocking(move || commands::network_ports(&claims, &base)).await
    };
    let supervisor = config
        .runner
        .first()
        .cloned()
        .into_iter()
        .chain(["--terminal-supervisor".to_owned()])
        .collect();
    let limits_path = config.files.command_limits.clone();
    let launch = move || match ports {
        Ok(Ok(ports)) => Ok(terminal::Launch {
            supervisor,
            ports,
            limits: limits::CommandLimits::for_request(request, &limits_path),
        }),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err("Port claim failed".to_owned()),
    };
    match persistent
        .terminals
        .execute(name, args, &base, launch)
        .await
    {
        Ok(output) => json!({"status":"success","output":output}),
        Err(output) => json!({"status":"failed","output":output}),
    }
}

/// Admits and runs one `ability_plugin_invoke` request.
async fn plugin_call(config: &Config, request: &Value) -> Value {
    let binding = &request["trusted"]["ability_plugin"];
    if !binding.is_object() {
        return json!({"status":"failed","output":"Trusted plugin binding required"});
    }
    let admitted = {
        let roots = config.files.clone();
        let request = request.clone();
        tokio::task::spawn_blocking(move || {
            files::admit(&roots, &request)
                .map(|(base, _, _)| base)
                .map_err(|failure| files::failed(&failure))
        })
        .await
    };
    let base = match admitted {
        Ok(Ok(base)) => base,
        Ok(Err(failed)) => return failed,
        Err(_) => return json!({"status":"failed","output":"Plugin admission failed"}),
    };
    let args = request
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    plugins::invoke(
        &config.packages,
        &config.plugin_runner,
        binding,
        &args,
        &base,
    )
    .await
    .unwrap_or_else(|refused| json!({"status":"failed","output":refused.to_string()}))
}

/// Completes when the caller closes its side or sends anything after its request.
async fn hang_up(reader: &mut (impl AsyncRead + Unpin)) {
    let mut byte = [0_u8; 1];
    let _ = reader.read(&mut byte).await;
}

/// Writes the worker's failure envelope for a call that never reached a tool.
async fn reply(reply: &mut Reply<'_>, id: Option<Value>, output: &str) -> io::Result<()> {
    let id = id.unwrap_or(Value::Null);
    write_reply(reply, &id, json!({"status":"failed","output":output})).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    struct Fixture {
        _dir: tempfile::TempDir,
        socket: PathBuf,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().expect("temporary directory");
        let config = test_config(&dir);
        let socket = config.socket.clone();
        tokio::spawn(serve(config));
        Fixture { _dir: dir, socket }
    }

    fn test_config(dir: &tempfile::TempDir) -> Config {
        let socket = dir.path().join("tools.sock");
        let control = dir.path().join("control");
        std::fs::create_dir_all(&control).expect("control");
        std::fs::write(control.join("dispatch.lock"), "").expect("lock");
        std::fs::write(control.join("shutoff"), "0").expect("shutoff");
        std::fs::create_dir_all(dir.path().join("workspaces")).expect("workspaces");
        let config = Config {
            files: files::Roots {
                workspaces: dir.path().join("workspaces"),
                live_checkout: dir.path().join("absent-checkout"),
                control,
                context_config: dir.path().join("absent-context.json"),
                port_claims: dir.path().join("port-claims"),
                command_limits: dir.path().join("absent-limits.json"),
            },
            runner: vec!["/nonexistent-runner".into()],
            plugin_runner: vec!["/nonexistent-runner".into()],
            packages: plugins::Packages::container(),
            browser: browser::Settings {
                root: dir.path().join("browser"),
                origin: "http://127.0.0.1:9".into(),
                host: None,
                sandbox: false,
            },
            socket: socket.clone(),
            // The test process owns the directory it just created.
            client_uid: std::fs::metadata(dir.path()).expect("directory").uid(),
        };
        config
    }

    async fn connect(path: &Path) -> UnixStream {
        for _ in 0..100 {
            if let Ok(stream) = UnixStream::connect(path).await {
                return stream;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("worker socket never appeared");
    }

    async fn read_line(stream: &mut UnixStream) -> Value {
        let mut line = Vec::new();
        BufReader::new(stream)
            .read_until(b'\n', &mut line)
            .await
            .expect("reply");
        serde_json::from_slice(&line).expect("reply is JSON")
    }

    #[tokio::test]
    async fn a_file_tool_runs_in_the_worker_without_the_python_worker() {
        let fixture = fixture();
        let mut client = connect(&fixture.socket).await;
        let request = json!({"version":2,"id":"n","name":"file_list",
            "workspace":"2244991a-c2e3-415b-ae5c-054570c91d32","arguments":{"path":"."}});
        client
            .write_all(format!("{request}\n").as_bytes())
            .await
            .expect("request");
        let reply = read_line(&mut client).await;
        assert_eq!(reply["id"], "n");
        assert_eq!(reply["result"]["status"], "success", "{reply}");
        assert_eq!(reply["result"]["implementation_version"], "2.0.0");
    }

    async fn call(socket: &Path, request: Value) -> Value {
        let mut client = connect(socket).await;
        client
            .write_all(format!("{request}\n").as_bytes())
            .await
            .expect("request");
        read_line(&mut client).await
    }

    const WORKSPACE: &str = "2244991a-c2e3-415b-ae5c-054570c91d32";

    /// Runs one call through [`handle`] on a socket pair: the request is written first,
    /// then the client side is kept (`Some`) or closed before the worker reads it.
    async fn handled(
        config: &Config,
        jobs: &jobs::Jobs,
        request: &Value,
        keep_client: bool,
    ) -> Option<Vec<Value>> {
        let (mut client, worker) = UnixStream::pair().expect("pair");
        client
            .write_all(format!("{request}\n").as_bytes())
            .await
            .expect("request");
        let client = keep_client.then_some(client);
        let (active, persistent) = (Active::default(), Persistent::new(config));
        let _ = handle(worker, config, &active, &persistent, jobs).await;
        let mut client = client?;
        let mut text = String::new();
        client.read_to_string(&mut text).await.expect("reply");
        Some(
            text.lines()
                .map(|line| serde_json::from_str(line).expect("JSON line"))
                .collect(),
        )
    }

    /// The workspace file the write tests use; file tools take absolute workspace paths.
    fn note(dir: &tempfile::TempDir) -> PathBuf {
        dir.path()
            .join("workspaces")
            .join(WORKSPACE)
            .join("note.txt")
    }

    fn write(note: &Path, id: &str, content: &str) -> Value {
        json!({"version":2,"id":id,"name":"file_write","workspace":WORKSPACE,
            "arguments":{"path":note,"content":content},"ack":true})
    }

    #[tokio::test]
    async fn without_ack_the_reply_is_one_line_as_before() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let (config, jobs) = (test_config(&dir), jobs::Jobs::default());
        let mut request = write(&note(&dir), "plain", "x");
        request.as_object_mut().expect("object").remove("ack");
        let lines = handled(&config, &jobs, &request, true)
            .await
            .expect("reply");
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0]["id"], "plain");
        assert_eq!(lines[0]["result"]["status"], "success", "{lines:?}");
        assert!(lines[0].get("ack").is_none());
    }

    #[tokio::test]
    async fn an_acknowledged_call_runs_once_and_a_repeat_gets_its_result() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let (config, jobs) = (test_config(&dir), jobs::Jobs::default());
        let note = note(&dir);
        let lines = handled(&config, &jobs, &write(&note, "w", "first"), true)
            .await
            .expect("reply");
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(
            lines[0],
            json!({"version":2,"id":"w","ack":true,"instance":jobs.instance()})
        );
        assert_eq!(lines[1]["result"]["status"], "success", "{lines:?}");
        assert_eq!(std::fs::read_to_string(&note).expect("note"), "first");
        // The same id again does not write again: it answers the stored result.
        std::fs::write(&note, "changed since").expect("change");
        let again = handled(&config, &jobs, &write(&note, "w", "first"), true)
            .await
            .expect("reply");
        assert_eq!(again, lines);
        assert_eq!(
            std::fs::read_to_string(&note).expect("note"),
            "changed since"
        );
        // A resume of an unknown id runs nothing.
        let mut resume = write(&note, "other", "never");
        resume["resume"] = json!(true);
        let unknown = handled(&config, &jobs, &resume, true).await.expect("reply");
        assert_eq!(unknown[1]["result"]["error_kind"], "unknown_job");
        assert_eq!(
            std::fs::read_to_string(&note).expect("note"),
            "changed since"
        );
    }

    #[tokio::test]
    async fn a_caller_gone_before_the_acknowledgement_gets_nothing_run() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let (config, jobs) = (test_config(&dir), jobs::Jobs::default());
        let note = note(&dir);
        // The client closes before the worker reads: the acknowledgement write fails.
        assert!(handled(&config, &jobs, &write(&note, "gone", "x"), false)
            .await
            .is_none());
        assert!(!note.exists(), "nothing ran without a sent acknowledgement");
        // A retry with the same id runs it, once.
        let lines = handled(&config, &jobs, &write(&note, "gone", "x"), true)
            .await
            .expect("reply");
        assert_eq!(lines[0]["ack"], true);
        assert_eq!(lines[1]["result"]["status"], "success", "{lines:?}");
        assert_eq!(std::fs::read_to_string(&note).expect("note"), "x");
    }

    /// The resume a caller sends after its own restart (W1 part B).
    fn restart_resume(id: &str, name: &str) -> Value {
        json!({"version":2,"id":id,"name":RESUME_TOOL,"resume_name":name,
            "workspace":WORKSPACE,"ack":true,"resume":true})
    }

    #[tokio::test]
    async fn a_resume_after_a_caller_restart_reports_the_call_and_never_runs_it() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let (config, jobs) = (test_config(&dir), jobs::Jobs::default());
        let note = note(&dir);
        // Finished, its answer lost with the caller: the stored result, not a second write.
        let first = handled(&config, &jobs, &write(&note, "done", "first"), true)
            .await
            .expect("reply");
        std::fs::write(&note, "changed since").expect("change");
        let resumed = handled(&config, &jobs, &restart_resume("done", "file_write"), true)
            .await
            .expect("reply");
        assert_eq!(resumed[0]["ack"], true);
        assert_eq!(resumed[1], first[1], "{resumed:?}");
        assert_eq!(
            std::fs::read_to_string(&note).expect("note"),
            "changed since"
        );
        // Never started (the caller was gone before the acknowledgement): no effect, and
        // the resume does not start it either.
        let other = note.with_file_name("other.txt");
        assert!(handled(&config, &jobs, &write(&other, "never", "x"), false)
            .await
            .is_none());
        for _ in 0..2 {
            let lines = handled(&config, &jobs, &restart_resume("never", "file_write"), true)
                .await
                .expect("reply");
            assert_eq!(lines[1]["result"]["error_kind"], "not_started", "{lines:?}");
            assert_eq!(lines[1]["result"]["no_effect"], true);
            assert!(!other.exists(), "a resume never runs the call");
        }
        // Unknown to this worker, or named for another tool: unknown_job, nothing runs.
        for (id, name) in [("gone", "file_write"), ("done", "shell")] {
            let lines = handled(&config, &jobs, &restart_resume(id, name), true)
                .await
                .expect("reply");
            assert_eq!(lines[1]["result"]["error_kind"], "unknown_job", "{lines:?}");
        }
        // Without `resume`, the resume tool name is refused like any unknown tool.
        let mut plain = restart_resume("plain", "file_write");
        plain.as_object_mut().expect("object").remove("resume");
        plain.as_object_mut().expect("object").remove("ack");
        let lines = handled(&config, &jobs, &plain, true).await.expect("reply");
        assert_eq!(lines[0]["result"]["output"], "Unknown tool", "{lines:?}");
    }

    #[tokio::test]
    async fn an_unknown_tool_fails_with_its_id() {
        let fixture = fixture();
        let reply = call(
            &fixture.socket,
            json!({"version":2,"id":"b","name":"retired_tool"}),
        )
        .await;
        assert_eq!(reply["id"], "b");
        assert_eq!(
            reply["result"],
            json!({"status":"failed","output":"Unknown tool"})
        );
        let old = call(&fixture.socket, json!({"id":"c","name":"file_list"})).await;
        assert_eq!(old["id"], "c");
        assert_eq!(old["result"]["status"], "failed");
    }

    #[tokio::test]
    async fn the_ability_plugin_protocol_is_answered_behind_the_shutoff_switch() {
        let fixture = fixture();
        let request = json!({"version":2,"id":"p","name":"ability_plugins_protocol",
            "workspace":"2244991a-c2e3-415b-ae5c-054570c91d32","arguments":{}});
        let reply = call(&fixture.socket, request.clone()).await;
        assert_eq!(reply["id"], "p");
        assert_eq!(
            reply["result"],
            json!({"status":"success","output":{"protocol":1,"catalog":1,"dispatch":1}})
        );
        let control = fixture.socket.parent().expect("root").join("control");
        std::fs::write(control.join("shutoff"), "1").expect("shutoff");
        let disabled = call(&fixture.socket, request).await;
        assert_eq!(
            disabled["result"],
            json!({"status":"failed","error_kind":"execution_disabled","output":PAUSED})
        );
    }

    #[tokio::test]
    async fn run_stop_succeeds_for_present_and_absent_workspaces() {
        let fixture = fixture();
        let workspace = "2244991a-c2e3-415b-ae5c-054570c91d32";
        let workspaces = fixture.socket.parent().expect("root").join("workspaces");
        for present in [false, true] {
            if present {
                std::fs::create_dir_all(workspaces.join(workspace)).expect("workspace");
            }
            let reply = call(
                &fixture.socket,
                json!({"version":2,"id":"q","name":"run_stop","workspace":workspace}),
            )
            .await;
            assert_eq!(reply["id"], "q");
            assert_eq!(reply["result"], json!({"status":"success"}));
        }
    }

    #[tokio::test]
    async fn session_purge_removes_the_workspace_and_never_follows_a_link() {
        let fixture = fixture();
        let root = fixture.socket.parent().expect("root");
        let workspaces = root.join("workspaces");
        let purge = |workspace: &str| {
            json!({"version":2,"id":"r","name":"administrator_browser_purge",
                "workspace":workspace,"arguments":{}})
        };
        let deleted = "2244991a-c2e3-415b-ae5c-054570c91d32";
        let kept = "3355aa2b-d3f4-426c-bf6d-165d81da2e43";
        for sid in [deleted, kept] {
            std::fs::create_dir_all(workspaces.join(sid).join("previews/a")).expect("nested");
            std::fs::write(workspaces.join(sid).join("previews/a/smoke.txt"), "smoke")
                .expect("smoke");
        }
        let reply = call(&fixture.socket, purge(deleted)).await;
        assert_eq!(reply["result"], json!({"status":"success"}), "{reply}");
        assert!(!workspaces.join(deleted).exists());
        assert!(workspaces.join(kept).join("previews/a/smoke.txt").is_file());
        // An absent workspace is already purged.
        let again = call(&fixture.socket, purge(deleted)).await;
        assert_eq!(again["result"], json!({"status":"success"}));
        // A workspace that is a link loses only the link.
        let outside = root.join("outside");
        std::fs::create_dir_all(&outside).expect("outside");
        std::fs::write(outside.join("keep.txt"), "keep").expect("keep");
        std::os::unix::fs::symlink(&outside, workspaces.join(deleted)).expect("link");
        let linked = call(&fixture.socket, purge(deleted)).await;
        assert_eq!(linked["result"], json!({"status":"success"}), "{linked}");
        assert!(std::fs::symlink_metadata(workspaces.join(deleted)).is_err());
        assert!(outside.join("keep.txt").is_file());
    }

    /// Worker tools that check no argument allowlist: they read only the names they use,
    /// and the engine check refuses any name their tool.json does not declare.
    const NO_ALLOWLIST: [&str; 14] = [
        "decision_candidates",
        "file_list",
        "file_read",
        "file_search",
        "file_edit",
        "file_write",
        "checkout_edit",
        "shell",
        "python",
        "sandbox_shell",
        "sandbox_python",
        "sandbox_file",
        "sandbox_element",
        "sandbox_blob",
    ];
    /// Requests the app sends itself, with no tool.json.
    const INTERNAL: [&str; 4] = [
        "administrator_git_watch",
        "administrator_artifact_get",
        "browser_protocol",
        plugins::TOOL,
    ];
    /// Known differences: (tool, name, why). Each must still differ, so a fixed one is
    /// removed here.
    const DRIFT: [(&str, &str, &str); 18] = [
        ("browser_read", "variant", "reached through browser_test, which runs as browser_read (crates/modules/browser/src/split.rs)"),
        ("browser_read", "preview_session", "reached through browser_test, which runs as browser_read (crates/modules/browser/src/split.rs)"),
        ("browser_read", "duration_ms", "reached through browser_test, which runs as browser_read (crates/modules/browser/src/split.rs)"),
        ("browser_read", "preset", "reached through browser_test, which runs as browser_read (crates/modules/browser/src/split.rs)"),
        ("browser_read", "height", "reached through browser_test, which runs as browser_read (crates/modules/browser/src/split.rs)"),
        ("browser_read", "color_scheme", "reached through browser_test, which runs as browser_read (crates/modules/browser/src/split.rs)"),
        ("browser_read", "reduced_motion", "reached through browser_test, which runs as browser_read (crates/modules/browser/src/split.rs)"),
        ("browser_read", "styles", "reached through browser_test, which runs as browser_read (crates/modules/browser/src/split.rs)"),
        ("browser_read", "points", "reached through browser_test, which runs as browser_read (crates/modules/browser/src/split.rs)"),
        ("browser_input", "vault", "reached through browser_sign_in, which runs as browser_input (crates/modules/browser/src/split.rs)"),
        ("browser_input", "totp", "reached through browser_sign_in, which runs as browser_input (crates/modules/browser/src/split.rs)"),
        ("browser_input", "origin", "reached through browser_sign_in, which runs as browser_input (crates/modules/browser/src/split.rs)"),
        ("browser_input", "ref", "own browser only; the host refuses it for the server browser (crates/modules/browser/src/own.rs)"),
        ("browser_input", "tab", "own browser only; the host refuses it for the server browser (crates/modules/browser/src/own.rs)"),
        ("browser_input", "clear", "own browser only; the host refuses it for the server browser (crates/modules/browser/src/own.rs)"),
        ("browser_input", "submit", "own browser only; the host refuses it for the server browser (crates/modules/browser/src/own.rs)"),
        ("browser_read", "preview_task", "the host opens the task's view and never sends it to the worker (crates/modules/browser/host/browser.rs)"),
        ("browser_read", "tab", "own browser only; the host refuses it for the server browser (crates/modules/browser/src/own.rs)"),
    ];

    /// The `parameters.properties` names of `tool`'s tool.json under `root`.
    fn declared(root: &Path, tool: &str) -> Option<std::collections::BTreeSet<String>> {
        for group in std::fs::read_dir(root).ok()?.flatten() {
            for ability in std::fs::read_dir(group.path())
                .into_iter()
                .flatten()
                .flatten()
            {
                let path = ability
                    .path()
                    .join("tools")
                    .join(tool)
                    .join(format!("{tool}.tool.json"));
                if let Ok(text) = std::fs::read_to_string(&path) {
                    let json: Value = serde_json::from_str(&text).expect("tool.json parses");
                    let properties = json["parameters"]["properties"]
                        .as_object()
                        .map(|properties| properties.keys().cloned().collect());
                    return Some(properties.unwrap_or_default());
                }
            }
        }
        None
    }

    #[test]
    fn worker_tools_accept_exactly_their_declared_arguments() {
        let root = std::env::var_os("V3_ABILITIES_ROOT").map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../abilities"),
            PathBuf::from,
        );
        let tools = files::TOOLS
            .iter()
            .chain(&git::TOOLS)
            .chain(&sandbox_tools::TOOLS)
            .chain(&commands::TOOLS)
            .chain(&terminal::TOOLS)
            .chain(&tunnel::TOOLS)
            .chain(&browser::TOOLS)
            .chain(&[plugins::TOOL]);
        let mut problems = Vec::new();
        let mut drift_seen = Vec::new();
        for &tool in tools {
            let accepted = argument_names(tool);
            if NO_ALLOWLIST.contains(&tool) || INTERNAL.contains(&tool) {
                if accepted.is_some() {
                    problems.push(format!(
                        "{tool}: has an allowlist; remove it from the skip lists"
                    ));
                }
                continue;
            }
            let Some(accepted) = accepted else {
                problems.push(format!("{tool}: no allowlist from argument_names"));
                continue;
            };
            let Some(declared) = declared(&root, tool) else {
                problems.push(format!("{tool}: no tool.json under {}", root.display()));
                continue;
            };
            let accepted: std::collections::BTreeSet<String> =
                accepted.iter().map(|name| (*name).to_owned()).collect();
            for (name, side) in accepted
                .difference(&declared)
                .map(|name| (name, "accepted by the worker, not declared in tool.json"))
                .chain(
                    declared
                        .difference(&accepted)
                        .map(|name| (name, "declared in tool.json, refused by the worker")),
                )
            {
                if DRIFT.iter().any(|(t, n, _)| *t == tool && n == name) {
                    drift_seen.push((tool, name.clone()));
                } else {
                    problems.push(format!("{tool}: {name} {side}"));
                }
            }
        }
        for (tool, name, _) in DRIFT {
            if !drift_seen.iter().any(|(t, n)| *t == tool && n == name) {
                problems.push(format!(
                    "{tool}: {name} no longer differs; drop it from DRIFT"
                ));
            }
        }
        assert!(
            problems.is_empty(),
            "argument drift:\n{}",
            problems.join("\n")
        );
    }
}
