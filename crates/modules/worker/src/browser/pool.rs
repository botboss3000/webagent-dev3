//! The worker's side of Browser Control, ported from `worker.py` `BrowserPackages`: it
//! owns capacity (the live per-app and per-user limits, with a queue beyond them) and each
//! session process's lifecycle. A process is pinned to its caller's authority; a different
//! authority, an exit, an uncertain or closing result, a broken transport, lease expiry or
//! the idle time end it. A broken transport never authorizes replay. Screenshot reads are
//! served here from the private folder without a browser. Session folders are deleted with
//! their chat session, and their bytes are published for the owner's storage quota.
use super::rules::truthy;
use super::service::{read_artifact, Limits};
use super::{now, Settings, IMPLEMENTATION_VERSION};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::Child;
use tokio::sync::Mutex;
use webagent_browser::limits::Limits as Running;

/// A queued session that has not retried for this long has given up its place.
const WAIT_TTL: Duration = Duration::from_secs(90);
/// The folder holding the running browser's profile; deleted when it stops, so not counted.
const PROFILE: &str = "chrome";
const LIMIT: usize = 2 * 1024 * 1024;
const CALL_TIMEOUT: Duration = Duration::from_secs(25);
/// Signing in again to a saved site replays its steps, which takes longer than one action.
const SITE_CALL_TIMEOUT: Duration = Duration::from_secs(65);

/// A session process's frame stream: its stdin and stdout, or a browser host connection.
type Io = (
    Box<dyn AsyncWrite + Unpin + Send>,
    BufReader<Box<dyn AsyncRead + Unpin + Send>>,
);

/// The authority a session process is pinned to, as the worker received it.
type Authority = [Value; 5];

fn authority(trusted: &Value) -> Authority {
    ["session_id", "user_id", "agent_id", "generation", "cookie"]
        .map(|key| trusted.get(key).cloned().unwrap_or(Value::Null))
}

/// One running session process: a child of this worker, or one in the browser container
/// reached through its own connection (`process` is then `None`).
struct Item {
    pid: i32,
    process: Mutex<Option<Child>>,
    /// The per-session lock: one exchange at a time.
    io: Mutex<Io>,
    authority: Authority,
    user: String,
    lease: StdMutex<(f64, Instant)>,
}

impl Item {
    /// A host connection reads as running; a broken one fails its next exchange.
    async fn exited(&self) -> bool {
        match self.process.lock().await.as_mut() {
            Some(process) => !matches!(process.try_wait(), Ok(None)),
            None => false,
        }
    }

    fn expired(&self) -> bool {
        now() >= self.lease.lock().unwrap_or_else(PoisonError::into_inner).0
    }

    /// Whether the lease has expired, or the browser sat idle past `idle`; a browser busy
    /// with a call is never idle, but its lease still expires.
    fn stale(&self, idle: Duration) -> bool {
        let busy = self.io.try_lock().is_err();
        let lease = self.lease.lock().unwrap_or_else(PoisonError::into_inner);
        now() >= lease.0 || (!busy && lease.1.elapsed() > idle)
    }

    /// SIGTERM to the process group, SIGKILL after five seconds, then SIGKILL to whatever
    /// of the group is left.
    /// A host connection is closed instead; the browser host then ends that browser and
    /// closes its side once the process is gone, which is awaited here (at most 15 s) so a
    /// new process for the same chat never starts while the old one still cleans up the
    /// chat's profile folder.
    async fn terminate(&self) {
        let mut process = self.process.lock().await;
        let Some(process) = process.as_mut() else {
            let mut io = self.io.lock().await;
            let _ = io.0.shutdown().await;
            let mut sink = tokio::io::sink();
            let _ = tokio::time::timeout(
                Duration::from_secs(15),
                tokio::io::copy(&mut io.1, &mut sink),
            )
            .await;
            return;
        };
        if matches!(process.try_wait(), Ok(None)) {
            // SAFETY: killpg takes plain integers; the leader is unreaped, so the group id
            // is still this session's.
            unsafe {
                libc::killpg(self.pid, libc::SIGTERM);
            }
            if tokio::time::timeout(Duration::from_secs(5), process.wait())
                .await
                .is_err()
            {
                // SAFETY: as above.
                unsafe {
                    libc::killpg(self.pid, libc::SIGKILL);
                }
                let _ = process.wait().await;
            }
        }
        // SAFETY: as above; ESRCH once everything has gone is expected.
        unsafe {
            libc::killpg(self.pid, libc::SIGKILL);
        }
    }
}

/// A session waiting for a browser, in arrival order.
struct Waiter {
    sid: String,
    user: String,
    seen: Instant,
}

#[derive(Default)]
struct Inner {
    sessions: HashMap<String, Arc<Item>>,
    queue: Vec<Waiter>,
    reaping: bool,
    /// Each chat's last `screen_size` and `display_preferences` arguments, replayed into a
    /// new process for the chat (a sign-in or agent change starts one), so the page size
    /// and media survive the switch.
    display: HashMap<String, BTreeMap<String, Value>>,
    /// Chats whose browser was closed for not being used, with what their next call says of it.
    unused: HashMap<String, String>,
}

impl Inner {
    fn running(&self, user: &str) -> usize {
        self.sessions
            .values()
            .filter(|item| item.user == user)
            .count()
    }

    fn forget_stale_waiters(&mut self) {
        self.queue
            .retain(|waiter| waiter.seen.elapsed() <= WAIT_TTL);
    }

    /// Admits `sid` when both limits allow it and no session queued before it could start
    /// now; otherwise queues it (once) and returns its 1-based position.
    fn admit(&mut self, sid: &str, user: &str, limits: &Running) -> Result<(), usize> {
        self.forget_stale_waiters();
        let fits = |inner: &Self, user: &str| {
            inner.sessions.len() < limits.per_app && inner.running(user) < limits.per_user
        };
        let place = self.queue.iter().position(|waiter| waiter.sid == sid);
        let ahead = place.unwrap_or(self.queue.len());
        let blocked = self.queue[..ahead]
            .iter()
            .any(|waiter| fits(self, &waiter.user));
        if fits(self, user) && !blocked {
            if let Some(place) = place {
                self.queue.remove(place);
            }
            return Ok(());
        }
        match place {
            Some(place) => {
                self.queue[place].seen = Instant::now();
                Err(place + 1)
            }
            None => {
                self.queue.push(Waiter {
                    sid: sid.to_owned(),
                    user: user.to_owned(),
                    seen: Instant::now(),
                });
                Err(self.queue.len())
            }
        }
    }
}

/// Every session process of this worker.
pub struct Browsers {
    settings: Settings,
    limits: Limits,
    inner: Mutex<Inner>,
    /// Bytes of each session folder, without a running profile.
    usage: StdMutex<BTreeMap<String, u64>>,
}

fn invalid(output: &str) -> Value {
    json!({"status":"error","error_kind":"browser_invalid_request","output":output})
}

impl Browsers {
    /// An empty pool whose session processes use `settings`. Folder sizes start from the
    /// last published `browser-usage.json`: only the API's startup sweep recounts every
    /// folder, so a worker restarted after it would otherwise publish an empty list at its
    /// first purge and drop every other folder from the count.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        let usage = std::fs::read(usage_path(&settings.root))
            .ok()
            .and_then(|body| serde_json::from_slice(&body).ok())
            .unwrap_or_default();
        Self {
            settings,
            limits: Limits::default(),
            inner: Mutex::new(Inner::default()),
            usage: StdMutex::new(usage),
        }
    }

    /// Open private browsers; trusted worker status, never a model tool.
    pub async fn count(&self) -> usize {
        self.inner.lock().await.sessions.len()
    }

    /// Removes and ends the session's process when it is still `item` (any, when `None`).
    async fn drop_locked(inner: &mut Inner, sid: &str, item: Option<&Arc<Item>>) {
        let Some(current) = inner.sessions.get(sid) else {
            return;
        };
        if item.is_some_and(|item| !Arc::ptr_eq(item, current)) {
            return;
        }
        if let Some(current) = inner.sessions.remove(sid) {
            current.terminate().await;
        }
    }

    /// The waiting chat `sid` gets the place of each of `resting`, chats the app just said have no run
    /// at work, whose browser was not used for `queued_idle_seconds`. Acted on at once and never
    /// kept: such a chat may go to work again a moment later, and then its browser stays.
    async fn give_up_places(inner: &mut Inner, sid: &str, resting: &Value) {
        let wait = Running::live().queued_idle_seconds;
        for other in resting.as_array().into_iter().flatten() {
            let Some(other) = other.as_str().filter(|other| *other != sid) else {
                continue;
            };
            let Some(item) = inner.sessions.get(other).cloned() else {
                continue;
            };
            if item.stale(Duration::from_secs(wait)) {
                if !item.expired() {
                    let why = closed_unused(wait, true);
                    inner.unused.insert(other.to_owned(), why);
                }
                Self::drop_locked(inner, other, Some(&item)).await;
            }
        }
    }

    /// Ends the session's browser process and its place in the queue: a run stop,
    /// cancellation and revocation.
    pub async fn close(&self, sid: &str) {
        let mut inner = self.inner.lock().await;
        inner.queue.retain(|waiter| waiter.sid != sid);
        inner.display.remove(sid);
        inner.unused.remove(sid);
        Self::drop_locked(&mut inner, sid, None).await;
    }

    /// Ends the session's browser and deletes its private folder: the chat session was
    /// deleted.
    pub async fn purge(&self, sid: &str) {
        self.close(sid).await;
        if let Some(socket) = &self.settings.host {
            let _ = ask(socket, &json!({"op":"purge","sid":sid})).await;
        } else if let Some(folder) = self.folder(sid) {
            let _ = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(folder)).await;
        }
        self.usage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(sid);
        self.publish_usage().await;
    }

    /// Deletes every folder whose session is not in `keep` (the chat sessions that still
    /// exist), and the Chromium profile a crashed browser left in a kept folder (a restart
    /// never restores it), then recounts the rest. Called once the API has listed every
    /// user's sessions.
    pub async fn sweep(&self, keep: &[String]) -> usize {
        let root = self.settings.root.clone();
        let keep = keep.to_vec();
        let running: Vec<String> = self.inner.lock().await.sessions.keys().cloned().collect();
        let swept = match &self.settings.host {
            Some(socket) => {
                let reply = ask(socket, &json!({"op":"sweep","keep":keep,"running":running})).await;
                reply.and_then(|reply| {
                    Some((
                        usize::try_from(reply["removed"].as_u64()?).ok()?,
                        serde_json::from_value(reply["usage"].clone()).ok()?,
                    ))
                })
            }
            None => tokio::task::spawn_blocking(move || sweep_folders(&root, &keep, &running))
                .await
                .ok(),
        };
        // An unanswered browser host keeps the last counts rather than zeroing them.
        let Some(swept) = swept else {
            return 0;
        };
        *self.usage.lock().unwrap_or_else(PoisonError::into_inner) = swept.1;
        self.publish_usage().await;
        swept.0
    }

    /// The session's folder when `sid` is a canonical UUID and the folder is a real one.
    fn folder(&self, sid: &str) -> Option<PathBuf> {
        folder_of(&self.settings.root, sid)
    }

    /// Recounts one session's folder after a call that may have stored a screenshot.
    async fn recount(&self, sid: &str) {
        let bytes = if let Some(socket) = &self.settings.host {
            let reply = ask(socket, &json!({"op":"usage","sid":sid})).await;
            match reply.and_then(|reply| reply["bytes"].as_u64()) {
                Some(bytes) => bytes,
                None => return,
            }
        } else {
            let Some(folder) = self.folder(sid) else {
                return;
            };
            tokio::task::spawn_blocking(move || folder_bytes(&folder))
                .await
                .unwrap_or(0)
        };
        let changed = self
            .usage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(sid.to_owned(), bytes)
            != Some(bytes);
        if changed {
            self.publish_usage().await;
        }
    }

    /// Writes `browser-usage.json` beside the browser root (group-readable by the API),
    /// replacing it atomically: `{"<session id>": bytes}`.
    async fn publish_usage(&self) {
        let body = {
            let usage = self.usage.lock().unwrap_or_else(PoisonError::into_inner);
            serde_json::to_vec(&*usage).unwrap_or_default()
        };
        let path = usage_path(&self.settings.root);
        let _ = tokio::task::spawn_blocking(move || {
            use std::os::unix::fs::OpenOptionsExt;
            let temporary = path.with_extension("json.tmp");
            let _ = std::fs::remove_file(&temporary);
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o640)
                .open(&temporary)?;
            std::io::Write::write_all(&mut file, &body)?;
            std::fs::rename(&temporary, &path)
        })
        .await;
    }

    async fn drop_item(&self, sid: &str, item: &Arc<Item>) {
        let mut inner = self.inner.lock().await;
        Self::drop_locked(&mut inner, sid, Some(item)).await;
    }

    /// Enforces leases even when no later tool call arrives.
    async fn reap(self: Arc<Self>) {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let limits = Running::live();
            let mut inner = self.inner.lock().await;
            if inner.sessions.is_empty() {
                inner.reaping = false;
                return;
            }
            inner.forget_stale_waiters();
            let items: Vec<(String, Arc<Item>)> = inner
                .sessions
                .iter()
                .map(|(sid, item)| (sid.clone(), Arc::clone(item)))
                .collect();
            let idle = Duration::from_secs(limits.idle_seconds);
            for (sid, item) in items {
                let exited = item.exited().await;
                if exited || item.stale(idle) {
                    if !exited && !item.expired() {
                        let why = closed_unused(idle.as_secs(), false);
                        inner.unused.insert(sid.clone(), why);
                    }
                    Self::drop_locked(&mut inner, &sid, Some(&item)).await;
                }
            }
        }
    }

    /// Starts a session process without passing credentials through argv or environment:
    /// through the browser host when one is configured, otherwise as this worker's child.
    async fn start(&self, supervisor: &str, trusted: &Value) -> std::io::Result<Arc<Item>> {
        let item = |pid, process, io| {
            Arc::new(Item {
                pid,
                process: Mutex::new(process),
                io: Mutex::new(io),
                authority: authority(trusted),
                user: trusted["user_id"].as_str().unwrap_or_default().to_owned(),
                lease: StdMutex::new((
                    trusted["expires_at"].as_f64().unwrap_or(0.0),
                    Instant::now(),
                )),
            })
        };
        if let Some(socket) = &self.settings.host {
            let mut stream = tokio::net::UnixStream::connect(socket).await?;
            let line = super::host::request_line(socket, json!({"op":"session"}));
            stream.write_all(&line).await?;
            let (read, write) = stream.into_split();
            return Ok(item(
                0,
                None,
                (Box::new(write), BufReader::new(Box::new(read))),
            ));
        }
        let mut command = tokio::process::Command::new(supervisor);
        command
            .arg("--browser-session")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", "C.UTF-8")
            .env("V3_BROWSER_ROOT", &self.settings.root)
            .env("V3_PUBLIC_ORIGIN", &self.settings.origin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(false);
        // SAFETY: setsid is async-signal-safe; the process leads its own group, which
        // Chromium's processes join, so the whole browser ends with one killpg.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn()?;
        let pid = child
            .id()
            .and_then(|pid| i32::try_from(pid).ok())
            .ok_or_else(|| std::io::Error::other("browser process id"))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(std::io::Error::other("browser process pipes"));
        };
        Ok(item(
            pid,
            Some(child),
            (Box::new(stdin), BufReader::new(Box::new(stdout))),
        ))
    }

    /// Runs one browser call for the admitted workspace `base`: artifact reads here, every
    /// other call in the session's pinned process, started from `supervisor`
    /// (`webagent-v3`) on first use.
    pub async fn call(
        self: &Arc<Self>,
        supervisor: &str,
        name: &str,
        args: &Value,
        base: &Path,
        trusted: &Value,
    ) -> Value {
        let sid = base
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        if !trusted.is_object()
            || trusted["session_id"] != sid.as_str()
            || trusted["allowed_session_ids"] != json!([sid])
        {
            return invalid("Trusted browser session required");
        }
        let expires = trusted["expires_at"]
            .as_f64()
            .filter(|_| trusted["expires_at"].is_number());
        if !expires.is_some_and(|expires| now() < expires && expires <= now() + 601.0) {
            self.close(&sid).await;
            return invalid("Browser authorization expired");
        }
        let artifact = name == "administrator_artifact_get";
        let mut closed = None;
        let mut replay = Vec::new();
        let item = {
            let mut inner = self.inner.lock().await;
            let identity = authority(trusted);
            Self::give_up_places(&mut inner, &sid, &trusted["resting"]).await;
            if let Some(old) = inner.sessions.get(&sid).cloned() {
                if old.authority != identity || old.exited().await {
                    Self::drop_locked(&mut inner, &sid, Some(&old)).await;
                }
            }
            if artifact {
                None
            } else if let Some(item) = inner.sessions.get(&sid) {
                Some(Arc::clone(item))
            } else {
                if name == "browser_read" && args["action"] == "close" {
                    return json!({"status":"success","closed":true});
                }
                let limits = Running::live();
                let user = trusted["user_id"].as_str().unwrap_or_default();
                if let Err(position) = inner.admit(&sid, user, &limits) {
                    let mut wait = queued(position, limits.queued_idle_seconds);
                    // For the app, which tells whose run is over; no model gets this.
                    wait["holders"] = inner
                        .sessions
                        .iter()
                        .map(|(sid, item)| json!({"session_id":sid,"user_id":item.user}))
                        .collect();
                    return wait;
                }
                match self.start(supervisor, trusted).await {
                    Ok(item) => {
                        if name == "browser_read" && args["action"] != "close" {
                            replay = inner
                                .display
                                .get(&sid)
                                .map(|saved| saved.values().cloned().collect())
                                .unwrap_or_default();
                        }
                        inner.sessions.insert(sid.clone(), Arc::clone(&item));
                        closed = inner.unused.remove(&sid);
                        if !inner.reaping {
                            inner.reaping = true;
                            tokio::spawn(Arc::clone(self).reap());
                        }
                        Some(item)
                    }
                    Err(_) => return transport_failed(name, args),
                }
            }
        };
        let Some(item) = item else {
            return self.artifact(args, base, trusted).await;
        };
        // Other chats are none of the browser process's business.
        let mut trusted = trusted.clone();
        if let Some(fields) = trusted.as_object_mut() {
            fields.remove("resting");
        }
        let trusted = &trusted;
        let mut io = item.io.lock().await;
        // The API renews a signed-in session's lease on each call; the process lives as
        // long as it.
        *item.lease.lock().unwrap_or_else(PoisonError::into_inner) =
            (expires.unwrap_or(0.0), Instant::now());
        let mut limit = if trusted["site"].is_object() {
            SITE_CALL_TIMEOUT
        } else {
            CALL_TIMEOUT
        };
        // A script stops itself between steps at its budget; waiting for one more step's
        // read, action and screenshot past it means its finished steps always come back.
        if args["action"] == "script" {
            let steps = args["steps"].as_array().map_or(0, Vec::len);
            limit = super::service::Service::script_budget(steps) + limit * 3;
        }
        for saved in &replay {
            let _ = tokio::time::timeout(
                CALL_TIMEOUT,
                exchange(&mut io, "browser_read", saved, base, trusted),
            )
            .await;
        }
        let exchanged =
            tokio::time::timeout(limit, exchange(&mut io, name, args, base, trusted)).await;
        // Idle time counts from the end of a call, so a long call is not reaped right after.
        item.lease.lock().unwrap_or_else(PoisonError::into_inner).1 = Instant::now();
        drop(io);
        self.recount(&sid).await;
        match exchanged {
            Ok(Some(mut result)) => {
                if let Some(why) = closed {
                    result["browser_closed"] = json!(why);
                }
                let action = args["action"].as_str().unwrap_or_default();
                if name == "browser_read" {
                    let mut inner = self.inner.lock().await;
                    if action == "close" {
                        inner.display.remove(&sid);
                    } else if result["status"] == "success"
                        && matches!(action, "screen_size" | "display_preferences")
                    {
                        inner
                            .display
                            .entry(sid.clone())
                            .or_default()
                            .insert(action.to_owned(), args.clone());
                    }
                }
                if result["status"] == "uncertain"
                    || truthy(result.get("closed"))
                    || result["error_kind"] == "browser_authentication_failed"
                {
                    self.drop_item(&sid, &item).await;
                }
                result
            }
            _ => {
                self.drop_item(&sid, &item).await;
                transport_failed(name, args)
            }
        }
    }

    /// Serves a private screenshot after checking its owner and bytes; any failure reads as
    /// a broken (non-mutating) transport, as the Python package process reported it.
    async fn artifact(&self, args: &Value, base: &Path, trusted: &Value) -> Value {
        if let Some(socket) = &self.settings.host {
            let request = json!({"op":"artifact","base":base.to_string_lossy(),
                "trusted":trusted,"artifact_id":args.get("artifact_id")});
            return match ask(socket, &request).await {
                Some(reply) if reply["png_base64"].is_string() => {
                    let mut result = json!({"status":"success","png_base64":reply["png_base64"]});
                    stamp(&mut result);
                    result
                }
                _ => transport_failed("administrator_artifact_get", args),
            };
        }
        let root = self.settings.root.clone();
        let limits = self.limits.clone();
        let base = base.to_owned();
        let trusted = trusted.clone();
        let artifact = args.get("artifact_id").cloned();
        let read = tokio::task::spawn_blocking(move || {
            let artifact = artifact.ok_or(super::Fault::Startup("read artifact id"))?;
            read_artifact(&root, &limits, &base, &trusted, &artifact)
        })
        .await;
        match read {
            Ok(Ok(content)) => {
                let mut result = json!({"status":"success",
                    "png_base64":super::base64::encode(&content)});
                stamp(&mut result);
                result
            }
            _ => transport_failed("administrator_artifact_get", args),
        }
    }
}

/// What a chat hears once after its browser was closed for not being used for `seconds`.
fn closed_unused(seconds: u64, waited_for: bool) -> String {
    let why = if waited_for {
        " while another chat waited for one"
    } else {
        ""
    };
    format!("This chat's earlier browser was closed because it was not used for {seconds} seconds{why}. Its page and what was typed there are gone: navigate to the address again.")
}

/// The reply to a session waiting for a browser: nothing ran, so retrying is safe.
fn queued(position: usize, wait: u64) -> Value {
    json!({"status":"error","error_kind":"browser_queued","queue_position":position,
        "retry_after_seconds":wait,
        "output":format!("All private browsers are busy. This chat is number {position} in the \
            queue; nothing ran. Retry the same call in about {wait} seconds to keep the place.")})
}

/// `name` when it is a canonical (lower-case, hyphenated) UUID: a session folder.
fn session_name(name: &str) -> Option<String> {
    let parsed = uuid::Uuid::parse_str(name).ok()?;
    (parsed.hyphenated().to_string() == name).then(|| name.to_owned())
}

fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// The session's folder under `root` when `sid` is a canonical UUID and the folder is a
/// real one.
pub(super) fn folder_of(root: &Path, sid: &str) -> Option<PathBuf> {
    let folder = root.join(session_name(sid)?);
    (folder.is_dir() && !is_link(&folder)).then_some(folder)
}

/// Deletes every folder under `root` whose session is not in `keep` or `running`, and the
/// profile a crashed browser left in a kept one; returns how many were deleted and the
/// remaining folders' bytes.
pub(super) fn sweep_folders(
    root: &Path,
    keep: &[String],
    running: &[String],
) -> (usize, BTreeMap<String, u64>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return (0, BTreeMap::new());
    };
    let mut removed = 0;
    let mut usage = BTreeMap::new();
    for entry in entries.flatten() {
        let Some(sid) = entry.file_name().to_str().and_then(session_name) else {
            continue;
        };
        let path = entry.path();
        if running.contains(&sid) {
            usage.insert(sid, folder_bytes(&path));
        } else if keep.contains(&sid) {
            let profile = path.join(PROFILE);
            if !is_link(&path) && profile.is_dir() && !is_link(&profile) {
                let _ = std::fs::remove_dir_all(&profile);
            }
            usage.insert(sid, folder_bytes(&path));
        } else if !is_link(&path) && std::fs::remove_dir_all(&path).is_ok() {
            removed += 1;
        }
    }
    (removed, usage)
}

/// One request to the browser host on its own connection, and its one-line reply.
async fn ask(socket: &Path, request: &Value) -> Option<Value> {
    let stream = tokio::net::UnixStream::connect(socket).await.ok()?;
    let (read, mut write) = stream.into_split();
    let line = super::host::request_line(socket, request.clone());
    let reply = async {
        write.write_all(&line).await.ok()?;
        let mut raw = Vec::new();
        BufReader::new(read)
            .take(super::host::MAX_REPLY as u64 + 1)
            .read_until(b'\n', &mut raw)
            .await
            .ok()?;
        raw.ends_with(b"\n").then_some(())?;
        serde_json::from_slice::<Value>(&raw).ok()
    };
    tokio::time::timeout(CALL_TIMEOUT, reply).await.ok()?
}

/// Bytes stored under a session folder, skipping links and the running profile.
pub(super) fn folder_bytes(folder: &Path) -> u64 {
    fn walk(path: &Path, top: bool) -> u64 {
        let Ok(entries) = std::fs::read_dir(path) else {
            return 0;
        };
        let mut total = 0u64;
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                if !(top && entry.file_name() == PROFILE) {
                    total = total.saturating_add(walk(&entry.path(), false));
                }
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
        total
    }
    walk(folder, true)
}

/// Where the API reads browser folder bytes: `browser-usage.json` beside the browser root.
fn usage_path(root: &Path) -> PathBuf {
    root.with_file_name("browser-usage.json")
}

/// The package fields every browser result carries.
fn stamp(result: &mut Value) {
    result["plugin_revision"] = Value::Null;
    result["implementation_sha256"] = Value::Null;
    result["implementation_version"] = json!(IMPLEMENTATION_VERSION);
}

/// A broken transport: uncertain for input and navigation, which may have taken effect.
fn transport_failed(name: &str, args: &Value) -> Value {
    let mutating =
        name == "browser_input" || (name == "browser_read" && args["action"] == "navigate");
    json!({"status":if mutating {"uncertain"} else {"error"},"uncertain":mutating,
        "error_kind":"browser_transport_failed",
        "output":"Browser process interrupted (the app may have restarted); navigate again, check the page, then retry"})
}

/// Sends one frame and reads its reply; `None` when the transport or reply is broken.
async fn exchange(
    io: &mut Io,
    name: &str,
    args: &Value,
    base: &Path,
    trusted: &Value,
) -> Option<Value> {
    let invocation = uuid::Uuid::new_v4().to_string();
    let payload = json!({"protocol":1,"invocation_id":invocation,"tool":name,"arguments":args,
        "base":base.to_string_lossy(),"trusted":trusted});
    let mut frame = payload.to_string().into_bytes();
    frame.push(b'\n');
    if frame.len() > LIMIT {
        return None;
    }
    let (stdin, stdout) = io;
    stdin.write_all(&frame).await.ok()?;
    stdin.flush().await.ok()?;
    let mut raw = Vec::new();
    stdout
        .take(LIMIT as u64 + 1)
        .read_until(b'\n', &mut raw)
        .await
        .ok()?;
    if !raw.ends_with(b"\n") || raw.len() > LIMIT {
        return None;
    }
    let reply: Value = serde_json::from_slice(&raw).ok()?;
    if reply["protocol"].as_u64() != Some(1)
        || reply["invocation_id"] != invocation.as_str()
        || !reply["result"].is_object()
    {
        return None;
    }
    let mut result = reply["result"].clone();
    if !["success", "error", "failed", "uncertain"]
        .iter()
        .any(|status| result["status"] == *status)
    {
        return None;
    }
    stamp(&mut result);
    result["implementation_version"] = reply
        .get("implementation_version")
        .cloned()
        .unwrap_or(Value::Null);
    Some(result)
}

#[cfg(test)]
mod queue_tests {
    use super::*;

    fn limits(per_app: usize, per_user: usize) -> Running {
        Running {
            per_app,
            per_user,
            ..Running::default()
        }
    }

    /// Marks `sid` running for `user` without a process; admission only counts entries.
    fn run(inner: &mut Inner, sid: &str, user: &str) {
        let child = tokio::process::Command::new("true")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut child = child;
        let (stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let io: Io = (Box::new(stdin), BufReader::new(Box::new(stdout)));
        inner.sessions.insert(
            sid.into(),
            Arc::new(Item {
                pid: 0,
                process: Mutex::new(Some(child)),
                io: Mutex::new(io),
                authority: Default::default(),
                user: user.into(),
                lease: StdMutex::new((0.0, Instant::now())),
            }),
        );
    }

    #[tokio::test]
    async fn per_user_limit_queues_and_other_users_still_start() {
        let mut inner = Inner::default();
        let limits = limits(5, 2);
        for sid in ["a1", "a2"] {
            assert_eq!(inner.admit(sid, "alice", &limits), Ok(()));
            run(&mut inner, sid, "alice");
        }
        assert_eq!(inner.admit("a3", "alice", &limits), Err(1));
        // A waiter that cannot start does not block another user.
        assert_eq!(inner.admit("b1", "bob", &limits), Ok(()));
        run(&mut inner, "b1", "bob");
        // Retrying keeps the place.
        assert_eq!(inner.admit("a3", "alice", &limits), Err(1));
        inner.sessions.remove("a1");
        assert_eq!(inner.admit("a3", "alice", &limits), Ok(()));
        assert!(inner.queue.is_empty());
    }

    #[tokio::test]
    async fn app_limit_serves_the_queue_in_order() {
        let mut inner = Inner::default();
        let limits = limits(2, 4);
        for sid in ["s1", "s2"] {
            assert_eq!(inner.admit(sid, "alice", &limits), Ok(()));
            run(&mut inner, sid, "alice");
        }
        assert_eq!(inner.admit("s3", "alice", &limits), Err(1));
        assert_eq!(inner.admit("s4", "bob", &limits), Err(2));
        inner.sessions.remove("s1");
        // The first in line gets the free browser, not a later caller.
        assert_eq!(inner.admit("s4", "bob", &limits), Err(2));
        assert_eq!(inner.admit("s3", "alice", &limits), Ok(()));
        run(&mut inner, "s3", "alice");
        assert_eq!(inner.admit("s4", "bob", &limits), Err(1));
    }

    #[test]
    fn silent_waiters_give_up_their_place() {
        let mut inner = Inner::default();
        inner.queue.push(Waiter {
            sid: "gone".into(),
            user: "alice".into(),
            seen: Instant::now() - WAIT_TTL - Duration::from_secs(1),
        });
        inner.forget_stale_waiters();
        assert!(inner.queue.is_empty());
    }

    #[tokio::test]
    async fn sweep_deletes_gone_sessions_and_crash_left_profiles() {
        let top = tempfile::tempdir().unwrap();
        let root = top.path().join("browser");
        let (kept, gone) = (
            "11111111-1111-4111-8111-111111111111",
            "22222222-2222-4222-8222-222222222222",
        );
        for sid in [kept, gone] {
            std::fs::create_dir_all(root.join(sid).join("chrome/Default")).unwrap();
            std::fs::write(root.join(sid).join("chrome/Default/Cookies"), b"c").unwrap();
            std::fs::write(root.join(sid).join("owner.json"), b"{}").unwrap();
        }
        let browsers = Browsers::new(Settings {
            root: root.clone(),
            origin: "https://example.test".into(),
            host: None,
            sandbox: false,
        });
        assert_eq!(browsers.sweep(&[kept.to_owned()]).await, 1);
        assert!(!root.join(gone).exists());
        // The kept session keeps its folder but not the signed-in profile.
        assert!(root.join(kept).join("owner.json").exists());
        assert!(!root.join(kept).join("chrome").exists());
    }

    #[tokio::test]
    async fn a_restarted_pool_keeps_other_folders_when_it_purges_one() {
        let top = tempfile::tempdir().unwrap();
        let root = top.path().join("browser");
        let (kept, purged) = (
            "11111111-1111-4111-8111-111111111111",
            "22222222-2222-4222-8222-222222222222",
        );
        for sid in [kept, purged] {
            std::fs::create_dir_all(root.join(sid).join("artifacts")).unwrap();
            std::fs::write(root.join(sid).join("artifacts/a.png"), vec![0; 100]).unwrap();
        }
        let settings = || Settings {
            root: root.clone(),
            origin: "https://example.test".into(),
            host: None,
            sandbox: false,
        };
        // The API's startup sweep counts both folders, then the worker restarts.
        Browsers::new(settings())
            .sweep(&[kept.to_owned(), purged.to_owned()])
            .await;
        let restarted = Browsers::new(settings());
        restarted.purge(purged).await;
        assert!(!root.join(purged).exists());
        let published: BTreeMap<String, u64> =
            serde_json::from_slice(&std::fs::read(usage_path(&root)).unwrap()).unwrap();
        assert_eq!(published, BTreeMap::from([(kept.to_owned(), 100)]));
    }

    #[test]
    fn folder_bytes_skip_the_running_profile() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(folder.path().join("chrome/x")).unwrap();
        std::fs::write(folder.path().join("chrome/x/big"), vec![0; 1000]).unwrap();
        std::fs::create_dir_all(folder.path().join("artifacts")).unwrap();
        std::fs::write(folder.path().join("artifacts/a.png"), vec![0; 10]).unwrap();
        std::fs::write(folder.path().join("owner.json"), b"{}").unwrap();
        assert_eq!(folder_bytes(folder.path()), 12);
        assert_eq!(session_name("not-a-uuid"), None);
    }
}

#[cfg(test)]
mod closing_tests {
    use super::*;

    /// A pool in front of a browser host whose browsers answer every call; what else the host is
    /// asked ends at once.
    fn pool(dir: &Path) -> Arc<Browsers> {
        let socket = dir.join("host.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut lines = BufReader::new(read).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        let asked: Value = serde_json::from_str(&line).unwrap();
                        if asked["op"] == "session" {
                            continue;
                        }
                        if asked["invocation_id"].is_null() {
                            return;
                        }
                        let reply = json!({"protocol":1,"invocation_id":asked["invocation_id"],
                            "result":{"status":"success"}});
                        let _ = write.write_all(format!("{reply}\n").as_bytes()).await;
                    }
                });
            }
        });
        Arc::new(Browsers::new(Settings {
            root: dir.join("browser"),
            origin: "https://app.example".into(),
            host: Some(socket),
            sandbox: false,
        }))
    }

    async fn read(browsers: &Arc<Browsers>, sid: &str) -> Value {
        // The pool takes a sign-in of at most 601 seconds.
        let trusted = json!({"session_id":sid,"user_id":sid,"allowed_session_ids":[sid],
            "expires_at":now() + 500.0});
        let args = json!({"action":"read"});
        let base = Path::new("/nowhere").join(sid);
        browsers
            .call("", "browser_read", &args, &base, &trusted)
            .await
    }

    /// As if the last call of `sid` ended `seconds` ago.
    async fn unused_for(browsers: &Browsers, sid: &str, seconds: u64) {
        let item = Arc::clone(&browsers.inner.lock().await.sessions[sid]);
        let then = Instant::now().checked_sub(Duration::from_secs(seconds));
        item.lease.lock().unwrap().1 = then.unwrap();
    }

    /// A browser closed for not being used says so once, with the chat's next call.
    #[tokio::test]
    async fn a_chat_hears_once_why_its_browser_was_closed() {
        const SID: &str = "4f0b7c2e-9d1a-4c3b-8e5f-6a7b8c9d0e1f";
        let dir = tempfile::tempdir().unwrap();
        let browsers = pool(dir.path());
        assert!(read(&browsers, SID).await["browser_closed"].is_null());
        unused_for(&browsers, SID, 200).await;
        while browsers.count().await > 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let told = read(&browsers, SID).await;
        let why = told["browser_closed"].as_str().unwrap();
        assert!(why.contains("not used for"), "{told}");
        assert!(
            read(&browsers, SID).await["browser_closed"].is_null(),
            "once"
        );
        // Closed by a stop or by the agent itself: nothing to explain.
        browsers.close(SID).await;
        assert!(read(&browsers, SID).await["browser_closed"].is_null());
    }

    /// Only a chat the app names gives up its place, only when idle long enough at that moment, and
    /// its next call hears why. What the app said is not kept: the chat may be at work again.
    #[tokio::test]
    async fn only_a_chat_whose_run_is_over_gives_up_its_place() {
        let chats = [1, 2, 3, 4].map(|n| format!("{n}f0b7c2e-9d1a-4c3b-8e5f-6a7b8c9d0e1f"));
        let [works, rests, fresh, asks] = &chats;
        let dir = tempfile::tempdir().unwrap();
        let browsers = pool(dir.path());
        for (sid, idle) in [(works, 40), (rests, 40), (fresh, 0), (asks, 40)] {
            assert_eq!(read(&browsers, sid).await["status"], "success");
            unused_for(&browsers, sid, idle).await;
        }
        let told = json!([rests, fresh, asks, "unknown"]);
        {
            let mut inner = browsers.inner.lock().await;
            Browsers::give_up_places(&mut inner, asks, &told).await;
            assert!(!inner.sessions.contains_key(rests));
            for sid in [works, fresh, asks] {
                assert!(inner.sessions.contains_key(sid), "{sid}");
            }
            assert!(inner.unused[rests].contains("while another chat waited"));
            assert_eq!(inner.unused.len(), 1);
        }
        // Said while it was in use; it is idle longer now, and nobody says it again.
        unused_for(&browsers, fresh, 40).await;
        {
            let mut inner = browsers.inner.lock().await;
            Browsers::give_up_places(&mut inner, asks, &Value::Null).await;
            assert!(inner.sessions.contains_key(fresh));
        }
        let back = read(&browsers, rests).await;
        assert!(back["browser_closed"].is_string(), "{back}");
    }
}
