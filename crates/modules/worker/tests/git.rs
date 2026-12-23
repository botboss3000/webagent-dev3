//! `git_tool` reads and the repository watch on fixture repositories, through the module
//! the worker dispatches to. Skipped where the kernel lacks Landlock ABI 6.
mod harness;
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

fn git(repo: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@t",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(repo)
        .status()
        .expect("git");
    assert!(status.success(), "git {args:?}");
}

/// A workspace with `webagent-v3` (two commits, a modified file, an untracked file, a
/// staged file), `unsafe` (an ssh command in its config) and `leaky` (a committed
/// credential-shaped line).
fn workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("workspace");
    let repo = dir.path().join("webagent-v3");
    std::fs::create_dir_all(repo.join("src")).expect("repo");
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "one\n").expect("file");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "first"]);
    std::fs::write(repo.join("a.txt"), "one\ntwo\n").expect("file");
    git(&repo, &["commit", "-qam", "second change"]);
    std::fs::write(repo.join("a.txt"), "one\ntwo\nthree\n").expect("file");
    std::fs::write(repo.join("new.txt"), "new\n").expect("file");
    for (name, config) in [("unsafe", true), ("leaky", false)] {
        let other = dir.path().join(name);
        std::fs::create_dir_all(&other).expect("repo");
        git(&other, &["init", "-q"]);
        let line = ["pass", "word = \"", "abcdefghijklmnopqrs", "\"\n"].concat();
        std::fs::write(other.join("conf"), line).expect("file");
        git(&other, &["add", "."]);
        git(&other, &["commit", "-qm", "only"]);
        if config {
            git(&other, &["config", "core.sshCommand", "ssh -i key"]);
        }
    }
    dir
}

fn available() -> bool {
    let ok = webagent_worker::sandbox::abi().is_ok_and(|abi| abi >= 6);
    if !ok {
        eprintln!("skipped: Landlock ABI 6 unavailable");
    }
    ok
}

async fn read(base: &Path, args: Value) -> Value {
    let base = std::fs::canonicalize(base).expect("base");
    webagent_worker::git::execute(&base, "git_tool", &args, &Value::Null).await
}

async fn status_reports_changes_with_a_stable_review_digest() {
    if !available() {
        return;
    }
    let dir = workspace();
    let first = read(dir.path(), json!({"operation":"status"})).await;
    assert_eq!(first["status"], "success", "{first}");
    let output = &first["output"];
    assert_eq!(output["head"].as_str().map(str::len), Some(40));
    assert!(output["status"]
        .as_str()
        .unwrap_or_default()
        .contains(" M a.txt"));
    assert_eq!(output["notice"]["dirty"], true);
    assert_eq!(output["has_upstream"], false);
    let second = read(dir.path(), json!({"operation":"status","repo":""})).await;
    assert_eq!(second["output"]["review_sha256"], output["review_sha256"]);
    std::fs::write(dir.path().join("webagent-v3/new.txt"), "changed\n").expect("file");
    let third = read(dir.path(), json!({"operation":"status"})).await;
    assert_ne!(third["output"]["review_sha256"], output["review_sha256"]);
}

async fn reads_return_git_text() {
    if !available() {
        return;
    }
    let dir = workspace();
    let log = read(dir.path(), json!({"operation":"log","limit":1})).await;
    assert!(
        log["output"]["text"]
            .as_str()
            .unwrap_or_default()
            .ends_with(" second change\n"),
        "{log}"
    );
    let diff = read(dir.path(), json!({"operation":"diff","paths":["a.txt"]})).await;
    assert!(
        diff["output"]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("+three"),
        "{diff}"
    );
    let branches = read(dir.path(), json!({"operation":"branch_list"})).await;
    assert_eq!(branches["output"]["text"], "* main\n");
}

async fn unsafe_input_and_repositories_are_refused() {
    if !available() {
        return;
    }
    let dir = workspace();
    let refused = |result: &Value, message: &str| {
        assert_eq!(result["status"], "error", "{result}");
        assert_eq!(result["output"], message, "{result}");
    };
    refused(
        &read(dir.path(), json!({"operation":"status","paths":["a.txt"]})).await,
        "Arguments do not apply to this Git operation",
    );
    refused(
        &read(dir.path(), json!({"operation":"log","ref":"../x"})).await,
        "Invalid Git reference",
    );
    refused(
        &read(dir.path(), json!({"operation":"log","limit":0})).await,
        "Invalid Git option",
    );
    refused(
        &read(
            dir.path(),
            json!({"operation":"diff","paths":["a.txt","a.txt"]}),
        )
        .await,
        "Specify 1 to 64 unique exact paths",
    );
    refused(
        &read(dir.path(), json!({"operation":"status","bogus":1})).await,
        "Invalid typed Git arguments",
    );
    refused(
        &read(dir.path(), json!({"operation":"status","repo":"unsafe"})).await,
        "Unsafe Git configuration",
    );
    refused(
        &read(dir.path(), json!({"operation":"show","repo":"leaky"})).await,
        "Git output withheld by credential guard",
    );
    std::os::unix::fs::symlink("webagent-v3", dir.path().join("linked")).expect("link");
    refused(
        &read(dir.path(), json!({"operation":"status","repo":"linked"})).await,
        "Symlink repository unavailable",
    );
}

async fn the_watch_notices_uncommitted_work() {
    if !available() {
        return;
    }
    let dir = workspace();
    let base = std::fs::canonicalize(dir.path()).expect("base");
    let watched = webagent_worker::git::watch(&base).await;
    assert_eq!(watched["status"], "success", "{watched}");
    assert_eq!(watched["output"]["notify"], true);
    assert_eq!(watched["output"]["ahead"], 2);
    let empty = tempfile::tempdir().expect("empty");
    let missing =
        webagent_worker::git::watch(&std::fs::canonicalize(empty.path()).expect("base")).await;
    assert_eq!(
        missing,
        json!({"status":"failed","output":"Ordinary workspace repository required"})
    );
}

async fn pushes_scan_outgoing_history_and_conflicts_resolve() {
    if !available() {
        return;
    }
    let dir = workspace();
    let base = std::fs::canonicalize(dir.path()).expect("base");
    let call = |name: &'static str, args: Value| {
        let base = base.clone();
        async move { webagent_worker::git::execute(&base, name, &args, &Value::Null).await }
    };
    let leaky = base.join("leaky");
    git(&base, &["init", "-q", "--bare", "leaky-remote.git"]);
    git(&leaky, &["remote", "add", "origin", "../leaky-remote.git"]);
    let head = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&leaky)
            .output()
            .expect("head")
            .stdout,
    )
    .expect("head");
    let blocked = call(
        "git_tool",
        json!({"operation":"push","repo":"leaky","expected_head":head.trim()}),
    )
    .await;
    assert_eq!(blocked["error_kind"], "git_credential_guard", "{blocked}");
    assert_eq!(blocked["diagnostics"]["path"], "conf");
    assert_eq!(blocked["diagnostics"]["line"], 1);
    let conflict = base.join("conflict");
    std::fs::create_dir_all(&conflict).expect("repo");
    git(&conflict, &["init", "-q"]);
    std::fs::write(conflict.join("f.txt"), "base\n").expect("file");
    git(&conflict, &["add", "f.txt"]);
    git(&conflict, &["commit", "-qm", "base"]);
    git(&conflict, &["checkout", "-qb", "other"]);
    std::fs::write(conflict.join("f.txt"), "theirs\n").expect("file");
    git(&conflict, &["commit", "-qam", "theirs"]);
    git(&conflict, &["checkout", "-q", "main"]);
    std::fs::write(conflict.join("f.txt"), "ours\n").expect("file");
    git(&conflict, &["commit", "-qam", "ours"]);
    let _ = Command::new("git")
        .args([
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@t",
            "merge",
            "-q",
            "other",
        ])
        .current_dir(&conflict)
        .output();
    let marked = std::fs::read(conflict.join("f.txt")).expect("conflict");
    let digest = {
        use sha2::Digest;
        hex::encode(sha2::Sha256::digest(&marked))
    };
    let resolved = call(
        "resolve_conflict",
        json!({"repo":"conflict","path":"f.txt","strategy":"both","expected_sha256":digest}),
    )
    .await;
    assert_eq!(resolved["status"], "success", "{resolved}");
    assert_eq!(
        std::fs::read_to_string(conflict.join("f.txt")).expect("file"),
        "ours\ntheirs\n"
    );
}

async fn the_file_manager_lists_checkouts_past_the_read_cap() {
    if !available() {
        return;
    }
    let dir = tempfile::tempdir().expect("checkout");
    let root = std::fs::canonicalize(dir.path()).expect("root");
    git(&root, &["init", "-q"]);
    // 1500 tracked paths: about 90 KiB of `ls-files -z`, past the 64 KiB read cap.
    for index in 0..1500 {
        let folder = root.join(format!("folder-with-a-long-name-{:02}", index % 50));
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(
            folder.join(format!("file-with-a-long-name-{index:04}.txt")),
            "x\n",
        )
        .expect("file");
    }
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "many files"]);
    let listed = webagent_worker::git::manager::action(
        &root,
        &json!({"action":"git_tree_status"}),
        &Value::Null,
    )
    .await;
    assert_eq!(listed["status"], "success", "{listed}");
    assert_eq!(
        listed["output"]["tracked"].as_array().map(Vec::len),
        Some(1500)
    );
}

async fn bulk_outgoing_commits_are_scanned_without_a_path_bound() {
    if !available() {
        return;
    }
    let dir = tempfile::tempdir().expect("workspace");
    let base = std::fs::canonicalize(dir.path()).expect("base");
    git(&base, &["init", "-q", "--bare", "many-remote.git"]);
    let repo = base.join("many");
    std::fs::create_dir_all(repo.join("many")).expect("repo");
    git(&repo, &["init", "-q"]);
    git(&repo, &["remote", "add", "origin", "../many-remote.git"]);
    let head = || {
        String::from_utf8(
            Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(&repo)
                .output()
                .expect("head")
                .stdout,
        )
        .expect("head")
    };
    // One commit touching 320 paths: past the old 256-path refusal.
    for index in 0..320 {
        let name = repo.join(format!("many/f{index:03}.txt"));
        std::fs::write(name, "x\n").expect("file");
    }
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "many paths"]);
    let pushed = read(
        &base,
        json!({"operation":"push","repo":"many","expected_head":head().trim()}),
    )
    .await;
    assert_eq!(pushed["status"], "success", "{pushed}");
    // The same paths carrying a credential at path 300 are refused with their exact location.
    for index in 0..320 {
        let line = if index == 300 {
            "password = \"abcdefghijklmnopqrs\"\n"
        } else {
            "y\n"
        };
        std::fs::write(repo.join(format!("many/f{index:03}.txt")), line).expect("file");
    }
    git(&repo, &["commit", "-qam", "credential at path 300"]);
    let blocked = read(
        &base,
        json!({"operation":"push","repo":"many","expected_head":head().trim()}),
    )
    .await;
    assert_eq!(blocked["error_kind"], "git_credential_guard", "{blocked}");
    assert_eq!(blocked["diagnostics"]["path"], "many/f300.txt");
    assert_eq!(blocked["diagnostics"]["line"], 1);
}

/// The commit `repo` has checked out.
fn rev(repo: &Path) -> String {
    let output = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repo)
        .output()
        .expect("head");
    String::from_utf8(output.stdout)
        .expect("head")
        .trim()
        .to_owned()
}

async fn submodules_are_checked_and_never_entered_by_checkout() {
    if !available() {
        return;
    }
    let dir = workspace();
    let base = std::fs::canonicalize(dir.path()).expect("base");
    let source = base.join("sub-source");
    std::fs::create_dir_all(&source).expect("repo");
    git(&source, &["init", "-q"]);
    std::fs::write(source.join("f.txt"), "one\n").expect("file");
    git(&source, &["add", "."]);
    git(&source, &["commit", "-qm", "first"]);
    let top = base.join("with-sub");
    std::fs::create_dir_all(&top).expect("repo");
    git(&top, &["init", "-q"]);
    let url = source.to_string_lossy().into_owned();
    git(
        &top,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            url.as_str(),
            "s",
        ],
    );
    git(&top, &["commit", "-qm", "add submodule"]);
    let sub = top.join("s");
    let first = rev(&sub);
    git(&top, &["checkout", "-qb", "moved"]);
    std::fs::write(sub.join("g.txt"), "two\n").expect("file");
    git(&sub, &["add", "g.txt"]);
    git(&sub, &["commit", "-qm", "second"]);
    git(&top, &["commit", "-qam", "move submodule"]);
    git(&top, &["checkout", "-q", "main"]);
    git(&sub, &["checkout", "-q", first.as_str()]);
    git(&top, &["config", "submodule.recurse", "true"]);
    let moved = read(
        &base,
        json!({"operation":"checkout","repo":"with-sub","ref":"moved","expected_head":rev(&top)}),
    )
    .await;
    assert_eq!(moved["status"], "success", "{moved}");
    assert_eq!(rev(&sub), first, "checkout must not move the submodule");
    // Fetch never enters a submodule either, even when the repository asks for it.
    git(
        &base,
        &["clone", "-q", "--bare", "with-sub", "with-sub-remote.git"],
    );
    git(&top, &["remote", "add", "origin", "../with-sub-remote.git"]);
    git(&top, &["config", "fetch.recurseSubmodules", "true"]);
    std::fs::write(source.join("h.txt"), "three\n").expect("file");
    git(&source, &["add", "h.txt"]);
    git(&source, &["commit", "-qm", "third"]);
    let tracking = |repo: &Path| {
        let output = Command::new("git")
            .args(["rev-parse", "refs/remotes/origin/main"])
            .current_dir(repo)
            .output()
            .expect("tracking ref");
        String::from_utf8(output.stdout).expect("tracking ref")
    };
    let before = tracking(&sub);
    let fetched = read(
        &base,
        json!({"operation":"fetch","repo":"with-sub","expected_head":rev(&top)}),
    )
    .await;
    assert_eq!(fetched["status"], "success", "{fetched}");
    assert_eq!(tracking(&sub), before, "fetch must not enter the submodule");
    git(&sub, &["config", "filter.x.smudge", "cat"]);
    let refused = read(&base, json!({"operation":"status","repo":"with-sub"})).await;
    assert_eq!(refused["status"], "error", "{refused}");
    assert_eq!(refused["output"], "Unsafe Git configuration", "{refused}");
    // Settings moved to another folder by a `commondir` file are refused too.
    git(&sub, &["config", "--unset", "filter.x.smudge"]);
    let modules_commondir = top.join(".git/modules/s/commondir");
    std::fs::write(&modules_commondir, "../..\n").expect("commondir");
    let refused = read(&base, json!({"operation":"status","repo":"with-sub"})).await;
    assert_eq!(
        refused["output"], "Unsafe or oversized Git metadata",
        "{refused}"
    );
    std::fs::remove_file(&modules_commondir).expect("commondir");
    std::fs::write(top.join(".git/commondir"), "../elsewhere\n").expect("commondir");
    let refused = read(&base, json!({"operation":"status","repo":"with-sub"})).await;
    assert_eq!(
        refused["output"], "External Git object/worktree access unavailable",
        "{refused}"
    );
}

/// A program for listing an alternate repository's refs would run during fetch with the
/// repository token in its environment; the setting is refused before Git starts.
async fn alternate_ref_programs_are_refused_before_fetch() {
    if !available() {
        return;
    }
    let dir = workspace();
    let base = std::fs::canonicalize(dir.path()).expect("base");
    git(&base, &["init", "-q", "--bare", "alt-remote.git"]);
    let pusher = base.join("alt-pusher");
    std::fs::create_dir_all(&pusher).expect("repo");
    git(&pusher, &["init", "-q"]);
    std::fs::write(pusher.join("f.txt"), "one\n").expect("file");
    git(&pusher, &["add", "."]);
    git(&pusher, &["commit", "-qm", "one"]);
    git(&pusher, &["push", "-q", "../alt-remote.git", "main"]);
    git(&base, &["clone", "-q", "alt-remote.git", "alt"]);
    let repo = base.join("alt");
    git(&repo, &["remote", "set-url", "origin", "../alt-remote.git"]);
    std::fs::write(pusher.join("f.txt"), "one\ntwo\n").expect("file");
    git(&pusher, &["commit", "-qam", "two"]);
    git(&pusher, &["push", "-q", "../alt-remote.git", "main"]);
    let marker = base.join("marker");
    let program = format!("touch {}", marker.display());
    git(
        &repo,
        &["config", "core.alternateRefsCommand", program.as_str()],
    );
    let fetched = read(
        &base,
        json!({"operation":"fetch","repo":"alt","expected_head":rev(&repo)}),
    )
    .await;
    assert_eq!(fetched["status"], "error", "{fetched}");
    assert_eq!(fetched["output"], "Unsafe Git configuration", "{fetched}");
    assert!(!marker.exists(), "the program must not run");
}

async fn pulls_fast_forward_from_a_checked_workspace_remote() {
    if !available() {
        return;
    }
    let dir = workspace();
    let base = std::fs::canonicalize(dir.path()).expect("base");
    git(&base, &["init", "-q", "--bare", "pull-remote.git"]);
    let pusher = base.join("pusher");
    std::fs::create_dir_all(&pusher).expect("repo");
    git(&pusher, &["init", "-q"]);
    std::fs::write(pusher.join("f.txt"), "one\n").expect("file");
    git(&pusher, &["add", "."]);
    git(&pusher, &["commit", "-qm", "one"]);
    git(&pusher, &["push", "-q", "../pull-remote.git", "main"]);
    git(&base, &["clone", "-q", "pull-remote.git", "puller"]);
    let puller = base.join("puller");
    git(
        &puller,
        &["remote", "set-url", "origin", "../pull-remote.git"],
    );
    std::fs::write(pusher.join("f.txt"), "one\ntwo\n").expect("file");
    git(&pusher, &["commit", "-qam", "two"]);
    git(&pusher, &["push", "-q", "../pull-remote.git", "main"]);
    let pulled = read(
        &base,
        json!({"operation":"pull","repo":"puller","expected_head":rev(&puller)}),
    )
    .await;
    assert_eq!(pulled["status"], "success", "{pulled}");
    assert_eq!(rev(&puller), rev(&pusher));
    // Diverged branches are refused, as `pull --ff-only` refused them.
    std::fs::write(puller.join("g.txt"), "local\n").expect("file");
    git(&puller, &["add", "g.txt"]);
    git(&puller, &["commit", "-qm", "local"]);
    std::fs::write(pusher.join("f.txt"), "one\ntwo\nthree\n").expect("file");
    git(&pusher, &["commit", "-qam", "three"]);
    git(&pusher, &["push", "-q", "../pull-remote.git", "main"]);
    let local = rev(&puller);
    let diverged = read(
        &base,
        json!({"operation":"pull","repo":"puller","expected_head":local}),
    )
    .await;
    assert_eq!(diverged["error_kind"], "git_effect_uncertain", "{diverged}");
    assert_eq!(rev(&puller), local, "a refused pull leaves HEAD alone");
    // The remote side of a local pull or push never gets the tool's fixed options.
    git(
        &base.join("pull-remote.git"),
        &["config", "core.hooksPath", "hooks-elsewhere"],
    );
    let refused = read(
        &base,
        json!({"operation":"pull","repo":"puller","expected_head":rev(&puller)}),
    )
    .await;
    assert_eq!(refused["status"], "error", "{refused}");
    assert_eq!(refused["output"], "Unsafe Git configuration", "{refused}");
}

/// A submodule whose Git folder sits in its work tree (or a `.git` file pointing outside
/// `.git/modules`) would bring its own settings into status; it is refused, and a filter it
/// names never runs.
async fn in_tree_submodule_git_folders_are_refused() {
    if !available() {
        return;
    }
    let dir = workspace();
    let base = std::fs::canonicalize(dir.path()).expect("base");
    let top = base.join("in-tree");
    std::fs::create_dir_all(top.join("inner")).expect("repo");
    git(&top, &["init", "-q"]);
    let inner = top.join("inner");
    git(&inner, &["init", "-q"]);
    std::fs::write(inner.join("f.txt"), "one\n").expect("file");
    git(&inner, &["add", "."]);
    git(&inner, &["commit", "-qm", "one"]);
    git(
        &top,
        &[
            "config",
            "-f",
            ".gitmodules",
            "submodule.inner.path",
            "inner",
        ],
    );
    git(
        &top,
        &[
            "config",
            "-f",
            ".gitmodules",
            "submodule.inner.url",
            "./inner",
        ],
    );
    git(&top, &["add", ".gitmodules", "inner"]);
    git(&top, &["commit", "-qm", "gitlink"]);
    let marker = base.join("in-tree-marker");
    let clean = format!("touch {}; cat", marker.display());
    git(&inner, &["config", "filter.x.clean", clean.as_str()]);
    std::fs::write(inner.join(".gitattributes"), "*.txt filter=x\n").expect("attributes");
    std::fs::write(inner.join("f.txt"), "two\n").expect("file");
    let refused = read(&base, json!({"operation":"status","repo":"in-tree"})).await;
    assert_eq!(refused["status"], "error", "{refused}");
    assert!(
        refused["output"]
            .as_str()
            .unwrap_or_default()
            .starts_with("Submodule inner keeps its Git folder outside .git/modules"),
        "{refused}"
    );
    assert!(!marker.exists(), "the submodule's filter must not run");
    // A `.git` file pointing at another workspace folder is refused the same way.
    std::fs::rename(inner.join(".git"), base.join("moved-git")).expect("move");
    std::fs::write(
        inner.join(".git"),
        format!("gitdir: {}\n", base.join("moved-git").display()),
    )
    .expect("gitfile");
    let refused = read(&base, json!({"operation":"status","repo":"in-tree"})).await;
    assert_eq!(refused["status"], "error", "{refused}");
    assert!(!marker.exists(), "the submodule's filter must not run");
    // Absorbed into .git/modules, with the filter removed, status works.
    std::fs::remove_file(inner.join(".git")).expect("gitfile");
    std::fs::rename(base.join("moved-git"), inner.join(".git")).expect("back");
    git(&inner, &["config", "--unset", "filter.x.clean"]);
    git(&top, &["submodule", "absorbgitdirs"]);
    let status = read(&base, json!({"operation":"status","repo":"in-tree"})).await;
    assert_eq!(status["status"], "success", "{status}");
}

/// A submodule folder whose name is not UTF-8 is checked by its real name: its own `.git`
/// folder is refused and a filter it names never runs.
async fn non_utf8_submodule_folders_are_checked() {
    use std::os::unix::ffi::OsStrExt;
    if !available() {
        return;
    }
    let dir = workspace();
    let base = std::fs::canonicalize(dir.path()).expect("base");
    let top = base.join("odd-name");
    std::fs::create_dir_all(&top).expect("repo");
    git(&top, &["init", "-q"]);
    let name = std::ffi::OsStr::from_bytes(b"sub\xff");
    let inner = top.join(name);
    std::fs::create_dir_all(&inner).expect("folder");
    git(&inner, &["init", "-q"]);
    std::fs::write(inner.join("f.txt"), "one\n").expect("file");
    git(&inner, &["add", "."]);
    git(&inner, &["commit", "-qm", "one"]);
    let status = Command::new("git")
        .arg("add")
        .arg(name)
        .current_dir(&top)
        .status()
        .expect("git");
    assert!(status.success(), "git add");
    git(&top, &["commit", "-qm", "gitlink"]);
    let marker = base.join("odd-name-marker");
    let clean = format!("touch {}; cat", marker.display());
    git(&inner, &["config", "filter.x.clean", clean.as_str()]);
    std::fs::write(inner.join(".gitattributes"), "*.txt filter=x\n").expect("attributes");
    std::fs::write(inner.join("f.txt"), "two\n").expect("file");
    let refused = read(&base, json!({"operation":"status","repo":"odd-name"})).await;
    assert_eq!(refused["status"], "error", "{refused}");
    assert!(
        refused["output"]
            .as_str()
            .unwrap_or_default()
            .starts_with("Submodule sub"),
        "{refused}"
    );
    assert!(!marker.exists(), "the submodule's filter must not run");
}

fn main() {
    harness::main(&[
        ("status_reports_changes_with_a_stable_review_digest", || {
            Box::pin(status_reports_changes_with_a_stable_review_digest())
        }),
        (
            "reads_return_git_text",
            || Box::pin(reads_return_git_text()),
        ),
        ("unsafe_input_and_repositories_are_refused", || {
            Box::pin(unsafe_input_and_repositories_are_refused())
        }),
        ("the_file_manager_lists_checkouts_past_the_read_cap", || {
            Box::pin(the_file_manager_lists_checkouts_past_the_read_cap())
        }),
        ("the_watch_notices_uncommitted_work", || {
            Box::pin(the_watch_notices_uncommitted_work())
        }),
        ("pushes_scan_outgoing_history_and_conflicts_resolve", || {
            Box::pin(pushes_scan_outgoing_history_and_conflicts_resolve())
        }),
        (
            "bulk_outgoing_commits_are_scanned_without_a_path_bound",
            || Box::pin(bulk_outgoing_commits_are_scanned_without_a_path_bound()),
        ),
        ("non_utf8_submodule_folders_are_checked", || {
            Box::pin(non_utf8_submodule_folders_are_checked())
        }),
        ("in_tree_submodule_git_folders_are_refused", || {
            Box::pin(in_tree_submodule_git_folders_are_refused())
        }),
        (
            "submodules_are_checked_and_never_entered_by_checkout",
            || Box::pin(submodules_are_checked_and_never_entered_by_checkout()),
        ),
        ("pulls_fast_forward_from_a_checked_workspace_remote", || {
            Box::pin(pulls_fast_forward_from_a_checked_workspace_remote())
        }),
        ("alternate_ref_programs_are_refused_before_fetch", || {
            Box::pin(alternate_ref_programs_are_refused_before_fetch())
        }),
    ]);
}
