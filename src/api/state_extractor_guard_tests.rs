//! Guard: request handlers take `State<App>` from `webagent_app_state` (one pinned catalog per
//! request, runtime settings re-read, adoption recorded), never axum's plain `State`, which skips
//! all of that. Scans the workspace sources for axum's `State` and fails for any file not on the
//! allow-list below; adding a file there needs a reason.
use std::path::{Path, PathBuf};

/// Files allowed to use axum's `State`, each with why it does not need the request extractor.
const ALLOWED: &[(&str, &str)] = &[
    (
        "abilities/Core/mcp/service/main.rs",
        "separate MCP service binary, not an App handler",
    ),
    (
        "crates/modules/access/app/src/billing.rs",
        "link_for never reads the app (State(_app))",
    ),
    (
        "crates/modules/models/src/transport/anthropic.rs",
        "test provider server, not an App handler",
    ),
    (
        "crates/modules/models/src/transport/deepseek.rs",
        "test provider server, not an App handler",
    ),
    (
        "crates/modules/models/src/transport/mod.rs",
        "test provider server, not an App handler",
    ),
    (
        "crates/modules/webapp/host/ui_pages.rs",
        "static-file middleware and the pages catalog: no ability catalog or runtime settings",
    ),
    (
        "src/api/ability_drift.rs",
        "reads and writes only its drift record in the store",
    ),
    (
        "src/api/model_usage.rs",
        "admin usage queries over stored usage records only",
    ),
    ("src/runtime_tests.rs", "test fixtures"),
];

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            if name != "target" && name != ".git" && name != "node_modules" {
                sources(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Whether `text` names axum's `State`: `axum::extract::State`, `extract::State`, or `State`
/// inside a `use axum::{..}` block's `extract` group.
fn uses_axum_state(text: &str) -> bool {
    if text.contains("extract::State") {
        return true;
    }
    let mut rest = text;
    while let Some(at) = rest.find("use axum::") {
        let block = &rest[at..];
        let end = block.find(';').unwrap_or(block.len());
        let statement = &block[..end];
        if let Some(group) = statement.find("extract::{") {
            let inner = &statement[group + "extract::{".len()..];
            let close = inner.find('}').unwrap_or(inner.len());
            if inner[..close]
                .split(|c: char| c == ',' || c.is_whitespace())
                .any(|token| token == "State")
            {
                return true;
            }
        }
        rest = &block[end..];
    }
    false
}

#[test]
fn handlers_use_the_app_state_request_extractor() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for dir in ["src", "crates", "abilities"] {
        sources(&root.join(dir), &mut files);
    }
    assert!(
        files.len() > 500,
        "source scan found too few files: {}",
        files.len()
    );
    let mut offenders = Vec::new();
    for file in files {
        let relative = file
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if relative.ends_with("state_extractor_guard_tests.rs") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        if uses_axum_state(&text) && !ALLOWED.iter().any(|(path, _)| *path == relative) {
            offenders.push(relative);
        }
    }
    assert!(
        offenders.is_empty(),
        "these files use axum's plain State; use webagent_app_state::State (or add the file to ALLOWED with a reason):\n{}",
        offenders.join("\n")
    );
}

#[test]
fn the_scan_recognises_every_import_form() {
    assert!(uses_axum_state("use axum::extract::State;"));
    assert!(uses_axum_state("use axum::{extract::{Path, State}, Json};"));
    assert!(uses_axum_state(
        "use axum::{\n    extract::{Query, State},\n    Json,\n};"
    ));
    assert!(uses_axum_state(
        "fn f(axum::extract::State(a): axum::extract::State<App>) {}"
    ));
    assert!(!uses_axum_state(
        "use axum::{extract::{Path, Query}, Json};"
    ));
    assert!(!uses_axum_state("use webagent_app_state::State;"));
}
