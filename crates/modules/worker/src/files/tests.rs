use super::*;

const SESSION: &str = "2244991a-c2e3-415b-ae5c-054570c91d32";

struct Fixture {
    _dir: tempfile::TempDir,
    roots: Roots,
    workspace: PathBuf,
}

/// A worker layout without a live checkout, so relative paths resolve in the workspace.
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("temporary directory");
    let control = dir.path().join("control");
    std::fs::create_dir_all(&control).expect("control");
    std::fs::write(control.join("dispatch.lock"), "").expect("lock");
    std::fs::write(control.join("shutoff"), "0").expect("shutoff");
    let workspaces = dir.path().join("workspaces");
    std::fs::create_dir_all(&workspaces).expect("workspaces");
    let roots = Roots {
        workspaces: workspaces.clone(),
        live_checkout: dir.path().join("absent-checkout"),
        control,
        context_config: dir.path().join("absent-context.json"),
        port_claims: dir.path().join("port-claims"),
        command_limits: dir.path().join("absent-limits.json"),
    };
    Fixture {
        workspace: std::fs::canonicalize(&workspaces)
            .expect("workspaces")
            .join(SESSION),
        _dir: dir,
        roots,
    }
}

impl Fixture {
    /// A call the app granted live-checkout access, as for a Codebase Admin tool.
    fn call(&self, name: &str, arguments: Value) -> Value {
        call(
            &self.roots,
            &json!({"version":2,"id":"t","name":name,"workspace":SESSION,"arguments":arguments,
                "trusted":{"checkout":true}}),
        )
    }

    /// A call without the grant: no Codebase Admin ability owns it.
    fn call_ungranted(&self, name: &str, arguments: Value) -> Value {
        call(
            &self.roots,
            &json!({"version":2,"id":"t","name":name,"workspace":SESSION,"arguments":arguments}),
        )
    }

    fn path(&self, relative: &str) -> String {
        self.workspace.join(relative).to_string_lossy().into_owned()
    }
}

#[test]
fn write_read_list_edit_and_search_a_workspace_file() {
    let fixture = fixture();
    let path = fixture.path("notes/a.txt");
    let written = fixture.call("file_write", json!({"path":path,"content":"one\ntwo\n"}));
    assert_eq!(written["status"], "success", "{written}");
    assert_eq!(written["output"], "written");
    assert_eq!(written["implementation_version"], IMPLEMENTATION_VERSION);

    let read = fixture.call("file_read", json!({"path":path}));
    assert_eq!(read["output"], "one\ntwo\n");
    assert_eq!(read["total_lines"], 2);
    assert_eq!(read["next_offset"], Value::Null);

    let listed = fixture.call("file_list", json!({"path":fixture.path("notes")}));
    assert_eq!(listed["output"], "a.txt");
    assert_eq!(listed["has_more"], false);

    let edited = fixture.call(
        "file_edit",
        json!({"path":path,"old_text":"two","new_text":"three"}),
    );
    assert_eq!(edited["status"], "success", "{edited}");
    assert_eq!(
        edited["previous_sha256"],
        hex::encode(Sha256::digest(b"one\ntwo\n"))
    );
    assert_eq!(
        std::fs::read_to_string(&path).expect("file"),
        "one\nthree\n"
    );

    let found = fixture.call(
        "file_search",
        json!({"path":fixture.path("notes"),"query":"three"}),
    );
    assert_eq!(found["status"], "success", "{found}");
    assert!(found["output"]
        .as_str()
        .expect("text")
        .ends_with("a.txt (1 match)\n  2:three"));
}

#[test]
fn a_new_file_gets_the_workspace_mode_and_an_existing_one_keeps_its_mode() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = fixture();
    let path = fixture.path("mode.txt");
    fixture.call("file_write", json!({"path":path,"content":"a"}));
    let mode = std::fs::metadata(&path).expect("file").permissions().mode() & 0o777;
    assert_eq!(mode, 0o660);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).expect("chmod");
    fixture.call("file_write", json!({"path":path,"content":"b"}));
    let mode = std::fs::metadata(&path).expect("file").permissions().mode() & 0o777;
    assert_eq!(mode, 0o640);
}

#[test]
fn reads_page_by_lines_and_report_the_next_offset() {
    let fixture = fixture();
    let path = fixture.path("lines.txt");
    fixture.call("file_write", json!({"path":path,"content":"1\n2\n3\n"}));
    let page = fixture.call("file_read", json!({"path":path,"offset":2,"limit":1}));
    assert_eq!(page["output"], "2\n");
    assert_eq!(page["next_offset"], 3);
    assert_eq!(page["truncated"], true);
    let bad = fixture.call("file_read", json!({"path":path,"offset":0}));
    assert_eq!(bad["output"], "offset must be a positive line number");
    let bad = fixture.call("file_read", json!({"path":path,"limit":true}));
    assert_eq!(bad["output"], "limit must be a positive number of lines");
}

#[test]
fn a_focus_read_hands_the_whole_text_and_blocks_to_scout() {
    let fixture = fixture();
    let path = fixture.path("lib.rs");
    let content = "fn a() {\n    1\n}\nfn b() {\n    2\n}\n";
    fixture.call("file_write", json!({"path":path,"content":content}));
    let page = fixture.call("file_read", json!({"path":path,"limit":1,"focus":"b"}));
    assert_eq!(page["output"], "fn a() {\n");
    assert_eq!(page["scout_source"]["text"], content);
    assert_eq!(page["scout_source"]["blocks"][1]["start"], 4);
    assert_eq!(page["scout_source"]["blocks"][1]["end"], 6);
    let plain = fixture.call("file_read", json!({"path":path}));
    assert!(plain.get("scout_source").is_none());
}

#[test]
fn edits_replace_several_blocks_at_once_or_none() {
    let fixture = fixture();
    let path = fixture.path("multi.txt");
    fixture.call(
        "file_write",
        json!({"path":path,"content":"alpha\nbeta\ngamma\n"}),
    );
    let edited = fixture.call(
        "file_edit",
        json!({"path":path,"edits":[{"old_text":"gamma","new_text":"third"},
            {"old_text":"alpha","new_text":"first"}],"old_text":null,"new_text":null}),
    );
    assert_eq!(edited["status"], "success", "{edited}");
    assert_eq!(
        std::fs::read_to_string(&path).expect("file"),
        "first\nbeta\nthird\n"
    );
    for (edits, output) in [
        (
            json!([{"old_text":"first","new_text":"x"},{"old_text":"missing","new_text":"y"}]),
            "edits[2].old_text must match exactly once but matched 0 times; no edit was applied. \
             Reread the file and copy old_text exactly, including whitespace. Or replace by \
             line number instead: start_line and end_line with new_text, plus expected_sha256 \
             from your file_read. Not sure where the code is now: call file_edit with only path \
             and locate (a sentence naming the code) for its current lines and sha256.",
        ),
        (
            json!([{"old_text":"first\nbeta","new_text":"x"},{"old_text":"beta","new_text":"y"}]),
            "edits[1].old_text and edits[2].old_text overlap; merge them into one edit",
        ),
        (json!([]), "edits must list 1 to 20 edits"),
        (
            json!([{"old_text":"first","new_text":"x","path":"other"}]),
            "each edit takes old_text and new_text, or start_line, end_line and new_text",
        ),
    ] {
        let refused = fixture.call("file_edit", json!({"path":path,"edits":edits}));
        assert_eq!(refused["output"], output, "{refused}");
    }
    let both = fixture.call(
        "file_edit",
        json!({"path":path,"old_text":"first","new_text":"x",
            "edits":[{"old_text":"beta","new_text":"y"}]}),
    );
    assert_eq!(
        both["output"],
        "file_edit takes edits or old_text/new_text (or start_line/end_line), not both"
    );
    assert_eq!(
        std::fs::read_to_string(&path).expect("file"),
        "first\nbeta\nthird\n"
    );
}

#[test]
fn an_edit_must_match_exactly_once_and_respects_the_expected_hash() {
    let fixture = fixture();
    let path = fixture.path("twice.txt");
    fixture.call("file_write", json!({"path":path,"content":"x x"}));
    let twice = fixture.call(
        "file_edit",
        json!({"path":path,"old_text":"x","new_text":"y"}),
    );
    assert_eq!(
        twice["output"],
        "old_text must match exactly once but matched 2 times; no edit was applied. \
         Add surrounding lines to old_text until it matches only once"
    );
    assert_eq!(twice["error_kind"], "ambiguous_match");
    let stale = fixture.call(
        "file_edit",
        json!({"path":path,"old_text":"x x","new_text":"y","expected_sha256":"0".repeat(64)}),
    );
    let digest = hex::encode(Sha256::digest(b"x x"));
    assert_eq!(
        stale["output"],
        format!(
            "file changed since inspection; no edit was applied. Its current sha256 is {digest}: \
             reread the file, make old_text match the current text, then retry with that \
             expected_sha256"
        )
    );
    assert_eq!(stale["error_kind"], "changed_since_read");
    let current = fixture.call(
        "file_edit",
        json!({"path":path,"old_text":"x x","new_text":"y","expected_sha256":digest}),
    );
    assert_eq!(current["status"], "success", "{current}");
}

#[test]
fn a_missing_search_path_names_itself_and_the_nearest_folder() {
    let mut fixture = fixture();
    let checkout = fixture._dir.path().join("checkout");
    fixture.roots.live_checkout = checkout.clone();
    std::fs::create_dir_all(checkout.join("src/inner")).expect("source");
    std::fs::create_dir_all(checkout.join("data")).expect("runtime state");
    std::fs::write(checkout.join("src/lib.rs"), "needle").expect("source file");
    let search = |path: &str| fixture.call("file_search", json!({"path":path,"query":"needle"}));
    for path in ["src/gone/api.rs", "src/api.rs"] {
        let missing = search(path);
        assert_eq!(missing["error_kind"], "not_found", "{missing}");
        assert_eq!(
            missing["output"],
            format!(
                "[Errno 2] No such file or directory: '{path}'. Nearest existing folder 'src' \
                 contains: inner/, lib.rs"
            )
        );
    }
    // Through a file, and from the checkout root, whose runtime folders stay unlisted.
    assert_eq!(
        search("src/lib.rs/api.rs")["output"],
        "[Errno 20] Not a directory: 'src/lib.rs/api.rs'. Nearest existing folder 'src' \
         contains: inner/, lib.rs"
    );
    assert_eq!(
        search("gone")["output"],
        "[Errno 2] No such file or directory: 'gone'. Nearest existing folder '.' contains: src/"
    );
    assert_eq!(search("src")["status"], "success");
    // An unreadable path stays a refusal that lists nothing.
    let denied = search("data/gone");
    assert_eq!(denied["error_kind"], "denied_path", "{denied}");
}

#[test]
fn a_rejection_names_its_kind() {
    let fixture = fixture();
    let mode = fixture.call(
        "file_write",
        json!({"path":fixture.path("a.txt"),"content":"x","mode":"create"}),
    );
    assert_eq!(mode["status"], "failed");
    assert_eq!(mode["error_kind"], "invalid_arguments");
    assert!(
        mode["output"]
            .as_str()
            .is_some_and(|text| text.contains("omit it to create")),
        "{mode}"
    );
    let missing = fixture.call("file_read", json!({"path":fixture.path("absent.txt")}));
    assert_eq!(missing["error_kind"], "not_found");
    let outside = fixture.call("file_read", json!({"path":"/etc/passwd"}));
    assert_eq!(outside["error_kind"], "denied_path");
}

#[test]
fn symlinks_are_not_followed_after_resolution_and_specials_are_refused() {
    let fixture = fixture();
    std::fs::create_dir_all(&fixture.workspace).expect("workspace");
    let real = fixture.path("real.txt");
    std::fs::write(&real, "secret").expect("file");
    // A resolved symlink is read through its target, as Path.resolve() does.
    std::os::unix::fs::symlink(&real, fixture.path("link.txt")).expect("link");
    let read = fixture.call("file_read", json!({"path":fixture.path("link.txt")}));
    assert_eq!(read["output"], "secret");
    let folder = fixture.call(
        "file_read",
        json!({"path":fixture.workspace.to_string_lossy()}),
    );
    assert_eq!(folder["status"], "failed");
}

#[test]
fn shutoff_stops_every_call() {
    let fixture = fixture();
    std::fs::write(fixture.roots.control.join("shutoff"), "1").expect("shutoff");
    let result = fixture.call("file_list", json!({"path":"."}));
    assert_eq!(result["output"], "execution disabled");
    // Its own kind: not the agent's mistake (Auto-plus never counts it).
    assert_eq!(result["error_kind"], "execution_disabled");
    assert!(result.get("implementation_version").is_none());
}

#[test]
fn workspace_identifiers_must_be_canonical_uuids() {
    let fixture = fixture();
    let upper = call(
        &fixture.roots,
        &json!({"name":"file_list","workspace":SESSION.to_uppercase(),"arguments":{}}),
    );
    assert_eq!(upper["output"], "invalid workspace identifier");
    assert_eq!(upper["error_kind"], "workspace_missing");
    let junk = call(
        &fixture.roots,
        &json!({"name":"file_list","workspace":"../etc","arguments":{}}),
    );
    assert_eq!(junk["output"], "badly formed hexadecimal UUID string");
    assert_eq!(junk["error_kind"], "workspace_missing");
}

#[test]
fn relative_writes_and_task_scopes_belong_to_the_broker() {
    let fixture = fixture();
    let relative = fixture.call("file_write", json!({"path":"src/a.rs","content":"x"}));
    assert_eq!(
        relative["output"],
        "Only file effects execute in the plugin process"
    );
    let private = fixture.call("file_write", json!({"path":"data/a","content":"x"}));
    assert_eq!(
        private["output"],
        "Source path excluded; use the owning runtime/workspace API"
    );
    let task = fixture.call("file_read", json!({"path":"a","task_id":"t"}));
    assert_eq!(
        task["output"],
        "Only file effects execute in the plugin process"
    );
    let denied = fixture.call(
        "file_read",
        json!({"path":fixture.path("a"),"request_id":"r"}),
    );
    assert_eq!(
        denied["output"],
        "Task write arguments require task_id; live fallback denied"
    );
}

/// Stream D2: checkout_edit never writes the checkout; it returns the broker request with the
/// digest of the bytes it read, so the broker writes only over those bytes.
#[test]
fn checkout_edits_are_prepared_for_the_broker_never_written() {
    let mut fixture = fixture();
    let checkout = fixture._dir.path().join("checkout");
    fixture.roots.live_checkout = checkout.clone();
    std::fs::create_dir_all(checkout.join("src")).expect("checkout");
    std::fs::write(checkout.join("src/a.rs"), "alpha beta").expect("source");
    let digest = hex::encode(Sha256::digest(b"alpha beta"));
    let edit = fixture.call(
        "checkout_edit",
        json!({"path":"src/a.rs","old_text":"beta","new_text":"gamma"}),
    );
    assert_eq!(edit["status"], "prepared", "{edit}");
    assert_eq!(
        edit["write"],
        json!({"action":"write","path":"src/a.rs","content":"alpha gamma","encoding":"utf-8",
            "expected_sha256":digest})
    );
    let write = fixture.call(
        "checkout_edit",
        json!({"path":"src/a.rs","content":"whole","expected_sha256":digest}),
    );
    assert_eq!(write["write"]["content"], "whole", "{write}");
    assert_eq!(write["write"]["expected_sha256"], digest.as_str());
    let stale = fixture.call(
        "checkout_edit",
        json!({"path":"src/a.rs","content":"x","expected_sha256":"0".repeat(64)}),
    );
    assert_eq!(stale["error_kind"], "changed_since_read", "{stale}");
    // A new file, also in folders that do not exist yet: expected is empty.
    let new = fixture.call(
        "checkout_edit",
        json!({"path":"src/new/deeper/b.rs","content":"b"}),
    );
    assert_eq!(new["write"]["expected_sha256"], "", "{new}");
    assert_eq!(new["write"]["path"], "src/new/deeper/b.rs");
    // Nothing was written by the worker.
    assert_eq!(
        std::fs::read_to_string(checkout.join("src/a.rs")).expect("source"),
        "alpha beta"
    );
    assert!(!checkout.join("src/new").exists());
}

#[test]
fn checkout_edits_refuse_runtime_state_and_ambiguous_requests() {
    let fixture = fixture();
    let state = fixture.call("checkout_edit", json!({"path":"data/x","content":"x"}));
    assert_eq!(
        state["output"],
        "Path must be checkout-relative and outside runtime state: use build-service/host.py, not /code/build-service/host.py (the same file)"
    );
    let absolute = fixture.call(
        "checkout_edit",
        json!({"path":"/code/build-service/host.py","content":"x"}),
    );
    assert_eq!(absolute["error_kind"], "denied_path");
    assert!(absolute["output"]
        .as_str()
        .unwrap_or("")
        .contains("checkout-relative"));
    let both = fixture.call(
        "checkout_edit",
        json!({"path":"src/x.rs","content":"x","old_text":"a"}),
    );
    assert_eq!(
        both["output"],
        "Pass content to write a file, or old_text and new_text (or edits) to edit one"
    );
}

#[test]
fn search_honours_globs_comments_and_regex_options() {
    let fixture = fixture();
    let folder = fixture.path("code");
    fixture.call(
        "file_write",
        json!({"path":fixture.path("code/a.rs"),"content":"// note here\nlet note = 1;\n"}),
    );
    fixture.call(
        "file_write",
        json!({"path":fixture.path("code/b.py"),"content":"note = 2\n"}),
    );
    let globbed = fixture.call(
        "file_search",
        json!({"path":folder,"query":"note","file_glob":"*.py"}),
    );
    assert!(globbed["output"]
        .as_str()
        .expect("text")
        .ends_with("b.py (1 match)\n  1:note = 2"));
    let comments = fixture.call(
        "file_search",
        json!({"path":folder,"query":"note","comments_only":true}),
    );
    let comments = comments["output"].as_str().expect("text");
    assert!(
        comments.ends_with("a.rs (1 match)\n  1:// note here"),
        "{comments}"
    );
    assert_eq!(comments.lines().count(), 2);
    let empty = fixture.call("file_search", json!({"path":folder,"query":""}));
    assert_eq!(empty["output"], "query must not be empty: pass the text to find as query (file_list with pattern finds files by name)");
    // A brace glob is expanded, and the result names the correction.
    let braces = fixture.call(
        "file_search",
        json!({"path":folder,"query":"note","file_glob":"*.{rs,py}"}),
    );
    let text = braces["output"].as_str().expect("text");
    assert!(
        text.contains("a.rs (2 matches)") && text.contains("b.py (1 match)"),
        "{braces}"
    );
    assert_eq!(braces["corrections"], json!(["glob braces expanded"]));
    // file_list with a pattern lists matching paths recursively.
    let names = fixture.call("file_list", json!({"path":folder,"pattern":"*.py"}));
    let names = names["output"].as_str().expect("text");
    assert!(
        names.ends_with("b.py") && !names.contains("a.rs"),
        "{names}"
    );
    // Several names fit one pattern, past the 200 characters a search filter may hold.
    let many = |count: usize| {
        let rest: Vec<String> = (0..count).map(|n| format!("missing{n}.txt")).collect();
        json!({"path":folder,"pattern":format!("{{a.rs,b.py,{}}}", rest.join(","))})
    };
    let names = fixture.call("file_list", many(30));
    let names = names["output"].as_str().expect("text");
    assert!(names.contains("a.rs") && names.contains("b.py"), "{names}");
    let refused = |args: Value| fixture.call("file_list", args)["output"].to_string();
    assert!(refused(many(63)).contains("more than 64 patterns"));
    let long = json!({"path":folder,"pattern":"x".repeat(1001)});
    assert!(refused(long).contains("up to 1000 characters"));
}

#[test]
fn path_globs_match_nested_and_direct_files_relative_to_the_search_path() {
    let fixture = fixture();
    let folder = fixture.path("tree");
    for file in ["tree/src/lib.rs", "tree/src/deep/mod.rs", "tree/other/x.rs"] {
        fixture.call(
            "file_write",
            json!({"path":fixture.path(file),"content":"fn needle() {}\n"}),
        );
    }
    let found = fixture.call(
        "file_search",
        json!({"path":folder,"query":"needle","file_glob":"src/**/*.rs"}),
    );
    let found = found["output"].as_str().expect("text");
    assert!(
        found.contains("src/lib.rs (1 match)") && found.contains("src/deep/mod.rs (1 match)"),
        "{found}"
    );
    assert!(!found.contains("other/x.rs"), "{found}");
}

#[test]
fn regex_escapes_of_plain_punctuation_are_dropped() {
    assert_eq!(plain_escapes(r#"\"key\": \d+"#), r#""key": \d+"#);
    assert_eq!(plain_escapes(r"a\/b\.c\\"), r"a/b\.c\\");
    if std::process::Command::new("rg")
        .arg("--version")
        .output()
        .is_err()
    {
        use std::io::Write as _;
        // Straight to stderr: libtest hides what a passed test prints.
        let _ = writeln!(std::io::stderr(), "skipped: rg is absent");
        return;
    }
    let fixture = fixture();
    std::fs::create_dir_all(&fixture.workspace).expect("workspace");
    std::fs::write(fixture.workspace.join("a.json"), "{\"key\": 1}\n").expect("file");
    let found = fixture.call(
        "file_search",
        json!({"path":fixture.workspace.to_string_lossy(),"query":r#"\"key\": \d"#,"regex":true}),
    );
    assert!(
        found["output"].as_str().expect("text").contains("  1:"),
        "{found}"
    );
}

#[test]
fn a_zero_match_names_the_first_differing_line() {
    let fixture = fixture();
    let path = fixture.path("near.txt");
    fixture.call(
        "file_write",
        json!({"path":path,"content":"alpha line one\nbeta line two\n"}),
    );
    let refused = fixture.call(
        "file_edit",
        json!({"path":path,"old_text":"alpha line one\nbeta line 2","new_text":"x"}),
    );
    let text = refused["output"].as_str().expect("text");
    assert!(
        text.contains(
            "Your old_text line 2 differs from file line 2: the file has \"beta line two\""
        ),
        "{text}"
    );
}

#[test]
fn globs_follow_fnmatch() {
    assert!(glob_matches("a/b.rs", "*.rs"));
    assert!(glob_matches("b.rs", "?.rs"));
    assert!(glob_matches("b.rs", "[a-c].rs"));
    assert!(!glob_matches("d.rs", "[a-c].rs"));
    assert!(glob_matches("d.rs", "[!a-c].rs"));
    assert!(glob_matches("[x", "[x"));
    assert!(!glob_matches("b.rs", "*.py"));
}

#[test]
fn lines_split_like_python() {
    assert_eq!(split_lines("a\r\nb\rc\n"), ["a", "b", "c"]);
    assert_eq!(split_lines("a\u{2028}b"), ["a", "b"]);
    assert!(split_lines("").is_empty());
}

#[test]
fn resolution_keeps_missing_tails_and_applies_parent_steps() {
    assert_eq!(
        resolve(Path::new("/no-such-root/a/../b")),
        PathBuf::from("/no-such-root/b")
    );
    assert_eq!(resolve(Path::new("/")), PathBuf::from("/"));
}

#[test]
fn decision_candidates_page_glob_and_excerpt() {
    let fixture = fixture();
    for (path, content) in [
        ("d/a.md", "alpha"),
        ("d/b.txt", "beta"),
        ("d/sub/c.md", "gamma"),
    ] {
        fixture.call(
            "file_write",
            json!({"path":fixture.path(path),"content":content}),
        );
    }
    let folder = fixture.path("d");
    let all = fixture.call("decision_candidates", json!({"path":folder}));
    assert_eq!(all["status"], "success", "{all}");
    assert_eq!(
        all["output"],
        json!([{"name":"a.md","kind":"file"},{"name":"b.txt","kind":"file"},
            {"name":"sub","kind":"directory"}])
    );
    assert_eq!(all["next_offset"], Value::Null);
    assert!(all.get("implementation_version").is_none());
    let deep = fixture.call(
        "decision_candidates",
        json!({"path":folder,"file_glob":"*.md","recursive":true,"include_content":true}),
    );
    assert_eq!(
        deep["output"],
        json!([{"name":"a.md","kind":"file","snippet":"alpha","content_truncated":false},
            {"name":"sub/c.md","kind":"file","snippet":"gamma","content_truncated":false}])
    );
    let refused = fixture.call(
        "decision_candidates",
        json!({"path":folder,"recursive":true}),
    );
    assert_eq!(
        refused["output"],
        "recursive and include_content require file_glob"
    );
    let refused = fixture.call(
        "decision_candidates",
        json!({"path":folder,"file_glob":"a/b"}),
    );
    assert_eq!(
        refused["output"],
        "file_glob must be a basename pattern of at most 128 characters"
    );
}

#[test]
fn reads_page_beyond_the_first_mebibyte() {
    let fixture = fixture();
    let content: String = (0..70000)
        .map(|index| format!("line-{index:05}: source context\n"))
        .collect();
    assert!(content.len() > LIMIT);
    std::fs::create_dir_all(&fixture.workspace).expect("workspace");
    std::fs::write(fixture.workspace.join("deep.rs"), &content).expect("file");
    let path = fixture.path("deep.rs");
    let page = fixture.call("file_read", json!({"path":path,"offset":60001,"limit":3}));
    let expected: String = (60000..60003)
        .map(|index| format!("line-{index:05}: source context\n"))
        .collect();
    assert_eq!(page["output"], expected);
    assert_eq!(page["total_lines"], 70000);
    assert_eq!(page["next_offset"], 60004);
    assert_eq!(page["truncated"], true);
    let next = fixture.call("file_read", json!({"path":path,"offset":60004,"limit":2}));
    assert!(next["output"]
        .as_str()
        .expect("text")
        .contains("line-60003"));
    assert_eq!(next["next_offset"], 60006);
    assert!(page["hint"].is_null(), "a set range gets no hint: {page}");
    let paged = fixture.call("file_read", json!({"path":path}));
    assert!(
        paged["hint"]
            .as_str()
            .expect("hint")
            .contains("70000 lines"),
        "{paged}"
    );
    let focused = fixture.call("file_read", json!({"path":path,"limit":3,"focus":"line 5"}));
    assert!(focused["hint"].is_null(), "{focused}");
    let clamped = fixture.call("file_read", json!({"path":path,"limit":2001}));
    assert_eq!(clamped["limit"], 200, "{clamped}");
    assert_eq!(clamped["corrections"], json!(["limit clamped"]));
}

#[test]
fn default_page_stops_at_its_byte_budget() {
    let fixture = fixture();
    let content: String = (0..120)
        .map(|index| format!("line-{index:03}: {}\n", "x".repeat(60)))
        .collect();
    assert!(content.len() > 6000 && content.len() < 16000);
    std::fs::create_dir_all(&fixture.workspace).expect("workspace");
    std::fs::write(fixture.workspace.join("doc.md"), &content).expect("file");
    let path = fixture.path("doc.md");
    let first = fixture.call("file_read", json!({"path":path}));
    let text = first["output"].as_str().expect("text");
    assert!(text.len() <= 6000 && text.ends_with('\n'), "{first}");
    assert_eq!(first["full_bytes"], content.len());
    assert!(first["hint"]
        .as_str()
        .expect("hint")
        .contains("continue with offset"));
    let mut whole = text.to_owned();
    let mut next = first["next_offset"].clone();
    while let Some(offset) = next.as_i64() {
        let page = fixture.call("file_read", json!({"path":path,"offset":offset}));
        whole.push_str(page["output"].as_str().expect("text"));
        next = page["next_offset"].clone();
    }
    assert_eq!(whole, content);
    let explicit = fixture.call("file_read", json!({"path":path,"limit":200}));
    assert_eq!(explicit["output"], content);
    assert_eq!(explicit["next_offset"], Value::Null);
    let long = "y".repeat(7000);
    std::fs::write(fixture.workspace.join("one.json"), &long).expect("file");
    let single = fixture.call("file_read", json!({"path":fixture.path("one.json")}));
    assert_eq!(single["output"], long);
    assert_eq!(single["truncated"], false);
}

#[test]
fn search_and_listing_stop_at_their_budgets() {
    let fixture = fixture();
    std::fs::create_dir_all(&fixture.workspace).expect("workspace");
    let big = vec![b'x'; LIMIT];
    for index in 0..50 {
        std::fs::write(fixture.workspace.join(format!("{index:02}.txt")), &big).expect("file");
    }
    let found = fixture.call(
        "file_search",
        json!({"path":fixture.workspace.to_string_lossy(),"query":"missing"}),
    );
    assert_eq!(found["truncated"], true, "{found}");
    assert!(
        found["output"]
            .as_str()
            .is_some_and(|text| text.starts_with("Search incomplete") && text.contains("budget")),
        "{found}"
    );
    let text = found["output"].as_str().expect("text");
    // The 48 MiB budget runs out after 48 files; the last two remain and the next call names one.
    assert!(text.contains("48 MiB read budget"), "{found}");
    assert!(text.contains("Not searched or only partly: "), "{found}");
    assert!(text.contains("49.txt"), "{found}");
    assert!(
        text.contains("Next: the same file_search with path"),
        "{found}"
    );
    assert!(!text.contains("No matches"), "{found}");
    let many = fixture.workspace.join("many");
    std::fs::create_dir_all(&many).expect("folder");
    for index in 0..10001 {
        std::fs::write(many.join(index.to_string()), "").expect("file");
    }
    let listed = fixture.call("file_list", json!({"path":many.to_string_lossy()}));
    assert_eq!(listed["truncated"], true);
}

#[test]
fn tools_reach_only_this_workspace_and_checkout_source() {
    let mut fixture = fixture();
    let checkout = fixture._dir.path().join("checkout");
    for folder in ["src", "data", "build-jobs"] {
        std::fs::create_dir_all(checkout.join(folder)).expect("checkout");
    }
    std::fs::write(checkout.join("src/a.rs"), "needle source").expect("source");
    std::fs::write(checkout.join("data/key"), "needle secret").expect("state");
    std::fs::write(checkout.join("build-jobs/job.json"), "needle job").expect("job");
    fixture.roots.live_checkout = checkout.clone();
    let other = fixture
        .roots
        .workspaces
        .join("5f0a3a52-6b5e-4a8f-9d2f-7e1c2b3a4d5e");
    std::fs::create_dir_all(&other).expect("other workspace");
    std::fs::write(other.join("theirs.txt"), "theirs").expect("other file");
    let workspace_root = fixture.workspace.to_string_lossy().into_owned();
    let source_root = fixture.roots.live_checkout.to_string_lossy().into_owned();
    let confined = |result: &Value, requested: &str| {
        let output = result["output"].as_str().unwrap_or_default();
        assert!(output.contains("outside the readable roots"), "{output}");
        assert!(output.contains(requested), "{output} misses {requested}");
        assert!(
            output.contains(workspace_root.as_str()),
            "{output} misses the workspace root"
        );
        assert!(
            output.contains(source_root.as_str()),
            "{output} misses the source root"
        );
    };

    let source = fixture.call("file_read", json!({"path":"src/a.rs"}));
    assert_eq!(source["output"], "needle source");
    for path in [
        checkout.join("data/key"),
        checkout.join("build-jobs/job.json"),
        other.join("theirs.txt"),
        PathBuf::from("/etc/hostname"),
    ] {
        let requested = std::fs::canonicalize(&path)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned();
        let read = fixture.call("file_read", json!({"path":requested}));
        confined(&read, &requested);
    }
    let escape = fixture.call("file_read", json!({"path":"../checkout/data/key"}));
    let escaped = std::fs::canonicalize(checkout.join("data/key"))
        .expect("checkout file")
        .to_string_lossy()
        .into_owned();
    confined(&escape, &escaped);
    let requested = other.join("new.txt").to_string_lossy().into_owned();
    let write = fixture.call("file_write", json!({"path":requested,"content":"x"}));
    confined(&write, &requested);
    assert!(!other.join("new.txt").exists());

    let found = fixture.call("file_search", json!({"path":".","query":"needle"}));
    let output = found["output"].as_str().expect("search output");
    assert!(output.contains("src/a.rs"), "{output}");
    assert!(
        !output.contains("secret") && !output.contains("job"),
        "{output}"
    );
    let mine = fixture.call(
        "file_write",
        json!({"path":fixture.path("mine.txt"),"content":"ok"}),
    );
    assert_eq!(mine["status"], "success");
}

#[test]
fn without_the_checkout_grant_tools_reach_only_this_workspace() {
    let mut fixture = fixture();
    let checkout = fixture._dir.path().join("checkout");
    std::fs::create_dir_all(checkout.join("src")).expect("checkout");
    std::fs::write(checkout.join("src/a.rs"), "needle source").expect("source");
    fixture.roots.live_checkout = checkout.clone();
    let source = std::fs::canonicalize(checkout.join("src/a.rs"))
        .expect("source file")
        .to_string_lossy()
        .into_owned();
    let granted = fixture.call("file_read", json!({"path":source}));
    assert_eq!(granted["output"], "needle source");

    let denied = fixture.call_ungranted("file_read", json!({"path":source}));
    assert_eq!(denied["error_kind"], "denied_path", "{denied}");
    let output = denied["output"].as_str().unwrap_or_default();
    assert!(output.contains("outside the readable root"), "{output}");
    assert!(!output.contains("source checkout"), "{output}");
    // Relative paths resolve in the workspace, not the checkout.
    let relative = fixture.call_ungranted("file_read", json!({"path":"src/a.rs"}));
    assert_eq!(relative["error_kind"], "not_found", "{relative}");
    let found = fixture.call_ungranted("file_search", json!({"path":".","query":"needle"}));
    assert!(
        !found["output"]
            .as_str()
            .unwrap_or_default()
            .contains("a.rs"),
        "{found}"
    );
    let listed = fixture.call_ungranted("decision_candidates", json!({"path":source}));
    assert_eq!(listed["error_kind"], "denied_path", "{listed}");
    let edit = fixture.call_ungranted(
        "checkout_edit",
        json!({"path":"src/a.rs","content":"changed"}),
    );
    assert_eq!(edit["error_kind"], "denied_path", "{edit}");
    assert_eq!(
        std::fs::read_to_string(checkout.join("src/a.rs")).expect("source"),
        "needle source"
    );
    let mine = fixture.call_ungranted(
        "file_write",
        json!({"path":fixture.path("mine.txt"),"content":"ok"}),
    );
    assert_eq!(mine["status"], "success", "{mine}");
    let read = fixture.call_ungranted("file_read", json!({"path":"mine.txt"}));
    assert_eq!(read["output"], "ok", "{read}");
}

#[test]
fn search_treats_a_pipe_as_alternation() {
    // Regex search runs rg, which the deployed worker image has and some test images lack.
    if std::process::Command::new("rg")
        .arg("--version")
        .output()
        .is_err()
    {
        use std::io::Write as _;
        // Straight to stderr: libtest hides what a passed test prints.
        let _ = writeln!(std::io::stderr(), "skipped: rg is absent");
        return;
    }
    let fixture = fixture();
    std::fs::create_dir_all(&fixture.workspace).expect("workspace");
    std::fs::write(fixture.workspace.join("a.txt"), "alpha\nbeta\ngamma\n").expect("file");
    let found = fixture.call(
        "file_search",
        json!({"path":fixture.workspace.to_string_lossy(),"query":"alpha|gamma"}),
    );
    let output = found["output"].as_str().expect("output");
    assert!(
        output.contains("  1:alpha") && output.contains("  3:gamma"),
        "{found}"
    );
    let bad = fixture.call(
        "file_search",
        json!({"path":fixture.workspace.to_string_lossy(),"query":"alpha|("}),
    );
    assert!(
        bad["output"]
            .as_str()
            .is_some_and(|text| text.starts_with("invalid search regex: use ripgrep")),
        "{bad}"
    );
}

#[test]
fn folder_search_skips_large_and_binary_files_without_stopping() {
    let fixture = fixture();
    std::fs::create_dir_all(&fixture.workspace).expect("workspace");
    std::fs::write(fixture.workspace.join("big.db"), vec![b'x'; 4 * LIMIT + 10]).expect("big");
    std::fs::write(fixture.workspace.join("tool.bin"), b"needle\0binary").expect("binary");
    std::fs::write(fixture.workspace.join("notes.md"), "a needle here\n").expect("text");
    let found = fixture.call(
        "file_search",
        json!({"path":fixture.workspace.to_string_lossy(),"query":"needle"}),
    );
    let text = found["output"].as_str().expect("text");
    assert_eq!(found["truncated"], false, "{found}");
    assert!(text.contains("notes.md"), "{found}");
    assert!(
        text.contains("Not searched (2 binary or over 4 MiB)"),
        "{found}"
    );
    assert!(!text.contains("Search incomplete"), "{found}");
}

#[test]
fn searches_find_code_in_and_after_a_source_file_over_1_mib() {
    let fixture = fixture();
    std::fs::create_dir_all(&fixture.workspace).expect("workspace");
    let filler = "# nothing to see on this line\n".repeat(LIMIT / 30 + 100);
    std::fs::write(
        fixture.workspace.join("a_host.py"),
        format!("{filler}def release_wants_slot():\n    return True\n"),
    )
    .expect("big source");
    std::fs::write(
        fixture.workspace.join("b_small.py"),
        "def second_wants_slot():\n    return True\n",
    )
    .expect("small source");
    let path = fixture.workspace.to_string_lossy();
    for arguments in [
        json!({"path":path,"query":"wants_slot"}),
        json!({"path":path,"query":"wants slot","find":true}),
    ] {
        let found = fixture.call("file_search", arguments);
        let text = found["output"].as_str().expect("text");
        assert_eq!(found["truncated"], false, "{found}");
        assert!(text.contains("release_wants_slot"), "{found}");
        assert!(text.contains("second_wants_slot"), "{found}");
    }
}

/// A search whose own budget ends inside a file says so and names the line to go on from; a
/// file read to its last byte is complete.
#[test]
fn a_file_cut_by_the_whole_searchs_budget_is_reported() {
    let folder = tempfile::tempdir().expect("folder");
    let path = folder.path().join("long.txt");
    std::fs::write(&path, "plain line\n".repeat(2_000)).expect("file");
    for (bytes_left, stop) in [
        (22_000, None),
        (
            11_000,
            Some(("48 MiB read budget", "long.txt".to_owned(), 1_001)),
        ),
    ] {
        let file = OwnedFd::from(File::open(&path).expect("file"));
        let mut search = finder("needle", find::Limits::default());
        search.find = false;
        search.bytes_left = bytes_left;
        search.scan_file(&file, "long.txt").expect("scan");
        assert_eq!((search.limited, search.stop), (stop.is_some(), stop));
    }
}

#[test]
fn search_stays_inside_the_context_preview_and_says_it_is_incomplete() {
    let fixture = fixture();
    // 120 matches of about 130 bytes: under the 200-match cap but well over the 8 KB preview.
    let line = format!("needle {}\n", "x".repeat(120));
    std::fs::create_dir_all(&fixture.workspace).expect("workspace");
    std::fs::write(fixture.workspace.join("wide.txt"), line.repeat(120)).expect("file");
    let found = fixture.call(
        "file_search",
        json!({"path":fixture.workspace.to_string_lossy(),"query":"needle"}),
    );
    let text = found["output"].as_str().expect("text");
    assert!(text.contains("Search incomplete"), "{found}");
    assert!(text.contains("Next:"), "{found}");
    assert!(text.len() <= 8192, "{} bytes: {found}", text.len());
}

#[test]
fn search_treats_null_options_as_absent_and_names_a_wrong_one() {
    let fixture = fixture();
    std::fs::create_dir_all(&fixture.workspace).expect("workspace");
    std::fs::write(fixture.workspace.join("a.txt"), "needle\n").expect("file");
    let path = fixture.workspace.to_string_lossy().to_string();
    let found = fixture.call(
        "file_search",
        json!({"path":path,"query":"needle","regex":null,"file_glob":null,"find":null}),
    );
    assert!(found.to_string().contains("a.txt"), "{found}");
    let refused = fixture.call(
        "file_search",
        json!({"path":path,"query":"needle","regex":"yes"}),
    );
    assert!(
        refused
            .to_string()
            .contains("invalid search options: regex"),
        "{refused}"
    );
}

#[test]
fn a_refused_search_option_names_what_was_wrong() {
    // #449, #583: agents sent queries over the limit and got no hint which option or why.
    let fixture = fixture();
    std::fs::create_dir_all(&fixture.workspace).expect("workspace");
    // The longest query, without `|`: a pattern would need rg, which the test image lacks.
    let fits = "n".repeat(500);
    std::fs::write(fixture.workspace.join("a.txt"), format!("{fits}\n")).expect("file");
    let path = fixture.workspace.to_string_lossy().to_string();
    let found = fixture
        .call("file_search", json!({"path":path,"query":fits}))
        .to_string();
    assert!(found.contains("a.txt"), "{found}");
    let long = "x|".repeat(300);
    let refused = fixture
        .call("file_search", json!({"path":path,"query":long}))
        .to_string();
    assert!(
        refused.contains("query is 600 characters, at most 500"),
        "{refused}"
    );
    let listed = fixture
        .call("file_search", json!({"path":path,"query":["a","b"]}))
        .to_string();
    assert!(
        listed.contains("query must be text, not a list"),
        "{listed}"
    );
}

#[test]
fn cut_short_search_names_the_rest_and_the_next_call() {
    let fixture = fixture();
    for folder in ["a", "b", "c"] {
        let dir = fixture.workspace.join(folder);
        std::fs::create_dir_all(&dir).expect("folder");
        std::fs::write(dir.join("notes.md"), "needle\n".repeat(150)).expect("file");
    }
    let found = fixture.call(
        "file_search",
        json!({"path":fixture.workspace.to_string_lossy(),"query":"needle"}),
    );
    let text = found["output"].as_str().expect("text");
    let root = fixture.workspace.to_string_lossy();
    assert_eq!(found["truncated"], true, "{found}");
    // The byte cap (inside the context preview) stops it before the 200-match cap.
    assert!(
        text.contains(
            "Search incomplete: stopped at its output budget (200 matches or the byte cap) in "
        ),
        "{found}"
    );
    assert!(
        text.contains("Not searched or only partly: ") && text.contains(&format!("{root}/c")),
        "{found}"
    );
    assert!(
        text.ends_with(" next.") || text.ends_with("best-matching blocks."),
        "{found}"
    );
    // A clipped long line is marked on that line and is not a cut-short search.
    let long = format!("needle {}\n", "z".repeat(5000));
    std::fs::write(fixture.workspace.join("long.txt"), long).expect("long");
    let clipped = fixture.call(
        "file_search",
        json!({"path":fixture.path("long.txt"),"query":"needle"}),
    );
    let text = clipped["output"].as_str().expect("text");
    assert!(text.contains("[line clipped]"), "{clipped}");
    assert!(!text.contains("Search incomplete"), "{clipped}");
}

#[test]
fn search_cuts_lines_short_by_default_and_full_lines_shows_more() {
    let fixture = fixture();
    std::fs::create_dir_all(&fixture.workspace).expect("workspace");
    std::fs::write(
        fixture.workspace.join("w.txt"),
        format!("needle {}\n", "y".repeat(300)),
    )
    .expect("file");
    let path = fixture.path("w.txt");
    let short = fixture.call("file_search", json!({"path":path,"query":"needle"}));
    let text = short["output"].as_str().expect("text");
    assert!(text.contains("[line clipped]"), "{short}");
    assert!(text.lines().all(|line| line.len() < 220), "{short}");
    assert_eq!(short["truncated"], false, "{short}");
    let full = fixture.call(
        "file_search",
        json!({"path":path,"query":"needle","full_lines":true}),
    );
    let text = full["output"].as_str().expect("text");
    assert!(!text.contains("[line clipped]"), "{full}");
    assert!(text.contains(&"y".repeat(300)), "{full}");
}

#[test]
fn read_clamps_a_limit_over_200_and_warns() {
    let fixture = fixture();
    std::fs::create_dir_all(&fixture.workspace).expect("workspace");
    let lines: String = (1..=300).map(|n| format!("{n}\n")).collect();
    std::fs::write(fixture.workspace.join("long.txt"), lines).expect("file");
    let read = fixture.call(
        "file_read",
        json!({"path":fixture.path("long.txt"),"limit":500}),
    );
    assert_eq!(read["status"], "success", "{read}");
    assert_eq!(read["limit"], 200, "{read}");
    assert_eq!(read["next_offset"], 201, "{read}");
    assert_eq!(read["corrections"], json!(["limit clamped"]));
    assert!(
        read["warning"]
            .as_str()
            .is_some_and(|text| text.contains("continue with offset 201")),
        "{read}"
    );
}

#[test]
fn brace_globs_expand_to_each_alternative() {
    assert_eq!(brace_expanded("*.{js,mjs}"), ["*.js", "*.mjs"]);
    assert_eq!(brace_expanded("a{b"), ["a{b"]);
    assert!(glob_matches("x.mjs", "*.{js,mjs}"));
    assert!(!glob_matches("x.ts", "*.{js,mjs}"));
}

#[test]
fn line_range_edits_need_the_hash_that_file_read_returns() {
    let fixture = fixture();
    let path = fixture.path("lines.txt");
    fixture.call(
        "file_write",
        json!({"path":path,"content":"alpha\nbeta\ngamma\n"}),
    );
    let read = fixture.call("file_read", json!({"path":path}));
    let digest = read["sha256"].as_str().expect("read digest").to_owned();
    assert_eq!(digest, hex::encode(Sha256::digest(b"alpha\nbeta\ngamma\n")));
    let unhashed = fixture.call(
        "file_edit",
        json!({"path":path,"start_line":2,"end_line":2,"new_text":"second"}),
    );
    assert_eq!(
        unhashed["output"],
        "line edit: a line-range edit needs expected_sha256 from the file_read the line numbers \
         came from"
    );
    let outside = fixture.call(
        "file_edit",
        json!({"path":path,"start_line":2,"end_line":4,"new_text":"x","expected_sha256":digest}),
    );
    assert!(outside["output"]
        .as_str()
        .expect("refusal")
        .ends_with("end_line <= 3 (the file's line count)"));
    let edited = fixture.call(
        "file_edit",
        json!({"path":path,"start_line":2,"end_line":2,"new_text":"second","expected_sha256":digest}),
    );
    assert_eq!(edited["status"], "success", "{edited}");
    assert_eq!(
        std::fs::read_to_string(&path).expect("file"),
        "alpha\nsecond\ngamma\n"
    );
    let digest = hex::encode(Sha256::digest(b"alpha\nsecond\ngamma\n"));
    let mixed = fixture.call(
        "file_edit",
        json!({"path":path,"expected_sha256":digest,"edits":[
            {"start_line":1,"end_line":1,"new_text":""},{"old_text":"gamma","new_text":"third"}]}),
    );
    assert_eq!(mixed["status"], "success", "{mixed}");
    assert_eq!(
        std::fs::read_to_string(&path).expect("file"),
        "second\nthird\n"
    );
}

#[test]
fn over_escaped_or_reindented_old_text_matches_once_with_a_note() {
    let fixture = fixture();
    let path = fixture.path("escaped.rs");
    let line = r#"    "arguments":"{\"id\":\"web\"}"}]),"#;
    fixture.call(
        "file_write",
        json!({"path":path,"content":format!("fn a() {{\n{line}\n}}\n")}),
    );
    let over = line.trim().replace(r#"\""#, r#"\\\""#);
    let edited = fixture.call(
        "file_edit",
        json!({"path":path,"old_text":over,"new_text":over.replace("web","app")}),
    );
    assert_eq!(edited["status"], "success", "{edited}");
    assert!(edited["edit_notes"][0]
        .as_str()
        .expect("note")
        .contains("one level of backslash escaping"));
    assert!(std::fs::read_to_string(&path)
        .expect("file")
        .contains(r#"{\"id\":\"app\"}"#));
    let loose = fixture.call(
        "file_edit",
        json!({"path":path,"old_text":"   fn a() {  \n","new_text":"fn b() {"}),
    );
    assert_eq!(loose["status"], "success", "{loose}");
    assert!(loose["edit_notes"][0]
        .as_str()
        .expect("note")
        .contains("leading and trailing spaces"));
    assert!(std::fs::read_to_string(&path)
        .expect("file")
        .starts_with("fn b() {\n"));
}

#[test]
fn a_zero_match_names_the_closest_line_and_its_backslashes() {
    let fixture = fixture();
    let path = fixture.path("closest.rs");
    fixture.call(
        "file_write",
        json!({"path":path,"content":"let a = \"x\\\\y\";\nlet b = 2;\n"}),
    );
    let refused = fixture.call(
        "file_edit",
        json!({"path":path,"old_text":"let a = \"x\\\\\\\\yz\";","new_text":"q"}),
    );
    let output = refused["output"].as_str().expect("refusal");
    assert!(
        output.contains("Closest is line 1: let a = \"x\\\\y\";."),
        "{output}"
    );
    assert!(
        output.contains("That line has 2 backslashes where your old_text has 4"),
        "{output}"
    );
    assert!(
        output.ends_with("with only path and locate (a sentence naming the code) for its current lines and sha256."),
        "{output}"
    );
}
