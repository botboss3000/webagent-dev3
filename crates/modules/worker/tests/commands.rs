//! `shell` and `python` through a running worker, its supervisor (this test executable) and
//! the sandbox. Skipped where the kernel lacks Landlock ABI 6 (some build sandboxes).
mod harness;
use serde_json::{json, Value};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use webagent_worker::{files::Roots, serve, Config};

const SESSION: &str = "5e1f7c1a-9a4f-4d0b-9a65-3c1f3b1f2a10";

struct Worker {
    dir: tempfile::TempDir,
    socket: PathBuf,
}

fn sandbox_available() -> bool {
    match webagent_worker::sandbox::abi() {
        Ok(abi) if abi >= 6 => true,
        _ => {
            harness::skip("Landlock ABI 6 unavailable");
            false
        }
    }
}

async fn worker() -> Worker {
    let dir = tempfile::tempdir().expect("temporary directory");
    let control = dir.path().join("control");
    std::fs::create_dir_all(&control).expect("control");
    std::fs::write(control.join("dispatch.lock"), "").expect("lock");
    std::fs::write(control.join("shutoff"), "0").expect("shutoff");
    std::fs::create_dir_all(dir.path().join("workspaces")).expect("workspaces");
    let socket = dir.path().join("tools.sock");
    let config = Config {
        socket: socket.clone(),
        client_uid: std::fs::metadata(dir.path()).expect("directory").uid(),
        files: Roots {
            workspaces: dir.path().join("workspaces"),
            live_checkout: dir.path().join("absent-checkout"),
            control,
            context_config: dir.path().join("absent-context.json"),
            port_claims: dir.path().join("port-claims"),
            command_limits: dir.path().join("command-limits.json"),
        },
        runner: harness::runner(),
        plugin_runner: harness::plugin_runner(),
        packages: webagent_worker::plugins::Packages::container(),
        browser: webagent_worker::browser::Settings::container(),
    };
    tokio::spawn(serve(config));
    // Wait for the socket itself, not for a fixed second: a loaded machine only delays it.
    // The minute is a guard against a worker that never starts.
    for _ in 0..6000 {
        if socket.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(socket.exists(), "the worker never opened its socket");
    Worker { dir, socket }
}

impl Worker {
    fn workspace(&self) -> PathBuf {
        std::fs::canonicalize(self.dir.path().join("workspaces"))
            .expect("workspaces")
            .join(SESSION)
    }

    async fn send(&self, name: &str, arguments: Value, timeout: u64) -> (UnixStream, ()) {
        let mut stream = UnixStream::connect(&self.socket).await.expect("connect");
        let request = json!({"version":2,"id":"c","name":name,"workspace":SESSION,
            "arguments":arguments,"timeout_seconds":timeout});
        stream
            .write_all(format!("{request}\n").as_bytes())
            .await
            .expect("request");
        (stream, ())
    }

    async fn call(&self, name: &str, arguments: Value, timeout: u64) -> Value {
        self.call_with(name, arguments, timeout, Value::Null).await
    }

    /// A call carrying the `trusted` fields only the app sends.
    async fn call_with(&self, name: &str, arguments: Value, timeout: u64, trusted: Value) -> Value {
        let mut stream = UnixStream::connect(&self.socket).await.expect("connect");
        let request = json!({"version":2,"id":"c","name":name,"workspace":SESSION,
            "arguments":arguments,"timeout_seconds":timeout,"trusted":trusted});
        stream
            .write_all(format!("{request}\n").as_bytes())
            .await
            .expect("request");
        let mut line = Vec::new();
        BufReader::new(stream)
            .read_until(b'\n', &mut line)
            .await
            .expect("reply");
        let reply: Value = serde_json::from_slice(&line).expect("reply is JSON");
        reply["result"].clone()
    }
}

/// Forks up to 100 children. Past the 16-process allowance the tree is held (children and
/// parent sleep) until something stops it, so the supervisor's measurement always sees it:
/// a burst that ended between two measurements made the outcome depend on load. In the
/// build's test containers the kernel limit is not applied (root ignores `RLIMIT_NPROC`, and
/// for the service user it would count host tasks the container cannot see: `process_limit`
/// in `runner.rs`), so there only the supervisor stops the tree.
const FORKS: &str = "import os, time\npids = []\ntry:\n for i in range(100):\n  pid = os.fork()\n  if pid == 0:\n   time.sleep(600)\n   os._exit(0)\n  pids.append(pid)\n print('uncapped', flush=True)\nexcept OSError as e:\n print('capped', len(pids), e.errno, flush=True)\nif len(pids) >= 16:\n time.sleep(600)\nfor pid in pids:\n os.kill(pid, 9)";

/// The [`FORKS`] command never ran more than 16 processes unstopped: the supervisor stopped
/// the tree once it passed the allowance (exit 126), or the kernel limit refused a fork
/// (errno 11) within the allowance and the command ended by itself.
fn assert_forks_stay_under_16(forks: &Value) {
    let output = forks["output"].as_str().expect("text");
    if forks["exit_code"] == 126 {
        assert!(output.contains("more than 16 processes"), "{forks}");
        return;
    }
    assert_eq!(forks["exit_code"], 0, "{forks}");
    let started: u64 = output
        .strip_prefix("capped ")
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|count| count.parse().ok())
        .unwrap_or_else(|| panic!("{forks}"));
    assert!(
        started <= 16 && output.trim_end().ends_with(" 11"),
        "{forks}"
    );
}

/// Tight command limits in the worker's live limits file, read by the next command.
fn tight_limits(worker: &Worker) {
    std::fs::write(
        worker.dir.path().join("command-limits.json"),
        r#"{"schema_version":1,"memory_mb":128,"processes":16,"cpu_seconds":10}"#,
    )
    .expect("limits file");
}

async fn a_shell_command_runs_in_its_workspace_with_merged_output() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    let result = worker
        .call(
            "shell",
            json!({"command":"pwd; echo err >&2; echo \"$HOME\"; echo $V3_ALLOWED_LISTEN_PORTS; exit 3"}),
            30,
        )
        .await;
    assert_eq!(result["status"], "failed", "{result}");
    assert_eq!(result["exit_code"], 3);
    let output = result["output"].as_str().expect("text");
    let workspace = worker.workspace();
    let workspace = workspace.to_string_lossy();
    assert!(
        output.starts_with(&format!("{workspace}\nerr\n{workspace}\n")),
        "{output}"
    );
    assert_eq!(output.lines().nth(3).expect("ports").split(',').count(), 4);
}

async fn python_runs_isolated() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    let result = worker
        .call(
            "python",
            json!({"code":"import sys; print(sys.flags.isolated)"}),
            30,
        )
        .await;
    assert_eq!(result["status"], "success", "{result}");
    assert_eq!(result["output"], "1\n");
}

async fn commands_write_only_their_workspace_and_cannot_open_unix_sockets() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    let outside = worker.dir.path().join("outside.txt");
    let script = format!(
        "echo ok > inside.txt && cat inside.txt; echo no > {} || echo denied",
        outside.display()
    );
    let result = worker.call("shell", json!({"command":script}), 30).await;
    let output = result["output"].as_str().expect("text");
    assert!(
        output.starts_with("ok\n") && output.contains("denied"),
        "{output}"
    );
    assert!(!outside.exists());
    let result = worker
        .call(
            "python",
            json!({"code":"import socket\ntry:\n socket.socket(socket.AF_UNIX)\n print('open')\nexcept PermissionError:\n print('fenced')"}),
            30,
        )
        .await;
    assert_eq!(result["output"], "fenced\n", "{result}");
}

async fn a_timeout_stops_the_command_and_its_descendants() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    let marker = worker.workspace().join("late");
    // Arguments unique to this run, so the process check below finds only this test's sleeps.
    let child = format!("120.{}", std::process::id());
    let command = format!(
        "(sleep {child}; touch {}) & sleep {child}",
        marker.display()
    );
    let started = Instant::now();
    // Watch the process list while the call runs: both sleeps (the command's own and its
    // background descendant) must be seen, so the "gone" check below cannot pass vacuously.
    let seen = async {
        let deadline = Instant::now() + Duration::from_secs(60);
        while sleeps_running(&child) < 2 {
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        true
    };
    // 3 s rather than 1 s, so a loaded machine still starts both sleeps before the timeout.
    let (result, seen) = tokio::join!(worker.call("shell", json!({ "command": command }), 3), seen);
    assert_eq!(result["status"], "timeout", "{result}");
    assert!(
        seen,
        "the command and its descendant were never both seen running; reply: {}; {}; {}",
        short(&result),
        matching_sleeps(&child),
        own_processes()
    );
    // Generous for a loaded machine, and still far below the 120 s the command would run.
    assert!(started.elapsed() < Duration::from_secs(60));
    // Wait for the event, not a fixed time: both sleeps gone. They would run 120 s on their
    // own, so only the timeout ends them in time.
    let deadline = Instant::now() + Duration::from_secs(60);
    while sleeps_running(&child) > 0 {
        assert!(
            Instant::now() < deadline,
            "the command or a descendant outlived the timeout"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!marker.exists(), "a descendant outlived the timeout");
}

/// How many live processes are `sleep` with exactly this argument; zombies have no command line.
fn sleeps_running(argument: &str) -> usize {
    std::fs::read_dir("/proc")
        .expect("the process list is readable")
        .flatten()
        .filter(|entry| {
            let Ok(cmdline) = std::fs::read(entry.path().join("cmdline")) else {
                return false;
            };
            let mut args = cmdline.split(|byte| *byte == 0);
            args.next()
                .is_some_and(|program| program.ends_with(b"sleep"))
                && args.any(|arg| arg == argument.as_bytes())
        })
        .count()
}

async fn a_caller_that_hangs_up_stops_the_command() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    let marker = worker.workspace().join("after-hang-up");
    let (stream, ()) = worker
        .send(
            "shell",
            json!({"command":format!("sleep 2; touch {}", marker.display())}),
            30,
        )
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(stream);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(!marker.exists(), "the command outlived its caller");
}

async fn output_is_capped_at_one_mebibyte() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    let result = worker
        .call("python", json!({"code":"print('x' * 2000000)"}), 30)
        .await;
    assert_eq!(result["truncated"], true);
    assert_eq!(result["output"].as_str().expect("text").len(), 1024 * 1024);
}

async fn task_scoped_commands_are_refused() {
    let worker = worker().await;
    let result = worker
        .call("shell", json!({"command":"true","task_id":"t"}), 30)
        .await;
    assert_eq!(result["output"], "Task scope unsupported");
}

async fn a_run_stop_stops_the_workspace_commands() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    let marker = worker.workspace().join("after-run-stop");
    let nap = format!("121.{}", std::process::id());
    let (mut stream, ()) = worker
        .send(
            "shell",
            json!({"command":format!("sleep {nap}; touch {}", marker.display())}),
            30,
        )
        .await;
    // Stop only once the command runs; a loaded machine may start it late.
    wait_for_sleeps_on(&nap, 1, "the command never started", Some(&mut stream)).await;
    let stopped = worker.call("run_stop", json!({}), 30).await;
    assert_eq!(stopped, json!({"status":"success"}));
    let mut line = Vec::new();
    BufReader::new(stream)
        .read_until(b'\n', &mut line)
        .await
        .expect("reply");
    let reply: Value = serde_json::from_slice(&line).expect("reply is JSON");
    assert_eq!(reply["result"]["output"], "Session not found");
    wait_for_sleeps(&nap, 0, "the command outlived the run stop").await;
    // A shell that survived its sleep would write the marker a moment later.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!marker.exists(), "the command outlived the run stop");
}

/// Waits until exactly `count` of this test's `sleep` processes run, failing after a generous
/// minute. The sleeps last 120 s, so reaching zero within it means they were stopped.
async fn wait_for_sleeps(argument: &str, count: usize, failure: &str) {
    wait_for_sleeps_on(argument, count, failure, None).await;
}

/// As [`wait_for_sleeps`]; on failure the message also carries the call's reply, when one
/// arrives on `stream` within two seconds (a refused fork ends the command early), and
/// this test's own processes. Reply first: the broker keeps only about 2 KB of a panic.
async fn wait_for_sleeps_on(
    argument: &str,
    count: usize,
    failure: &str,
    stream: Option<&mut UnixStream>,
) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while sleeps_running(argument) != count {
        if Instant::now() >= deadline {
            let reply = match stream {
                Some(stream) => {
                    let mut line = Vec::new();
                    let mut reader = BufReader::new(stream);
                    let read = reader.read_until(b'\n', &mut line);
                    match tokio::time::timeout(Duration::from_secs(2), read).await {
                        Ok(_) => String::from_utf8_lossy(&line).chars().take(600).collect(),
                        Err(_) => "none yet".to_owned(),
                    }
                }
                None => "not read".to_owned(),
            };
            panic!(
                "{failure}; reply: {reply}; {}; {}",
                matching_sleeps(argument),
                own_processes()
            );
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// This test's `sleep` processes (found as [`sleeps_running`] finds them) as "pid ppid
/// state", wherever they now belong: a detached child is re-parented outside the test's
/// own processes.
fn matching_sleeps(argument: &str) -> String {
    let mut lines = Vec::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Ok(cmdline) = std::fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        let mut args = cmdline.split(|byte| *byte == 0);
        let matches = args
            .next()
            .is_some_and(|program| program.ends_with(b"sleep"))
            && args.any(|arg| arg == argument.as_bytes());
        if !matches {
            continue;
        }
        let stat = std::fs::read_to_string(entry.path().join("stat")).unwrap_or_default();
        let tail = stat.rsplit_once(')').map_or("", |(_, tail)| tail);
        let mut fields = tail.split_whitespace();
        let state = fields.next().unwrap_or("?");
        let ppid = fields.next().unwrap_or("?");
        lines.push(format!(
            "{} {ppid} {state}",
            entry.file_name().to_string_lossy()
        ));
    }
    format!("matching sleeps ({}): {}", lines.len(), lines.join(", "))
}

/// A reply cut to 600 characters, so the process list still fits the kept excerpt.
fn short(reply: &Value) -> String {
    reply.to_string().chars().take(600).collect()
}

/// This test process's descendants (the worker runs in-process, so its commands are among
/// them) as "pid ppid state name", at most 25. Names only: no command lines or environment.
fn own_processes() -> String {
    let mut parents = Vec::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        // "pid (name) state ppid ...": the name may hold spaces, so split at the last ')'.
        let Some((head, tail)) = stat.rsplit_once(')') else {
            continue;
        };
        let name = head.split_once('(').map_or("", |(_, name)| name).to_owned();
        let mut fields = tail.split_whitespace();
        let state = fields.next().unwrap_or("?").to_owned();
        let ppid = fields
            .next()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0);
        parents.push((pid, ppid, state, name));
    }
    let mut found = vec![std::process::id()];
    let mut changed = true;
    while changed {
        changed = false;
        for (pid, ppid, _, _) in &parents {
            if !found.contains(pid) && found.contains(ppid) {
                found.push(*pid);
                changed = true;
            }
        }
    }
    let lines: Vec<String> = parents
        .iter()
        .filter(|(pid, ..)| found[1..].contains(pid))
        .take(25)
        .map(|(pid, ppid, state, name)| format!("{pid} {ppid} {state} {name}"))
        .collect();
    format!("own processes ({}): {}", found.len() - 1, lines.join(", "))
}

const DOUBLE_FORK: &str = "import os,time\n\
if os.fork()==0:\n os.setsid()\n if os.fork()!=0: os._exit(0)\n \
time.sleep(2); open('detached-survived','w').write('bad'); os._exit(0)\n";

async fn a_cancelled_command_takes_its_double_forked_new_session_child_with_it() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    // The detached grandchild becomes a visible 120 s sleep, so the test can see it start and end.
    // The command's own limit (300 s) is far past the 60 s wait, so only the cancel can end it in time.
    let nap = format!("122.{}", std::process::id());
    let code = format!(
        "import os,time\nif os.fork()==0:\n os.setsid()\n if os.fork()!=0: os._exit(0)\n \
         os.execvp('sh',['sh','-c','sleep {nap}; echo bad > detached-survived'])\n\
         time.sleep(300)\n"
    );
    let (mut stream, ()) = worker.send("python", json!({ "code": code }), 300).await;
    // Cancel only once the detached child runs; a loaded machine may start it late.
    wait_for_sleeps_on(
        &nap,
        1,
        "the detached child never started",
        Some(&mut stream),
    )
    .await;
    drop(stream);
    wait_for_sleeps(&nap, 0, "the detached child outlived the cancel").await;
    // A shell that survived its sleep would write the file a moment later.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!worker.workspace().join("detached-survived").exists());
}

async fn a_finished_command_leaves_no_detached_child_behind() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    let result = worker.call("python", json!({"code":DOUBLE_FORK}), 30).await;
    assert_eq!(result["status"], "success", "{result}");
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(!worker.workspace().join("detached-survived").exists());
}

async fn commands_read_outside_their_workspace_but_cannot_change_it() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    let private = worker.dir.path().join("unrelated-private");
    std::fs::write(&private, "PRIVATE_FIXTURE").expect("fixture");
    let read = worker
        .call(
            "shell",
            json!({"command":format!("cat {}", private.display())}),
            30,
        )
        .await;
    assert_eq!(read["output"], "PRIVATE_FIXTURE", "{read}");
    let write = worker
        .call(
            "shell",
            json!({"command":format!("echo changed > {}", private.display())}),
            30,
        )
        .await;
    assert_eq!(write["status"], "failed");
    assert_eq!(
        std::fs::read_to_string(&private).expect("fixture"),
        "PRIVATE_FIXTURE"
    );
}

async fn commands_connect_only_to_web_preview_and_ephemeral_ports() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    // A fixture listener on an ephemeral port is reachable; one on an internal-service style
    // port outside the allowed ports is not.
    let open = std::net::TcpListener::bind("127.0.0.1:0").expect("ephemeral listener");
    let blocked = (15000..15200)
        .find_map(|port| std::net::TcpListener::bind(("127.0.0.1", port)).ok())
        .expect("blocked-port listener");
    let probe = |port: u16| {
        format!(
            "import socket\ntry:\n socket.create_connection(('127.0.0.1',{port}),2).close();print('open')\nexcept OSError as e:print('denied',e.errno)"
        )
    };
    let reached = worker
        .call(
            "python",
            json!({"code":probe(open.local_addr().expect("address").port())}),
            30,
        )
        .await;
    assert_eq!(
        reached["output"].as_str().map(str::trim),
        Some("open"),
        "{reached}"
    );
    let refused = worker
        .call(
            "python",
            json!({"code":probe(blocked.local_addr().expect("address").port())}),
            30,
        )
        .await;
    assert_eq!(
        refused["output"].as_str().map(str::trim),
        Some("denied 13"),
        "{refused}"
    );
}

async fn shutoff_stops_commands_before_they_start() {
    let worker = worker().await;
    std::fs::write(worker.dir.path().join("control/shutoff"), "1").expect("shutoff");
    let result = worker
        .call("shell", json!({"command":"touch forbidden"}), 30)
        .await;
    assert!(
        result["output"]
            .as_str()
            .is_some_and(|text| text.contains("again in about a minute")),
        "{result}"
    );
    assert_eq!(result["error_kind"], "execution_disabled");
    assert!(!worker.workspace().join("forbidden").exists());
}

/// The Sandbox ability's limits as the app sends them, with `overrides` applied.
fn sandbox_limits(overrides: Value) -> Value {
    let mut sandbox = json!({"timeout_seconds":30,"memory_mb":256,"processes":16,
        "file_mb":1,"open_files":256,"folder_mb":3,"read_kb":64,"room_bytes":u64::MAX});
    for (key, value) in overrides.as_object().expect("overrides") {
        sandbox[key] = value.clone();
    }
    json!({"sandbox":sandbox})
}

impl Worker {
    async fn sandbox(&self, name: &str, arguments: Value) -> Value {
        self.call_with(name, arguments, 60, sandbox_limits(json!({})))
            .await
    }
}

async fn sandbox_tools_need_the_apps_limits() {
    let worker = worker().await;
    let result = worker
        .call("sandbox_shell", json!({"command":"touch made"}), 30)
        .await;
    assert_eq!(result["output"], "Sandbox limits missing", "{result}");
    assert!(!worker.workspace().join("sandbox/made").exists());
}

async fn sandbox_commands_see_only_their_scratch_folder() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    std::fs::create_dir_all(worker.workspace()).expect("workspace");
    let beside = worker.workspace().join("beside.txt");
    std::fs::write(&beside, "WORKSPACE_FIXTURE").expect("fixture");
    let private = worker.dir.path().join("unrelated-private");
    std::fs::write(&private, "PRIVATE_FIXTURE").expect("fixture");
    let script = format!(
        "pwd; echo ok > inside.txt && cat inside.txt; \
         cat {beside} || echo no-workspace; cat {private} || echo no-private; \
         echo x > {private} || echo no-write; ls /proc >/dev/null 2>&1 || echo no-proc; \
         cat /etc/hostname 2>/dev/null || echo no-etc; ls / >/dev/null 2>&1 || echo no-root; \
         kill -0 $PPID 2>/dev/null || echo no-signal; ln -s {private} link; cat link || echo no-link",
        beside = beside.display(),
        private = private.display()
    );
    let result = worker
        .sandbox("sandbox_shell", json!({"command":script}))
        .await;
    let output = result["output"].as_str().expect("text");
    let scratch = worker.workspace().join("sandbox");
    assert!(
        output.starts_with(&format!("{}\nok\n", scratch.display())),
        "{output}"
    );
    for refused in [
        "no-workspace",
        "no-private",
        "no-write",
        "no-proc",
        "no-etc",
        "no-root",
        "no-signal",
        "no-link",
    ] {
        assert!(output.contains(refused), "{refused} missing: {output}");
    }
    assert!(!output.contains("FIXTURE"), "{output}");
    assert_eq!(
        std::fs::read_to_string(&private).expect("kept"),
        "PRIVATE_FIXTURE"
    );
}

async fn sandbox_commands_have_no_network() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    let open = std::net::TcpListener::bind("127.0.0.1:0").expect("ephemeral listener");
    let port = open.local_addr().expect("address").port();
    let code = format!(
        "import socket\n\
         for family, kind in [(socket.AF_INET, socket.SOCK_STREAM), (socket.AF_INET, socket.SOCK_DGRAM), \
         (socket.AF_INET6, socket.SOCK_DGRAM), (socket.AF_UNIX, socket.SOCK_STREAM)]:\n \
         try:\n  s = socket.socket(family, kind); s.connect(('127.0.0.1', {port})) if family == socket.AF_INET else None; print('open')\n \
         except OSError as e:\n  print('denied', e.errno)"
    );
    let result = worker.sandbox("sandbox_python", json!({"code":code})).await;
    assert_eq!(
        result["output"], "denied 1\ndenied 1\ndenied 1\ndenied 1\n",
        "{result}"
    );
}

async fn sandbox_commands_run_under_resource_limits() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    let memory = worker
        .sandbox(
            "sandbox_python",
            json!({"code":"try:\n b = bytearray(600 * 1024 * 1024); print('allocated')\nexcept MemoryError:\n print('memory capped')"}),
        )
        .await;
    assert_eq!(memory["output"], "memory capped\n", "{memory}");
    let large = worker
        .sandbox(
            "sandbox_python",
            json!({"code":"try:\n open('big','wb').write(b'x' * (2 * 1024 * 1024)); print('written')\nexcept OSError as e:\n print('file capped', e.errno)"}),
        )
        .await;
    assert_eq!(large["output"], "file capped 27\n", "{large}");
    let big = std::fs::metadata(worker.workspace().join("sandbox/big")).expect("partial file");
    assert!(big.len() <= 1024 * 1024);
    let forks = worker
        .sandbox("sandbox_python", json!({ "code": FORKS }))
        .await;
    assert_forks_stay_under_16(&forks);
}

async fn sandbox_commands_stop_at_the_folder_cap() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    let result = worker
        .sandbox(
            "sandbox_shell",
            json!({"command":"i=0; while true; do head -c 900000 /dev/zero > f$i || exit 9; i=$((i+1)); done"}),
        )
        .await;
    assert_eq!(result["exit_code"], 125, "{result}");
    assert!(result["output"]
        .as_str()
        .expect("text")
        .contains("size limit"));
    let refused = worker
        .sandbox("sandbox_shell", json!({"command":"echo more > g"}))
        .await;
    assert!(
        refused["output"]
            .as_str()
            .expect("text")
            .starts_with("Sandbox folder is full"),
        "{refused}"
    );
    let freed = worker
        .sandbox("sandbox_file", json!({"action":"delete","path":"f0"}))
        .await;
    assert_eq!(freed["status"], "success", "{freed}");
}

async fn sandbox_files_round_trip_inside_the_scratch_folder() {
    let worker = worker().await;
    let wrote = worker
        .sandbox(
            "sandbox_file",
            json!({"action":"write","path":"element/index.html","content":"<p>hi</p>"}),
        )
        .await;
    assert_eq!(wrote["status"], "success", "{wrote}");
    let read = worker
        .sandbox(
            "sandbox_file",
            json!({"action":"read","path":"element/index.html"}),
        )
        .await;
    assert_eq!(read["output"], "<p>hi</p>", "{read}");
    let escape = worker
        .sandbox(
            "sandbox_file",
            json!({"action":"write","path":"../outside.txt","content":"x"}),
        )
        .await;
    assert_eq!(escape["status"], "failed");
    assert!(!worker.workspace().join("outside.txt").exists());
    let usage: Value = serde_json::from_slice(
        &std::fs::read(worker.dir.path().join("sandbox-usage.json")).expect("usage"),
    )
    .expect("usage JSON");
    assert!(usage[SESSION].as_u64().expect("bytes") >= 9);
}

async fn saved_elements_are_read_only_in_the_sandbox() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    let put = json!({"action":"put","path":"mine/toggle","revision":2,"html":"<p>saved</p>"});
    let refused = worker.call("sandbox_element", put.clone(), 30).await;
    assert_eq!(refused["status"], "failed", "{refused}");
    let synced = worker
        .call_with("sandbox_element", put, 30, json!({"element_sync":true}))
        .await;
    assert_eq!(synced["status"], "success", "{synced}");
    let status = worker
        .call_with(
            "sandbox_element",
            json!({"action":"status"}),
            30,
            json!({"element_sync":true}),
        )
        .await;
    assert_eq!(status["output"]["revisions"]["mine/toggle"], 2, "{status}");
    let shell = worker
        .sandbox(
            "sandbox_shell",
            json!({"command":"cat ../saved/mine/toggle/index.html; echo; echo x > ../saved/mine/toggle/index.html || echo read-only"}),
        )
        .await;
    assert_eq!(
        shell["output"]
            .as_str()
            .map(|o| o.contains("<p>saved</p>") && o.contains("read-only")),
        Some(true),
        "{shell}"
    );
    let read = worker
        .sandbox(
            "sandbox_file",
            json!({"action":"read","path":"saved/mine/toggle/index.html"}),
        )
        .await;
    assert_eq!(read["output"], "<p>saved</p>", "{read}");
    let write = worker
        .sandbox(
            "sandbox_file",
            json!({"action":"write","path":"saved/mine/toggle/index.html","content":"x"}),
        )
        .await;
    assert_eq!(write["status"], "failed", "{write}");
    let own = worker
        .sandbox(
            "sandbox_file",
            json!({"action":"write","path":"draft/index.html","content":"<p>draft</p>"}),
        )
        .await;
    assert_eq!(own["status"], "success", "{own}");
    let proposed = worker
        .call_with(
            "sandbox_element",
            json!({"action":"read","folder":"draft"}),
            30,
            json!({"element_sync":true}),
        )
        .await;
    assert_eq!(proposed["output"]["html"], "<p>draft</p>", "{proposed}");
}

async fn commands_are_stopped_past_their_whole_trees_limits() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    tight_limits(&worker);
    let ordinary = worker
        .call("shell", json!({"command":"echo fine"}), 30)
        .await;
    assert_eq!(ordinary["output"], "fine\n", "{ordinary}");
    // Four processes of 60 MB each stay under 128 MB alone but not together.
    let memory = worker
        .call(
            "shell",
            json!({"command":"for i in 1 2 3 4; do python3 -c \"b = b'x' * (60 * 1024 * 1024); import time; time.sleep(30)\" & done; wait"}),
            60,
        )
        .await;
    assert_eq!(memory["exit_code"], 137, "{memory}");
    assert!(
        memory["output"]
            .as_str()
            .expect("text")
            .contains("more than 128 MB of memory"),
        "{memory}"
    );
    // Two busy processes pass 10 CPU seconds together. The bound is in processor time, not
    // wall time, so a loaded machine only makes it slower: under 20 s means the tree's total
    // was counted (each process alone would reach 10 s, 20 s together) and the supervisor
    // stopped it soon after.
    let cpu = worker
        .call(
            "shell",
            json!({"command":"python3 -c 'while 1: pass' & python3 -c 'while 1: pass'"}),
            600,
        )
        .await;
    assert_eq!(cpu["exit_code"], 152, "{cpu}");
    assert!(
        cpu["output"]
            .as_str()
            .expect("text")
            .contains("more than 10 seconds of CPU time"),
        "{cpu}"
    );
    let spent = cpu["cpu_seconds"].as_f64().expect("cpu seconds");
    assert!((10.0..20.0).contains(&spent), "{cpu}");
    let forks = worker.call("python", json!({ "code": FORKS }), 60).await;
    assert_forks_stay_under_16(&forks);
}

/// Another chat's workspace with a file, laid out so that a link to it, or to a folder in it,
/// would fit in place of `saved` or `sandbox`.
fn other_chat(worker: &Worker) -> PathBuf {
    let other = worker
        .workspace()
        .with_file_name("5e1f7c1a-9a4f-4d0b-9a65-3c1f3b1f2a99");
    std::fs::create_dir_all(other.join("mine/toggle")).expect("other workspace");
    std::fs::write(other.join("private.txt"), "OTHER_CHAT").expect("fixture");
    std::fs::write(other.join("mine/toggle/index.html"), "OTHER_CHAT").expect("fixture");
    other
}

/// Swaps `workspace/name` with a link to `target` over and over until dropped, then leaves the
/// folder in place.
struct Swap {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Swap {
    fn start(workspace: PathBuf, name: &'static str, target: &std::path::Path) -> Self {
        std::os::unix::fs::symlink(target, workspace.join("link")).expect("link");
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopped = std::sync::Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            let folder = std::fs::File::open(&workspace).expect("workspace");
            while !stopped.load(std::sync::atomic::Ordering::SeqCst) {
                for pause in [40, 200] {
                    rustix::fs::renameat_with(
                        &folder,
                        name,
                        &folder,
                        "link",
                        rustix::fs::RenameFlags::EXCHANGE,
                    )
                    .expect("exchange");
                    std::thread::sleep(Duration::from_micros(pause));
                }
            }
        });
        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Swap {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn a_link_in_place_of_a_sandbox_folder_is_refused() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    std::fs::create_dir_all(worker.workspace()).expect("workspace");
    let other = other_chat(&worker);
    let look = json!({"command":format!(
        "cat private.txt ../saved/private.txt {}/private.txt; echo x > {}/written; echo STARTED",
        other.display(),
        other.display()
    )});
    for name in ["saved", "sandbox"] {
        let link = worker.workspace().join(name);
        std::os::unix::fs::symlink(&other, &link).expect("link");
        let refused = worker.sandbox("sandbox_shell", look.clone()).await;
        assert_eq!(refused["status"], "failed", "{refused}");
        let output = refused["output"].as_str().expect("text");
        assert!(
            output.contains(&format!("mv {name} {name}-old")) && !output.contains("STARTED"),
            "{output}"
        );
        // What the refusal says to do works, with a command of the chat's own.
        let command = json!({"command":format!("mv {name} {name}-old")});
        let moved = worker.call("shell", command, 30).await;
        assert_eq!(moved["exit_code"], 0, "{moved}");
        let runs = worker
            .sandbox("sandbox_shell", json!({"command":"echo STARTED"}))
            .await;
        assert_eq!(runs["output"], "STARTED\n", "{runs}");
        if name == "sandbox" {
            break;
        }
        std::fs::remove_dir_all(worker.workspace().join("sandbox")).expect("clear");
    }
    assert!(!other.join("written").exists());
}

async fn a_folder_swapped_for_a_link_while_a_command_starts_opens_nothing_else() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    let other = other_chat(&worker);
    std::fs::create_dir_all(worker.workspace().join("sandbox")).expect("sandbox");
    std::fs::create_dir_all(worker.workspace().join("saved")).expect("saved");
    let look = json!({"command":format!(
        "cat {}/private.txt; echo x > {}/written; echo STARTED",
        other.display(),
        other.display()
    )});
    for name in ["sandbox", "saved"] {
        let swap = Swap::start(worker.workspace(), name, &other);
        let mut ran = 0;
        for _ in 0..60 {
            let result = worker.sandbox("sandbox_shell", look.clone()).await;
            let output = result["output"].as_str().expect("text");
            assert!(!output.contains("OTHER_CHAT"), "{name}: {output}");
            ran += usize::from(output.contains("STARTED"));
        }
        drop(swap);
        std::fs::remove_file(worker.workspace().join("link")).expect("link");
        assert!(ran > 0, "{name}: no command met the folder itself");
    }
    assert!(!other.join("written").exists());
}

async fn syncing_a_saved_element_never_leaves_the_workspace() {
    let worker = worker().await;
    let other = other_chat(&worker);
    let trusted = json!({"element_sync":true});
    let put = json!({"action":"put","path":"mine/toggle","revision":2,"html":"<p>new</p>"});
    let remove = json!({"action":"remove","path":"mine/toggle"});
    std::fs::create_dir_all(worker.workspace()).expect("workspace");
    // A link higher up in the path is refused too.
    std::fs::create_dir(worker.workspace().join("saved")).expect("saved");
    let link = worker.workspace().join("saved/mine");
    std::os::unix::fs::symlink(other.join("mine"), &link).expect("link");
    let refused = worker
        .call_with("sandbox_element", remove.clone(), 30, trusted.clone())
        .await;
    assert_eq!(refused["status"], "failed", "{refused}");
    std::fs::remove_file(&link).expect("link");
    // Reading a copy's revision never follows a link.
    std::fs::write(other.join("number.txt"), "7").expect("fixture");
    let copy = worker.workspace().join("saved/mine/linked");
    std::fs::create_dir_all(&copy).expect("copy");
    std::os::unix::fs::symlink(other.join("number.txt"), copy.join(".revision")).expect("link");
    let status = worker
        .call_with(
            "sandbox_element",
            json!({"action":"status"}),
            30,
            trusted.clone(),
        )
        .await;
    assert_eq!(
        status["output"]["revisions"],
        json!({"mine/linked":null}),
        "{status}"
    );
    let swap = Swap::start(worker.workspace(), "saved", &other);
    let mut done = 0;
    for _ in 0..200 {
        for request in [&put, &remove] {
            let result = worker
                .call_with("sandbox_element", request.clone(), 30, trusted.clone())
                .await;
            done += usize::from(result["status"] == "success");
        }
    }
    drop(swap);
    assert!(done > 0, "no sync met the folder itself");
    assert_eq!(
        std::fs::read_to_string(other.join("mine/toggle/index.html")).expect("kept"),
        "OTHER_CHAT"
    );
    assert!(!other.join("shared").exists() && !other.join("mine/toggle/.revision").exists());
}

async fn links_inside_a_workspace_keep_working() {
    if !sandbox_available() {
        return;
    }
    let worker = worker().await;
    let script = "mkdir -p real && echo text > real/file && ln -s real link && ln -s ../real/file real/again \
                  && cat link/file real/again";
    let shell = worker.call("shell", json!({"command":script}), 30).await;
    assert_eq!(shell["output"], "text\ntext\n", "{shell}");
    let sandbox = worker
        .sandbox("sandbox_shell", json!({"command":script}))
        .await;
    assert_eq!(sandbox["output"], "text\ntext\n", "{sandbox}");
}

fn main() {
    harness::main(&[
        ("a_link_in_place_of_a_sandbox_folder_is_refused", || {
            Box::pin(a_link_in_place_of_a_sandbox_folder_is_refused())
        }),
        (
            "a_folder_swapped_for_a_link_while_a_command_starts_opens_nothing_else",
            || Box::pin(a_folder_swapped_for_a_link_while_a_command_starts_opens_nothing_else()),
        ),
        ("syncing_a_saved_element_never_leaves_the_workspace", || {
            Box::pin(syncing_a_saved_element_never_leaves_the_workspace())
        }),
        ("links_inside_a_workspace_keep_working", || {
            Box::pin(links_inside_a_workspace_keep_working())
        }),
        ("commands_are_stopped_past_their_whole_trees_limits", || {
            Box::pin(commands_are_stopped_past_their_whole_trees_limits())
        }),
        ("saved_elements_are_read_only_in_the_sandbox", || {
            Box::pin(saved_elements_are_read_only_in_the_sandbox())
        }),
        ("sandbox_tools_need_the_apps_limits", || {
            Box::pin(sandbox_tools_need_the_apps_limits())
        }),
        ("sandbox_commands_see_only_their_scratch_folder", || {
            Box::pin(sandbox_commands_see_only_their_scratch_folder())
        }),
        ("sandbox_commands_have_no_network", || {
            Box::pin(sandbox_commands_have_no_network())
        }),
        ("sandbox_commands_run_under_resource_limits", || {
            Box::pin(sandbox_commands_run_under_resource_limits())
        }),
        ("sandbox_commands_stop_at_the_folder_cap", || {
            Box::pin(sandbox_commands_stop_at_the_folder_cap())
        }),
        ("sandbox_files_round_trip_inside_the_scratch_folder", || {
            Box::pin(sandbox_files_round_trip_inside_the_scratch_folder())
        }),
        (
            "a_shell_command_runs_in_its_workspace_with_merged_output",
            || Box::pin(a_shell_command_runs_in_its_workspace_with_merged_output()),
        ),
        ("python_runs_isolated", || Box::pin(python_runs_isolated())),
        (
            "commands_write_only_their_workspace_and_cannot_open_unix_sockets",
            || Box::pin(commands_write_only_their_workspace_and_cannot_open_unix_sockets()),
        ),
        ("a_timeout_stops_the_command_and_its_descendants", || {
            Box::pin(a_timeout_stops_the_command_and_its_descendants())
        }),
        ("a_caller_that_hangs_up_stops_the_command", || {
            Box::pin(a_caller_that_hangs_up_stops_the_command())
        }),
        ("output_is_capped_at_one_mebibyte", || {
            Box::pin(output_is_capped_at_one_mebibyte())
        }),
        ("task_scoped_commands_are_refused", || {
            Box::pin(task_scoped_commands_are_refused())
        }),
        ("a_run_stop_stops_the_workspace_commands", || {
            Box::pin(a_run_stop_stops_the_workspace_commands())
        }),
        (
            "a_cancelled_command_takes_its_double_forked_new_session_child_with_it",
            || Box::pin(a_cancelled_command_takes_its_double_forked_new_session_child_with_it()),
        ),
        ("a_finished_command_leaves_no_detached_child_behind", || {
            Box::pin(a_finished_command_leaves_no_detached_child_behind())
        }),
        (
            "commands_read_outside_their_workspace_but_cannot_change_it",
            || Box::pin(commands_read_outside_their_workspace_but_cannot_change_it()),
        ),
        (
            "commands_connect_only_to_web_preview_and_ephemeral_ports",
            || Box::pin(commands_connect_only_to_web_preview_and_ephemeral_ports()),
        ),
        ("shutoff_stops_commands_before_they_start", || {
            Box::pin(shutoff_stops_commands_before_they_start())
        }),
    ]);
}
