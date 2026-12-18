//! Bundled skill and tool ids must not use the own_ prefix reserved for agents' own skills.

use std::fs;
use std::path::{Path, PathBuf};

/// Collects every file path under a directory, descending into subdirectories.
fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// Lists the bundled skill ids (from .skill.md files) and tool-skill ids (from .tool.json files).
fn bundled_ids(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    collect_files(root, &mut files);
    files
        .iter()
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?;
            name.strip_suffix(".skill.md")
                .or_else(|| name.strip_suffix(".tool.json"))
                .map(str::to_string)
        })
        .collect()
}

#[test]
fn no_bundled_skill_or_tool_id_uses_the_own_prefix() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../abilities");
    let ids = bundled_ids(&root);
    assert!(
        !ids.is_empty(),
        "no bundled skills found under {}",
        root.display()
    );
    let clashes: Vec<&String> = ids.iter().filter(|id| id.starts_with("own_")).collect();
    assert!(
        clashes.is_empty(),
        "bundled ids use the own_ prefix: {clashes:?}"
    );
}
