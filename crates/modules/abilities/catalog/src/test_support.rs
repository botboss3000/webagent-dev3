//! Native catalog fixtures shared by this crate's tests and the root's (test-support feature).
use serde_json::{json, Value};
use std::path::PathBuf;
use tempfile::TempDir;

/// Build native catalog metadata without requiring independently compiled executable artifacts.
/// Keep the fixed Automation host declaration; generic isolated packages remain excluded.
pub fn native_catalog() -> crate::abilities::Catalog {
    static ROOT: std::sync::OnceLock<TempDir> = std::sync::OnceLock::new();
    let root = ROOT.get_or_init(|| {
        let target = tempfile::tempdir().expect("native catalog fixture");
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../abilities");
        // A build without the Administrator tier has no adapters for the real pack, so it
        // gets the test-only ability like an installation without the pack.
        let tier = cfg!(feature = "administrator");
        copy_native(
            &source,
            target.path(),
            if tier { &[] } else { &["Administrator"] },
        );
        if !tier || !source.join("Administrator/codebase_admin").is_dir() {
            synthetic_codebase_admin(target.path());
        }
        webagent_abilities::kept_fixture::set(target.path());
        target
    });
    crate::abilities::Catalog::load(root.path()).expect("validated native fixture catalog")
}

/// Copy native declarations and their confined inputs; validate fixed host contracts through Catalog::load.
pub fn copy_native(source: &std::path::Path, target: &std::path::Path, skip: &[&str]) {
    let declaration = source.join("plugin.json");
    if declaration.is_file() {
        let manifest: Value = serde_json::from_slice(&std::fs::read(declaration).unwrap()).unwrap();
        // Host-interface plugins are dispatched by the app itself, so they load natively.
        let native_automation =
            manifest["id"] == "automation" && manifest["host_interface"] == "automation_v1";
        let host_requests = manifest["host_interface"] == "requests_v1";
        if manifest["dispatch"] == "isolated" && !native_automation && !host_requests {
            return;
        }
    }
    std::fs::create_dir_all(target).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        assert!(
            !entry.file_type().unwrap().is_symlink(),
            "native fixture source symlink"
        );
        if skip.iter().any(|name| entry.file_name() == *name) {
            continue;
        }
        let output = target.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_native(&entry.path(), &output, &[]);
        } else {
            std::fs::copy(entry.path(), output).unwrap();
        }
    }
}

/// Without the optional Administrator pack, give engine tests a test-only ability under the
/// same ID that declares the core-schema file, prompt-slot and command tools they drive.
/// It exists only in this temporary catalog; pack tools such as `build_work` stay absent.
pub fn synthetic_codebase_admin(root: &std::path::Path) {
    let group = root.join("Administrator");
    let ability = group.join("codebase_admin");
    std::fs::create_dir_all(ability.join("skills")).unwrap();
    std::fs::create_dir_all(ability.join("tools")).unwrap();
    for tool in ["file_read", "file_edit"] {
        std::fs::write(
            ability.join(format!("tools/{tool}.skill.md")),
            "Match one exact span.",
        )
        .unwrap();
    }
    std::fs::write(
        ability.join("skills/ui_design.skill.md"),
        "---\nid: ui_design\ntitle: UI design\nwhen_to_use: Use when changing UI colours.\n---\nUse theme tokens.",
    )
    .unwrap();
    std::fs::write(
        group.join("_group.json"),
        r#"{"name":"Administrator","order":1}"#,
    )
    .unwrap();
    let manifest = json!({
        "display_name": "Codebase Admin (test fixture)",
        "kind": "ability",
        "description": "Test-only workspace tools for engine coverage without the Administrator pack",
        "tools": ["file_list", "file_read", "file_search", "file_edit", "file_write",
            "state_inspect", "prompt_slot_read", "prompt_slot_write", "shell", "python",
            "checkout_edit"],
        "readiness": "ready"
    });
    std::fs::write(
        ability.join("codebase_admin.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    std::fs::create_dir_all(ability.join("skills")).unwrap();
    std::fs::write(
        ability.join("skills/codebase_admin.skill.md"),
        "# Codebase Admin\n\nUse scoped workspace tools.",
    )
    .unwrap();
}
