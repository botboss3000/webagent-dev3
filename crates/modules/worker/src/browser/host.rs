//! The browser container's service, `webagent-v3 --browser-host [SOCKET]`. The worker in the
//! app container connects here instead of starting browsers itself. Each connection begins
//! with one JSON header line: `{"op":"session"}` starts one chat's `--browser-session`
//! process and relays its frames until either side closes, and the other operations answer
//! once for the private folders the worker cannot reach (screenshots, sizes, deletion).
//! Only the worker's UID may connect; the host's own UID may only ping, which is the
//! container health check `--browser-host ping`. Everything the worker starts shares its UID,
//! so each start also writes a new key beside the socket ([`write_key`]) that the worker
//! sends with every request ([`request_line`]). A request without this start's key is refused,
//! so a command, Git or an ability plugin cannot use the host although it has the UID.
use super::pool::{folder_bytes, folder_of, sweep_folders};
use super::service::{read_artifact, Limits};
use super::Settings;
use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

/// Where the worker finds the browser host.
#[must_use]
pub fn default_socket() -> PathBuf {
    webagent_configuration::paths::runtime().join("browser/host.sock")
}
/// Largest header line and reply (a screenshot in base64).
pub const MAX_REPLY: usize = 32 * 1024 * 1024;
/// How long a session process may take to close its browsers after the worker leaves.
const CLOSE_GRACE: Duration = Duration::from_secs(5);

/// Serves `spec` (the socket, [`default_socket`] when empty) or, for `ping`, checks that a
/// running host answers; returns the exit code.
#[must_use]
pub fn run(spec: &str) -> i32 {
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    else {
        return 1;
    };
    if spec == "ping" {
        let socket = default_socket();
        return i32::from(!runtime.block_on(ping(&socket)));
    }
    let socket = if spec.is_empty() {
        default_socket()
    } else {
        PathBuf::from(spec)
    };
    let client = std::env::var("V3_BROWSER_CLIENT_UID")
        .ok()
        .and_then(|uid| uid.parse().ok())
        .unwrap_or(1103);
    runtime.block_on(serve(&socket, Settings::from_env(), client))
}

/// The key file beside `socket`.
fn key_file(socket: &Path) -> PathBuf {
    socket.with_file_name("host.key")
}

/// Writes this start's random key beside `socket`, replacing the last one in one step. Only
/// the host may write in that folder, and its group (the worker's) may read. Commands, Git
/// and ability plugins share the worker's UID and group but run inside a Landlock fence
/// ([`crate::sandbox`]) that does not include the folder, so a program the worker starts does
/// not get the key (a workspace symlink that tried to reach it is refused separately, #733).
/// The preview connector (`cloudflared`) has no such fence yet; no chat chooses its arguments.
fn write_key(socket: &Path) -> std::io::Result<String> {
    let key = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let path = key_file(socket);
    let new = path.with_extension("new");
    let _ = std::fs::remove_file(&new);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o640)
        .open(&new)?;
    file.write_all(key.as_bytes())?;
    std::fs::rename(&new, &path)?;
    Ok(key)
}

/// `request` as the header line for the host behind `socket`, with its current key. Call it
/// once connected: the host writes the key before it listens, so a restarted host's new key
/// is always the one read. A host from before the key has none and needs none.
pub(super) fn request_line(socket: &Path, mut request: Value) -> Vec<u8> {
    if let Ok(key) = std::fs::read_to_string(key_file(socket)) {
        request["key"] = key.into();
    }
    let mut line = request.to_string().into_bytes();
    line.push(b'\n');
    line
}

async fn ping(socket: &Path) -> bool {
    let check = async {
        let mut stream = UnixStream::connect(socket).await.ok()?;
        stream.write_all(b"{\"op\":\"ping\"}\n").await.ok()?;
        let mut reply = Vec::new();
        BufReader::new(stream)
            .take(64)
            .read_until(b'\n', &mut reply)
            .await
            .ok()?;
        (serde_json::from_slice::<Value>(&reply).ok()?["ok"] == true).then_some(())
    };
    tokio::time::timeout(Duration::from_secs(5), check)
        .await
        .is_ok_and(|ok| ok.is_some())
}

/// Accepts connections from `client` (the worker's UID) on `socket` until the process ends.
pub async fn serve(socket: &Path, settings: Settings, client: u32) -> i32 {
    let _ = std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&settings.root);
    let _ = std::fs::remove_file(socket);
    let Ok(key) = write_key(socket) else {
        return 1;
    };
    let Ok(listener) = UnixListener::bind(socket) else {
        return 1;
    };
    // The folder's group lets the worker reach the socket; the peer check admits only it.
    if std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o660)).is_err() {
        return 1;
    }
    let settings = Arc::new(settings);
    let key: Arc<str> = key.into();
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        let (settings, key) = (Arc::clone(&settings), Arc::clone(&key));
        tokio::spawn(async move {
            let _ = connection(stream, &settings, client, &key).await;
        });
    }
}

/// Whether `sent` is `key`, taking the same time wherever they differ.
fn same_key(sent: &Value, key: &str) -> bool {
    let sent = sent.as_str().unwrap_or_default().as_bytes();
    let differs = sent
        .iter()
        .zip(key.as_bytes())
        .fold(0, |all, (a, b)| all | (a ^ b));
    sent.len() == key.len() && differs == 0
}

async fn connection(
    stream: UnixStream,
    settings: &Settings,
    client: u32,
    key: &str,
) -> std::io::Result<()> {
    let peer = stream.peer_cred()?.uid();
    // SAFETY: getuid takes no arguments and cannot fail.
    let own = peer == unsafe { libc::getuid() };
    if peer != client && !own {
        return Ok(());
    }
    let (read, mut write) = stream.into_split();
    let mut read = BufReader::new(read);
    let mut line = Vec::new();
    (&mut read)
        .take(MAX_REPLY as u64 + 1)
        .read_until(b'\n', &mut line)
        .await?;
    let header: Value = serde_json::from_slice(&line).unwrap_or(Value::Null);
    // The container's own health check may only ping, and a ping needs no key. Everything else
    // needs the worker's UID and this start's key.
    if header["op"] != "ping" && (peer != client || !same_key(&header["key"], key)) {
        static REFUSED: std::sync::Once = std::sync::Once::new();
        REFUSED.call_once(|| eprintln!("browser host: refused a request without its key"));
        return Ok(());
    }
    if header["op"] == "session" {
        return session(read, write, settings).await;
    }
    let root = settings.root.clone();
    let reply = tokio::task::spawn_blocking(move || folders(&root, &header))
        .await
        .unwrap_or_else(|_| json!({"error":true}));
    let mut data = reply.to_string().into_bytes();
    data.push(b'\n');
    write.write_all(&data).await
}

/// One answer about the private folders under `root`.
fn folders(root: &Path, header: &Value) -> Value {
    let sid = header["sid"].as_str().unwrap_or_default();
    let strings = |value: &Value| -> Vec<String> {
        value
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    match header["op"].as_str().unwrap_or_default() {
        "ping" => json!({"ok":true}),
        "usage" => json!({"bytes": folder_of(root, sid).map_or(0, |folder| folder_bytes(&folder))}),
        "purge" => {
            if let Some(folder) = folder_of(root, sid) {
                let _ = std::fs::remove_dir_all(folder);
            }
            json!({"ok":true})
        }
        "sweep" => {
            let (removed, usage) = sweep_folders(
                root,
                &strings(&header["keep"]),
                &strings(&header["running"]),
            );
            json!({"removed":removed,"usage":usage})
        }
        "artifact" => {
            let base = Path::new(header["base"].as_str().unwrap_or_default());
            match read_artifact(
                root,
                &Limits::default(),
                base,
                &header["trusted"],
                &header["artifact_id"],
            ) {
                Ok(content) => json!({"png_base64":super::base64::encode(&content)}),
                Err(_) => json!({"error":true}),
            }
        }
        _ => json!({"error":true}),
    }
}

/// Starts one `--browser-session` process in its own group and relays frames both ways;
/// when either side ends, gives the process a moment to close its browsers, then ends the
/// whole group.
async fn session(
    read: impl AsyncRead + Unpin,
    mut write: impl AsyncWrite + Unpin,
    settings: &Settings,
) -> std::io::Result<()> {
    let mut command = tokio::process::Command::new(std::env::current_exe()?);
    command
        .arg("--browser-session")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .env("V3_BROWSER_ROOT", &settings.root)
        .env("V3_PUBLIC_ORIGIN", &settings.origin)
        .env(
            "V3_BROWSER_SANDBOX",
            if settings.sandbox { "1" } else { "0" },
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(false);
    // SAFETY: setsid is async-signal-safe; Chromium's processes join this group.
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
        .unwrap_or(0);
    let (Some(mut stdin), Some(mut stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(std::io::Error::other("browser process pipes"));
    };
    let mut read = read;
    tokio::select! {
        _ = tokio::io::copy(&mut read, &mut stdin) => {}
        _ = tokio::io::copy(&mut stdout, &mut write) => {}
    }
    drop(stdin);
    if tokio::time::timeout(CLOSE_GRACE, child.wait())
        .await
        .is_err()
        && pid > 0
    {
        // SAFETY: killpg takes plain integers; the unreaped leader keeps the group id ours.
        unsafe {
            libc::killpg(pid, libc::SIGTERM);
        }
        if tokio::time::timeout(CLOSE_GRACE, child.wait())
            .await
            .is_err()
        {
            // SAFETY: as above.
            unsafe {
                libc::killpg(pid, libc::SIGKILL);
            }
            let _ = child.wait().await;
        }
    }
    if pid > 0 {
        // SAFETY: as above; ESRCH once everything has gone is expected.
        unsafe {
            libc::killpg(pid, libc::SIGKILL);
        }
    }
    // Closing only now tells the worker the process is gone: its cleanup removes the
    // chat's profile folder, which the next process for the same chat reuses.
    let _ = write.shutdown().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn ask(socket: &Path, request: &str) -> Value {
        let mut stream = UnixStream::connect(socket).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        stream.write_all(b"\n").await.unwrap();
        let mut reply = Vec::new();
        BufReader::new(stream)
            .read_until(b'\n', &mut reply)
            .await
            .unwrap();
        serde_json::from_slice(&reply).unwrap_or(Value::Null)
    }

    /// Asks as the worker does, with the host's current key.
    async fn ask_with_key(socket: &Path, request: Value) -> Value {
        let line = String::from_utf8(request_line(socket, request)).unwrap();
        ask(socket, line.trim_end()).await
    }

    async fn start(
        socket: &Path,
        settings: &Settings,
        client: u32,
    ) -> tokio::task::JoinHandle<i32> {
        let _ = std::fs::remove_file(socket);
        let host = tokio::spawn({
            let (socket, settings) = (socket.to_owned(), settings.clone());
            async move { serve(&socket, settings, client).await }
        });
        for _ in 0..100 {
            if socket.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        host
    }

    const SID: &str = "11111111-1111-4111-8111-111111111111";

    /// A folder with one stored screenshot of 7 bytes, its settings and this process's UID.
    fn fixture() -> (tempfile::TempDir, Settings, u32) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("browser");
        std::fs::create_dir_all(root.join(SID).join("artifacts")).unwrap();
        std::fs::write(root.join(SID).join("artifacts/a.png"), vec![0; 7]).unwrap();
        let settings = Settings {
            root,
            origin: "https://example.test".into(),
            host: None,
            sandbox: false,
        };
        let me = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(dir.path()).unwrap());
        (dir, settings, me)
    }

    #[tokio::test]
    async fn folder_requests_answer_only_the_client() {
        let (dir, settings, me) = fixture();
        let folder = settings.root.join(SID);
        let socket = dir.path().join("host.sock");
        start(&socket, &settings, me).await;
        assert!(ping(&socket).await);
        let usage = json!({"op":"usage","sid":SID});
        assert_eq!(ask_with_key(&socket, usage.clone()).await["bytes"], 7);
        let sweep = json!({"op":"sweep","keep":[SID],"running":[]});
        assert_eq!(ask_with_key(&socket, sweep).await["usage"][SID], 7);
        let outside = json!({"op":"purge","sid":"../x"});
        assert_eq!(ask_with_key(&socket, outside).await["ok"], true);
        assert!(folder.exists());
        let purge = json!({"op":"purge","sid":SID});
        assert_eq!(ask_with_key(&socket, purge).await["ok"], true);
        assert!(!folder.exists());
        // A host serving another client UID.
        let other = dir.path().join("other/host.sock");
        std::fs::create_dir(dir.path().join("other")).unwrap();
        start(&other, &settings, me + 1).await;
        // This process's own UID may still ping (the container health check) but not ask,
        // even with the key.
        assert!(ping(&other).await);
        assert_eq!(ask_with_key(&other, usage).await, Value::Null);
    }

    #[tokio::test]
    async fn the_workers_uid_alone_is_refused_every_operation() {
        let (dir, settings, me) = fixture();
        let socket = dir.path().join("host.sock");
        start(&socket, &settings, me).await;
        let key = std::fs::read_to_string(key_file(&socket)).unwrap();
        let mode = std::fs::metadata(key_file(&socket)).unwrap().permissions();
        assert_eq!(mode.mode() & 0o777, 0o640);
        let wrong = "0".repeat(key.len());
        for sent in [
            Value::Null,
            json!(""),
            json!(wrong),
            json!(key[1..]),
            json!(format!("{key}0")),
            json!([key]),
        ] {
            for op in ["session", "usage", "purge", "sweep", "artifact", "other"] {
                let request = json!({"op":op,"sid":SID,"keep":[],"running":[],"key":sent});
                assert_eq!(
                    ask(&socket, &request.to_string()).await,
                    Value::Null,
                    "{request}"
                );
            }
        }
        assert!(settings.root.join(SID).join("artifacts/a.png").exists());
        assert!(ping(&socket).await);
        assert_eq!(
            ask_with_key(&socket, json!({"op":"usage","sid":SID})).await["bytes"],
            7
        );
    }

    #[tokio::test]
    async fn a_restarted_host_serves_a_running_worker_and_refuses_the_last_key() {
        let (dir, settings, me) = fixture();
        let socket = dir.path().join("host.sock");
        let usage = json!({"op":"usage","sid":SID});
        let first = start(&socket, &settings, me).await;
        let old = String::from_utf8(request_line(&socket, usage.clone())).unwrap();
        assert_eq!(ask(&socket, old.trim_end()).await["bytes"], 7);
        first.abort();
        let _ = first.await;
        start(&socket, &settings, me).await;
        assert_eq!(ask_with_key(&socket, usage).await["bytes"], 7);
        assert_eq!(ask(&socket, old.trim_end()).await, Value::Null);
    }

    #[test]
    fn a_host_from_before_the_key_gets_the_request_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let line = request_line(&dir.path().join("host.sock"), json!({"op":"ping"}));
        assert_eq!(line, b"{\"op\":\"ping\"}\n");
    }
}
