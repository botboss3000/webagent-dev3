//! The optional package registry: which packages exist, where they live, whether each is
//! installed, enabled and healthy, and their tool schemas. Plain file and state reads with
//! no application state, so the native tool catalog can use them below the root package
//! (root split 3b, release 1). Lifecycle, admission and execution stay in the root's
//! `crates/modules/extensions/host/modules.rs`, which re-exports these names.
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Component, Path as FsPath, PathBuf};
use std::time::Duration;
use webagent_configuration::digest;
use webagent_host_core::now;
use webagent_platform::fs::{MetadataExt, PermissionsExt};

/// The published UI release's root (`V3_UI_ROOT`), as the root's `live_assets::published_root`
/// reads it; the Automation ability's assets are pinned to that publication.
pub fn published_root() -> Option<PathBuf> {
    let ui = PathBuf::from(std::env::var_os("V3_UI_ROOT")?);
    webagent_configuration::prompts::published_root_at(&ui).ok()
}

pub const IDS: [&str; 2] = ["automation", "outbound_notifications"];

pub fn package_ids() -> Vec<&'static str> {
    IDS.to_vec()
}
pub fn is_read(name: &str) -> bool {
    matches!(
        name,
        "list_event_sources"
            | "list_delivery_channels"
            | "list_automations"
            | "get_automation"
            | "list_event_subscriptions"
            | "get_automation_history"
            | "history"
            | "discover"
            | "status"
    )
}

/// Automation has one fixed native ability bridge; legacy roots cannot restore a removed package.
pub fn automation_ability_host(id: &str) -> bool {
    id == "automation"
}
/// Pin one broker publication before resolving the Automation ability's assets.
pub fn automation_ability_root() -> PathBuf {
    published_root()
        .map(|root| root.join("abilities"))
        .unwrap_or_else(|| {
            std::env::var_os("V3_ABILITIES_ROOT").map_or_else(
                || webagent_configuration::paths::app().join("abilities"),
                PathBuf::from,
            )
        })
        .join("Core/automation")
}
/// Keep a bounded content-free activation marker outside immutable package source.
pub fn automation_activation_path(root: &FsPath) -> PathBuf {
    root.join("modules/activation-automation.json")
}
/// Read only host-written activation state; absence never installs or enables a package.
pub fn automation_activation(root: &FsPath) -> Result<Value> {
    let path = automation_activation_path(root);
    let meta = std::fs::symlink_metadata(&path)?;
    if !meta.is_file()
        || meta.file_type().is_symlink()
        || meta.len() > 4096
        || meta.permissions().mode() & 0o077 != 0
    {
        return Err(anyhow!("Unsafe Automation activation marker"));
    }
    let value: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    if !value["installed"].is_boolean()
        || !value["enabled"].is_boolean()
        || value["generation"]
            .as_str()
            .is_none_or(|v| v.len() != 64 || !v.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(anyhow!("Invalid Automation activation marker"));
    }
    Ok(value)
}
/// Atomically persist host activation; write disabled first when changing an epoch.
pub fn save_automation_activation(
    root: &FsPath,
    installed: bool,
    enabled: bool,
    generation: &str,
) -> Result<()> {
    if generation.len() != 64 || !generation.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(anyhow!("Invalid Automation activation generation"));
    }
    let path = automation_activation_path(root);
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("Missing activation directory"))?;
    std::fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(&serde_json::to_vec(
        &json!({"installed":installed,"enabled":enabled,"generation":generation}),
    )?)?;
    file.as_file().sync_all()?;
    file.persist(&path).map_err(anyhow::Error::from)?;
    webagent_platform::sync_dir(parent)?;
    forget_available();
    Ok(())
}
/// Explicit installed=false wins over retained legacy metadata after uninstall.
pub fn automation_installed(record: &Value, legacy_exists: bool) -> bool {
    record["installed"]
        .as_bool()
        .unwrap_or_else(|| legacy_exists && installed_generation(record).is_some())
}
/// Retain the old copied package as migration/rollback material without executing it.
pub fn legacy_automation_exists(root: &FsPath) -> bool {
    std::fs::symlink_metadata(root.join("plugins/services/automation/package.json"))
        .is_ok_and(|meta| meta.is_file() && !meta.file_type().is_symlink())
}
/// Read the trusted descriptor's activation generation without confusing it with a build version.
pub fn manifest_generation(id: &str, path: &FsPath, descriptor: &Value) -> Result<String> {
    if automation_ability_host(id) {
        return descriptor["_host_generation"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("Missing Automation activation binding"));
    }
    let meta = std::fs::metadata(path)?;
    Ok(digest(&json!([
        descriptor["generation"],
        meta.ino(),
        meta.len(),
        meta.mtime(),
        meta.mtime_nsec()
    ])))
}
/// Bind a reducer invocation to its exact code/assets while compatible updates keep the activation epoch.
pub fn manifest_implementation(id: &str, path: &FsPath, descriptor: &Value) -> Result<String> {
    if automation_ability_host(id) {
        return descriptor["_host_implementation"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("Missing Automation implementation binding"));
    }
    manifest_generation(id, path, descriptor)
}
/// Require the native protocol acknowledgement before granting implementation-bound health.
pub fn automation_probe_ready(reply: &Value) -> bool {
    reply["result"]["protocol"] == 1
        && reply["result"]["package"] == "automation"
        && reply["result"]["ready"] == true
}

pub fn package_root(id: &str) -> Option<PathBuf> {
    if automation_ability_host(id) {
        return Some(automation_ability_root().join("service"));
    }
    IDS.contains(&id).then(|| {
        std::env::var_os("V3_MODULE_ROOT")
            .map_or_else(
                || webagent_configuration::paths::state().join("plugins/services"),
                PathBuf::from,
            )
            .join(id)
    })
}
pub fn manifest(id: &str) -> Result<(PathBuf, Value)> {
    let root = package_root(id).ok_or_else(|| anyhow!("Unknown module"))?;
    if automation_ability_host(id) {
        let state = webagent_configuration::paths::state();
        let activation = automation_activation(&state)?;
        if activation["installed"] != true || activation["enabled"] != true {
            return Err(anyhow!("Module disabled"));
        }
        // Disabled installations never resolve or hash executable artifacts.
        let ability = root
            .parent()
            .ok_or_else(|| anyhow!("Missing Automation ability root"))?;
        let mut service = webagent_abilities::package::automation_service(ability)?;
        if service.root != root {
            return Err(anyhow!("Automation asset binding changed"));
        }
        service.descriptor["_host_generation"] = activation["generation"].clone();
        service.descriptor["_host_implementation"] = json!(service.implementation);
        return Ok((service.executable, service.descriptor));
    }
    if root.join(".disabled").exists() {
        return Err(anyhow!("Module disabled"));
    }
    let file = root.join("package.json");
    let meta = std::fs::symlink_metadata(&file)?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.permissions().mode() & 0o022 != 0 {
        return Err(anyhow!("Unsafe package manifest"));
    }
    let value: Value = serde_json::from_slice(&std::fs::read(file)?)?;
    if value["protocol"] != 1 || value["id"] != id {
        return Err(anyhow!("Unsupported module protocol"));
    }
    let name = value["executable"]
        .as_str()
        .ok_or_else(|| anyhow!("Module executable required"))?;
    if FsPath::new(name)
        .components()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(anyhow!("Invalid module executable"));
    }
    let executable = root.join(name);
    let binary = std::fs::symlink_metadata(&executable)?;
    if !binary.is_file()
        || binary.file_type().is_symlink()
        || binary.permissions().mode() & 0o022 != 0
        || binary.permissions().mode() & 0o111 == 0
        || binary.uid() != meta.uid()
    {
        return Err(anyhow!("Unsafe module executable"));
    }
    let canonical = executable.canonicalize()?;
    if !canonical.starts_with(root.canonicalize()?) {
        return Err(anyhow!("Module executable escaped package"));
    }
    Ok((canonical, value))
}
pub fn health_path(root: &FsPath, id: &str) -> PathBuf {
    root.join("modules").join(format!("health-{id}.json"))
}
/// Resolve current code and activation together; health from an older implementation cannot authorize tools.
/// How long an availability answer is reused. Each answer re-validates the package on
/// disk (about 30 path checks for Automation), and catalog and policy reads ask once per
/// tool, so a page load asked thousands of times. Running a tool still re-validates
/// through `manifest`; this only bounds how stale a displayed or admitted answer can be.
const AVAILABLE_REUSE: Duration = Duration::from_secs(1);
type Recent = std::sync::Mutex<Vec<(&'static str, std::time::Instant, bool)>>;
static RECENT_AVAILABLE: Recent = std::sync::Mutex::new(Vec::new());
static RECENT_ENABLED: Recent = std::sync::Mutex::new(Vec::new());
/// The live package schema list, reused for the same window: catalog checks rebuild the
/// whole tool list once per tool, and Automation's comes from its tool folders on disk.
static RECENT_SCHEMAS: std::sync::Mutex<Option<(std::time::Instant, Vec<Value>)>> =
    std::sync::Mutex::new(None);
/// Drop reused answers after this host changes an activation or health record.
pub fn forget_available() {
    for recent in [&RECENT_AVAILABLE, &RECENT_ENABLED] {
        recent.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
    *RECENT_SCHEMAS.lock().unwrap_or_else(|e| e.into_inner()) = None;
}
/// Installed, enabled and healthy: what running one of its tools needs.
pub fn available(id: &str) -> bool {
    reused(&RECENT_AVAILABLE, id, available_now)
}
/// Installed and enabled, whatever the last health probe said. The model's tool list
/// follows this, so only an administrator's install, enable or disable changes it; a
/// call made while the package is unhealthy fails instead (see `available`).
pub fn enabled(id: &str) -> bool {
    reused(&RECENT_ENABLED, id, |id| generation(id).is_ok())
}
fn reused(recent: &Recent, id: &str, check: fn(&str) -> bool) -> bool {
    // Only known package IDs are remembered, so the list stays bounded.
    let Some(id) = IDS.iter().copied().find(|known| *known == id) else {
        return check(id);
    };
    if cfg!(not(any(test, feature = "test-support"))) {
        if let Some(answer) = recent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(known, at, _)| *known == id && at.elapsed() < AVAILABLE_REUSE)
            .map(|(_, _, answer)| *answer)
        {
            return answer;
        }
    }
    let answer = check(id);
    let mut list = recent.lock().unwrap_or_else(|e| e.into_inner());
    list.retain(|(known, _, _)| *known != id);
    list.push((id, std::time::Instant::now(), answer));
    answer
}
fn available_now(id: &str) -> bool {
    let Ok((path, descriptor)) = manifest(id) else {
        return false;
    };
    let Ok(gen) = manifest_generation(id, &path, &descriptor) else {
        return false;
    };
    let implementation = if automation_ability_host(id) {
        match manifest_implementation(id, &path, &descriptor) {
            Ok(value) => Some(value),
            Err(_) => return false,
        }
    } else {
        None
    };
    let root = webagent_configuration::paths::state();
    webagent_extensions::health::available(
        &health_path(&root, id),
        &gen,
        implementation.as_deref(),
        now(),
    )
}

pub fn generation(id: &str) -> Result<String> {
    let (path, descriptor) = manifest(id)?;
    manifest_generation(id, &path, &descriptor)
}
/// A package's tool schemas: Automation's from its tool folders, others from their
/// `tool-schemas.json`. Invalid definitions are left out.
fn package_schemas(id: &str) -> Vec<Value> {
    if automation_ability_host(id) {
        let folders = webagent_abilities::tool_definitions::read_folder(&automation_ability_root());
        return folders
            .ok()
            .flatten()
            .unwrap_or_default()
            .iter()
            .filter_map(|tool| {
                tool.definition
                    .as_ref()
                    .ok()
                    .map(|definition| definition.schema())
            })
            .collect();
    }
    let Some(bytes) =
        package_root(id).and_then(|root| std::fs::read(root.join("tool-schemas.json")).ok())
    else {
        return Vec::new();
    };
    if bytes.len() >= 256 * 1024 {
        return Vec::new();
    }
    let items: Vec<Value> = serde_json::from_slice(&bytes).unwrap_or_default();
    items
        .into_iter()
        .map(|item| {
            if item["function"].is_object() {
                let mut schema = item["function"].clone();
                schema["type"] = json!("function");
                schema
            } else {
                item
            }
        })
        .collect()
}
pub fn schemas() -> Vec<Value> {
    if cfg!(not(any(test, feature = "test-support"))) {
        let recent = RECENT_SCHEMAS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, list)) = recent.as_ref() {
            if at.elapsed() < AVAILABLE_REUSE {
                return list.clone();
            }
        }
    }
    let list: Vec<Value> = IDS
        .into_iter()
        .filter(|id| enabled(id))
        .flat_map(package_schemas)
        .collect();
    *RECENT_SCHEMAS.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((std::time::Instant::now(), list.clone()));
    list
}
pub fn owns_tool(name: &str) -> bool {
    schemas().iter().any(|schema| schema["name"] == name)
}
pub fn tool_package(name: &str) -> Option<&'static str> {
    IDS.into_iter().find(|id| {
        enabled(id)
            && package_schemas(id)
                .iter()
                .any(|schema| schema["name"] == name)
    })
}

// Enabling is limited to a package previously copied from the reviewed distribution.
pub fn installed_generation(record: &Value) -> Option<&str> {
    let generation = record["installed_generation"].as_str().or_else(|| {
        (record["enabled"] == true)
            .then(|| record["generation"].as_str())
            .flatten()
    })?;
    (generation.len() == 64 && generation.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then_some(generation)
}
