//! Setting descriptors for the configuration composer. Each configuration owner keeps a
//! `*.settings.json` beside its configuration; [`INDEX`] lists them, and [`load`] merges them
//! into one validated catalog. Descriptors hold no current values: those are read live.
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The catalog index, relative to the checkout.
pub const INDEX: &str = "config/configuration/settings-catalog.json";
const LIVE_FILES: &str = "live-files.json";
const LAYERS: [&str; 3] = ["app", "agent", "user"];
const STORES: [&str; 3] = ["agent_metadata", "user_profile", "agent_web_overlay"];
const KINDS: [&str; 9] = [
    "boolean", "integer", "number", "enum", "string", "length", "object", "agent_id", "colour",
];
const FIELDS: [&str; 24] = [
    "id",
    "description",
    "type",
    "pointer",
    "layers",
    "examples",
    "areas",
    "unit",
    "min",
    "max",
    "recommended_max",
    "max_length",
    "enum",
    "enum_from",
    "parameters",
    "agent_pointer",
    "overlay_pointer",
    "whole_document",
    "value_shape",
    "bounds",
    "notes",
    "nullable",
    "inherit_pointer",
    "optional",
];
/// The app's colour roles: the only names a colour value may use besides a `{light, dark}`
/// pair. The catalog holds the list because descriptors of type `colour` name it too.
pub const COLOUR_TONES: [&str; 8] = [
    "page",
    "elev",
    "tint",
    "tint_2",
    "tint_strong",
    "accent",
    "accent_soft",
    "danger",
];
/// The layers a web chat appearance descriptor may name (the web files' own layer names).
const WEB_LAYERS: [&str; 4] = ["common", "desktop", "mobile", "widget"];

/// One validated descriptor, the descriptor file it came from, the live configuration file
/// its app-layer value lives in (`None` for stores) and, for a store owner, the store kind.
#[derive(Debug, Clone)]
pub struct Setting {
    pub owner: String,
    pub config: Option<String>,
    pub store: Option<String>,
    pub descriptor: Value,
}

/// Load and validate every descriptor listed in the index under `root` (a checkout).
pub fn load(root: &Path) -> Result<Vec<Setting>> {
    let mut ids = BTreeSet::new();
    let mut settings = Vec::new();
    let components = web_components(root)?;
    for owner in owners(root)? {
        for descriptor in array(&owner.descriptors, "settings")? {
            let id = validate(
                descriptor,
                owner.config.as_ref(),
                owner.store.as_deref(),
                &components,
            )
            .with_context(|| owner.file.clone())?;
            ensure!(
                ids.insert(id.to_owned()),
                "{}: duplicate setting {id}",
                owner.file
            );
            settings.push(Setting {
                owner: owner.file.clone(),
                config: owner.config_path.clone(),
                store: owner.store.clone(),
                descriptor: descriptor.clone(),
            });
        }
    }
    Ok(settings)
}

/// The components the app's web chat files declare and the keys each one lets an agent
/// override (`config/web/chat/*.json` `components` blocks). Empty when the folder is absent.
fn web_components(root: &Path) -> Result<BTreeMap<String, Vec<String>>> {
    let mut found = BTreeMap::new();
    let folder = root.join("config/web/chat");
    let Ok(entries) = std::fs::read_dir(&folder) else {
        return Ok(found);
    };
    for entry in entries {
        let path = entry?.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let document: Value = serde_json::from_slice(&std::fs::read(&path)?)
            .with_context(|| path.display().to_string())?;
        let Some(declared) = document.get("components").and_then(Value::as_object) else {
            continue;
        };
        for (name, keys) in declared {
            let keys = keys
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|key| key.as_str().map(str::to_owned))
                .collect();
            found.insert(name.clone(), keys);
        }
    }
    Ok(found)
}

/// Live files and config leaves that are neither described nor excluded with a reason.
pub fn uncovered(root: &Path) -> Result<Vec<String>> {
    let index = crate::read(&root.join(INDEX))?;
    let excluded_files = object(&index, "excluded_files")?;
    let owners = owners(root)?;
    let mut missing = Vec::new();
    for live in array(&crate::read(&root.join(LIVE_FILES))?, "files")? {
        let live = live
            .as_str()
            .ok_or_else(|| anyhow!("Invalid live file entry"))?;
        let owned = owners
            .iter()
            .any(|o| o.config_path.as_deref() == Some(live));
        if !owned && !reason(excluded_files.get(live)) {
            missing.push(live.to_owned());
        }
    }
    for owner in &owners {
        let Some(config) = &owner.config else {
            continue;
        };
        let described = array(&owner.descriptors, "settings")?
            .iter()
            .map(|d| expand(text(d, "pointer")?, d.get("parameters")))
            .collect::<Result<Vec<_>>>()?
            .concat();
        let excluded = object(&owner.descriptors, "excluded")?;
        ensure!(
            excluded.values().all(|r| reason(Some(r))),
            "{}: every exclusion needs a reason",
            owner.file
        );
        let mut leaves = Vec::new();
        collect_leaves(config, String::new(), &mut leaves);
        for leaf in leaves {
            let is_described = described
                .iter()
                .any(|p| leaf == *p || leaf.starts_with(&format!("{p}/")));
            if !is_described && !excluded.keys().any(|pattern| matches(pattern, &leaf)) {
                missing.push(format!(
                    "{}{leaf}",
                    owner.config_path.as_deref().unwrap_or("")
                ));
            }
        }
    }
    Ok(missing)
}

/// excluded_files reasons whose path live-files.json no longer lists, left behind by a rename or delete.
pub fn stale_exclusions(root: &Path) -> Result<Vec<String>> {
    let index = crate::read(&root.join(INDEX))?;
    let live = crate::read(&root.join(LIVE_FILES))?;
    let listed: Vec<&str> = array(&live, "files")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    Ok(object(&index, "excluded_files")?
        .keys()
        .filter(|key| !listed.iter().any(|entry| live_entry_covers(entry, key)))
        .cloned()
        .collect())
}

/// Whether a live-files.json entry (an exact path or one `*` within a directory) covers a path.
fn live_entry_covers(entry: &str, path: &str) -> bool {
    match entry.split_once('*') {
        None => entry == path,
        Some((head, tail)) => {
            path.len() >= head.len() + tail.len()
                && path.starts_with(head)
                && path.ends_with(tail)
                && !path[head.len()..path.len() - tail.len()].contains('/')
        }
    }
}

struct Owner {
    file: String,
    config_path: Option<String>,
    config: Option<Value>,
    store: Option<String>,
    descriptors: Value,
}

fn owners(root: &Path) -> Result<Vec<Owner>> {
    let index = crate::read(&root.join(INDEX))?;
    array(&index, "owners")?
        .iter()
        .map(|owner| {
            let file = text(owner, "descriptors")?.to_owned();
            let (config_path, store) = match (owner.get("config"), owner.get("store")) {
                (Some(Value::String(path)), None) => (Some(path.clone()), None),
                (None, Some(Value::String(store))) if STORES.contains(&store.as_str()) => {
                    (None, Some(store.clone()))
                }
                _ => bail!("{file}: an owner needs one config path or a known store"),
            };
            let config = match &config_path {
                Some(path) => Some(crate::read(&root.join(path))?),
                None => None,
            };
            let descriptors = crate::read(&root.join(&file))?;
            Ok(Owner {
                file,
                config_path,
                config,
                store,
                descriptors,
            })
        })
        .collect()
}

/// Check one descriptor; when its owner is a file, check each pointer resolves to its type,
/// and for the web chat overlay check both pointers name a component key an agent may change.
fn validate<'a>(
    descriptor: &'a Value,
    config: Option<&Value>,
    store: Option<&str>,
    components: &BTreeMap<String, Vec<String>>,
) -> Result<&'a str> {
    let id = text(descriptor, "id")?;
    let fields = descriptor
        .as_object()
        .ok_or_else(|| anyhow!("Invalid descriptor"))?;
    if let Some(field) = fields.keys().find(|k| !FIELDS.contains(&k.as_str())) {
        bail!("{id}: unknown field {field}");
    }
    ensure!(
        !text(descriptor, "description")?.trim().is_empty(),
        "{id}: empty description"
    );
    let kind = text(descriptor, "type")?;
    ensure!(KINDS.contains(&kind), "{id}: unknown type {kind}");
    let layers = strings(descriptor, "layers")?;
    ensure!(
        !layers.is_empty() && layers.iter().all(|l| LAYERS.contains(l)),
        "{id}: invalid layers"
    );
    ensure!(
        !strings(descriptor, "examples")?.is_empty(),
        "{id}: needs example phrases"
    );
    ensure!(
        (kind == "enum") != strings(descriptor, "enum")?.is_empty(),
        "{id}: enum values belong to enum settings"
    );
    if let Some(source) = descriptor.get("enum_from") {
        ensure!(kind == "enum", "{id}: enum_from belongs to enum settings");
        ensure!(
            source.as_str() == Some("styles"),
            "{id}: enum_from must be styles"
        );
    }
    if let (Some(min), Some(max)) = (descriptor["min"].as_f64(), descriptor["max"].as_f64()) {
        ensure!(min <= max, "{id}: min exceeds max");
    }
    if store == Some("agent_web_overlay") {
        validate_web(descriptor, components)?;
        return Ok(id);
    }
    ensure!(
        descriptor.get("overlay_pointer").is_none(),
        "{id}: overlay_pointer belongs to an agent web overlay setting"
    );
    ensure!(
        descriptor.get("whole_document").is_none(),
        "{id}: whole_document belongs to an agent web overlay setting"
    );
    let pointers = expand(text(descriptor, "pointer")?, descriptor.get("parameters"))?;
    if let Some(config) = config {
        ensure!(
            layers.contains(&"app"),
            "{id}: a file setting needs the app layer"
        );
        // A surface without its own value (`/chat_desktop/...`) shows `inherit_pointer`'s.
        let inherited = descriptor["inherit_pointer"]
            .as_str()
            .and_then(|pointer| config.pointer(pointer));
        // `optional` settings may be absent from the file (shown as not set); a stored value
        // must still fit. A live save may then add one without failing the catalog tests.
        let optional = descriptor["optional"] == true;
        for pointer in pointers {
            let Some(value) = config.pointer(&pointer).or(inherited) else {
                ensure!(optional, "{id}: {pointer} is missing");
                continue;
            };
            // `nullable` settings store null for "no limit".
            let null_ok = value.is_null() && descriptor["nullable"] == true;
            ensure!(
                null_ok || fits(kind, value)?,
                "{id}: {pointer} is not {kind}"
            );
        }
    }
    Ok(id)
}

/// An agent web appearance setting: agent-only, and its two pointers must name the same
/// component key the web chat file lets an agent override.
fn validate_web(descriptor: &Value, components: &BTreeMap<String, Vec<String>>) -> Result<()> {
    let id = text(descriptor, "id")?;
    ensure!(
        strings(descriptor, "layers")?
            .iter()
            .all(|layer| *layer == "agent"),
        "{id}: a web appearance setting is agent-only"
    );
    if descriptor["whole_document"] == true {
        ensure!(
            descriptor.get("overlay_pointer").is_none(),
            "{id}: a whole-document setting has no overlay_pointer"
        );
        ensure!(
            text(descriptor, "type")? == "enum",
            "{id}: a whole-document setting is an enum"
        );
        return Ok(());
    }
    let pointer = text(descriptor, "pointer")?;
    let overlay = text(descriptor, "overlay_pointer")?;
    ensure!(
        overlay.starts_with('/') && pointer == format!("/components{overlay}"),
        "{id}: pointer must be /components followed by overlay_pointer"
    );
    ensure!(
        placeholders(pointer) == placeholders(overlay),
        "{id}: both pointers must use the same placeholders"
    );
    let parameters = descriptor["parameters"]
        .as_object()
        .ok_or_else(|| anyhow!("{id}: needs a layer parameter"))?;
    let layers = parameters
        .get("layer")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("{id}: needs a layer parameter"))?;
    ensure!(
        layers
            .iter()
            .all(|layer| layer.as_str().is_some_and(|l| WEB_LAYERS.contains(&l))),
        "{id}: a layer value is not common, desktop, mobile or widget"
    );
    let mut segments = overlay.split('/').skip(1);
    let component = segments.next().unwrap_or_default();
    ensure!(
        segments.next() == Some("{layer}"),
        "{id}: the second segment of overlay_pointer must be {{layer}}"
    );
    let key = segments.next().unwrap_or_default();
    let keys = components
        .get(component)
        .ok_or_else(|| anyhow!("{id}: unknown web component {component}"))?;
    ensure!(
        keys.iter().any(|allowed| allowed == key),
        "{id}: {component} cannot override {key}; it may override {}",
        keys.join(", ")
    );
    Ok(())
}

/// The `{name}` placeholders in a pointer.
fn placeholders(pointer: &str) -> BTreeSet<&str> {
    pointer
        .match_indices('{')
        .filter_map(|(at, _)| {
            let rest = &pointer[at + 1..];
            rest.find('}').map(|end| &rest[..end])
        })
        .collect()
}

fn fits(kind: &str, value: &Value) -> Result<bool> {
    Ok(match kind {
        "boolean" => value.is_boolean(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "enum" | "string" | "agent_id" => value.is_string(),
        "length" | "object" => value.is_object(),
        "colour" => value.is_string() || value.is_object(),
        _ => bail!("Unknown setting type {kind}"),
    })
}

/// Expand `{name}` placeholders over each listed parameter value.
fn expand(pointer: &str, parameters: Option<&Value>) -> Result<Vec<String>> {
    ensure!(pointer.starts_with('/'), "Invalid pointer {pointer}");
    let mut pointers = vec![pointer.to_owned()];
    if let Some(parameters) = parameters {
        let parameters = parameters
            .as_object()
            .ok_or_else(|| anyhow!("Invalid parameters for {pointer}"))?;
        for (name, values) in parameters {
            let values = values
                .as_array()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| anyhow!("Parameter {name} needs values"))?;
            let placeholder = format!("{{{name}}}");
            let mut expanded = Vec::new();
            for pointer in &pointers {
                for value in values {
                    let value = value
                        .as_str()
                        .ok_or_else(|| anyhow!("Invalid value for parameter {name}"))?;
                    expanded.push(pointer.replace(&placeholder, value));
                }
            }
            pointers = expanded;
        }
    }
    ensure!(
        pointers.iter().all(|p| !p.contains('{')),
        "Unbound parameter in {pointer}"
    );
    Ok(pointers)
}

/// Leaf pointers of `value`; arrays are leaves and instruction text is skipped.
fn collect_leaves(value: &Value, pointer: String, leaves: &mut Vec<String>) {
    match value.as_object() {
        Some(object) => {
            for (key, child) in object {
                if key != "_instructions" && key != "description" {
                    collect_leaves(child, format!("{pointer}/{key}"), leaves);
                }
            }
        }
        None => leaves.push(pointer),
    }
}

/// `*` matches one pointer segment; a final `**` matches any remainder.
fn matches(pattern: &str, pointer: &str) -> bool {
    let mut segments = pointer.split('/');
    for part in pattern.split('/') {
        if part == "**" {
            return true;
        }
        match segments.next() {
            Some(segment) if part == "*" || part == segment => {}
            _ => return false,
        }
    }
    segments.next().is_none()
}

fn reason(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_str)
        .is_some_and(|r| !r.trim().is_empty())
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .ok_or_else(|| anyhow!("Missing text field {key}"))
}

fn array<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    value[key]
        .as_array()
        .ok_or_else(|| anyhow!("Missing list {key}"))
}

fn object<'a>(value: &'a Value, key: &str) -> Result<&'a Map<String, Value>> {
    value[key]
        .as_object()
        .ok_or_else(|| anyhow!("Missing object {key}"))
}

fn strings<'a>(value: &'a Value, key: &str) -> Result<Vec<&'a str>> {
    match value.get(key) {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str().ok_or_else(|| anyhow!("{key} must hold text")))
            .collect(),
        Some(_) => bail!("{key} must be a list"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The whole checkout, or `None` where only build inputs were copied (the image's
    /// test run); the broker's focused run of this crate has the checkout.
    fn checkout() -> Option<std::path::PathBuf> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        if root.join(LIVE_FILES).is_file() {
            return Some(root);
        }
        use std::io::Write as _;
        // Straight to stderr: libtest hides what a passed test prints.
        let _ = writeln!(
            std::io::stderr(),
            "skipped: no checkout {LIVE_FILES} beside this build"
        );
        None
    }

    #[test]
    fn checkout_catalog_loads_with_unique_valid_settings() {
        let Some(root) = checkout() else { return };
        let settings = load(&root).unwrap();
        assert!(settings.len() >= 30, "catalog shrank to {}", settings.len());
    }

    #[test]
    fn every_live_setting_is_described_or_excluded_with_a_reason() {
        let Some(root) = checkout() else { return };
        let missing = uncovered(&root).unwrap();
        assert!(
            missing.is_empty(),
            "A live file path: give it an owner or an excluded_files reason in config/configuration/settings-catalog.json, or drop it from live-files.json if the file was renamed or deleted. A value pointer: describe it in the owner's *.settings.json or exclude it with a reason. Uncovered: {missing:?}"
        );
    }

    /// A fixture checkout with one optional tier setting: absent on one tier it still loads, and once a save adds it
    /// the completeness check counts it as described. A required setting absent from the file is still refused.
    #[test]
    fn an_optional_setting_loads_when_absent_and_counts_as_described_once_saved() {
        let root = tempfile::tempdir().unwrap();
        let write = |path: &str, value: Value| {
            let file = root.path().join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, serde_json::to_vec(&value).unwrap()).unwrap();
        };
        write(
            INDEX,
            json!({"owners": [{"config": "config/p/policy.json",
            "descriptors": "config/p/policy.settings.json"}], "excluded_files": {}}),
        );
        write(LIVE_FILES, json!({"files": ["config/p/policy.json"]}));
        let setting = |optional: bool| {
            json!({"settings": [{"id": "p.cap", "description": "Cap.",
            "type": "boolean", "pointer": "/tiers/{tier}/cap", "parameters": {"tier": ["plus", "free"]},
            "layers": ["app"], "examples": ["more"], "optional": optional}], "excluded": {}})
        };
        write("config/p/policy.settings.json", setting(true));
        write(
            "config/p/policy.json",
            json!({"tiers": {"plus": {}, "free": {}}}),
        );
        assert_eq!(
            load(root.path()).unwrap().len(),
            1,
            "absent on every tier still loads"
        );
        assert!(uncovered(root.path()).unwrap().is_empty());
        // A live save adds the value on one tier: it is described, so the completeness check stays clean.
        write(
            "config/p/policy.json",
            json!({"tiers": {"plus": {}, "free": {"cap": false}}}),
        );
        assert_eq!(load(root.path()).unwrap().len(), 1);
        assert!(uncovered(root.path()).unwrap().is_empty());
        write("config/p/policy.settings.json", setting(false));
        assert!(
            load(root.path()).is_err(),
            "a required setting absent on plus is refused"
        );
    }

    #[test]
    fn every_excluded_file_is_still_a_live_file() {
        let Some(root) = checkout() else { return };
        let stale = stale_exclusions(&root).unwrap();
        assert!(
            stale.is_empty(),
            "Remove these excluded_files entries from config/configuration/settings-catalog.json; live-files.json no longer lists them: {stale:?}"
        );
    }

    #[test]
    fn every_web_config_header_names_an_existing_file() {
        let Some(root) = checkout() else { return };
        fn walk(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with('.') || name == "node_modules" {
                    continue;
                }
                if path.is_dir() {
                    walk(&path, found);
                } else if [".js", ".mjs", ".cjs", ".css", ".html"]
                    .iter()
                    .any(|ext| name.ends_with(ext))
                {
                    found.push(path);
                }
            }
        }
        let mut files = Vec::new();
        walk(&root.join("web"), &mut files);
        let mut missing = Vec::new();
        for file in files {
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            for (at, _) in text.match_indices("Config: config/") {
                let named: String = text[at + "Config: ".len()..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || "_./-".contains(*c))
                    .collect();
                let named = named.trim_end_matches('.');
                if named.ends_with(".json") && !root.join(named).is_file() {
                    missing.push(format!(
                        "{} -> {named}",
                        file.strip_prefix(&root).unwrap_or(&file).display()
                    ));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "Point these Config: headers at the current config file or drop them: {missing:?}"
        );
    }

    #[test]
    fn patterns_match_whole_segments() {
        assert!(matches("/tiers/*/tools/**", "/tiers/basic/tools/shell"));
        assert!(matches("/a/**", "/a/b/c"));
        assert!(matches("/a/*", "/a/b"));
        assert!(!matches("/a/*", "/a/b/c"));
        assert!(!matches("/a/b", "/a/bc"));
        assert!(!matches("/tiers/*/tools/**", "/tier_names/basic"));
    }

    #[test]
    fn descriptors_reject_wrong_types_unknown_fields_and_unbound_parameters() {
        let config = json!({"chat":{"size":17,"mode":"auto"},"tiers":{"free":{"cap":2}}});
        let components = BTreeMap::new();
        let base = json!({"id":"x","description":"Size.","type":"number","pointer":"/chat/size",
            "layers":["app"],"examples":["bigger"]});
        assert_eq!(
            validate(&base, Some(&config), None, &components).unwrap(),
            "x"
        );
        let mut wrong = base.clone();
        wrong["type"] = json!("boolean");
        assert!(validate(&wrong, Some(&config), None, &components).is_err());
        let mut unknown = base.clone();
        unknown["default"] = json!(17);
        assert!(validate(&unknown, Some(&config), None, &components).is_err());
        let mut missing = base.clone();
        missing["pointer"] = json!("/chat/absent");
        assert!(validate(&missing, Some(&config), None, &components).is_err());
        let mut optional = missing.clone();
        optional["optional"] = json!(true);
        assert!(validate(&optional, Some(&config), None, &components).is_ok());
        let mut optional_saved = base.clone();
        optional_saved["optional"] = json!(true);
        assert!(validate(&optional_saved, Some(&config), None, &components).is_ok());
        optional_saved["type"] = json!("boolean");
        assert!(validate(&optional_saved, Some(&config), None, &components).is_err());
        let mut no_app = base.clone();
        no_app["layers"] = json!(["user"]);
        assert!(validate(&no_app, Some(&config), None, &components).is_err());
        assert!(validate(&no_app, None, None, &components).is_ok());
        let tier = json!({"id":"t","description":"Cap.","type":"integer","pointer":"/tiers/{tier}/cap",
            "parameters":{"tier":["free"]},"layers":["app"],"examples":["more"]});
        assert!(validate(&tier, Some(&config), None, &components).is_ok());
        let mut unbound = tier.clone();
        unbound.as_object_mut().unwrap().remove("parameters");
        assert!(validate(&unbound, Some(&config), None, &components).is_err());
        let mut enum_without_values = base.clone();
        enum_without_values["type"] = json!("enum");
        enum_without_values["pointer"] = json!("/chat/mode");
        assert!(validate(&enum_without_values, Some(&config), None, &components).is_err());
    }

    #[test]
    fn web_descriptors_name_a_component_key_an_agent_may_override() {
        let components = BTreeMap::from([
            (
                "composer".to_owned(),
                vec!["surface".to_owned(), "motion".to_owned()],
            ),
            ("bubble.user".to_owned(), vec!["user".to_owned()]),
        ]);
        fn web<'a>(
            descriptor: &'a Value,
            components: &BTreeMap<String, Vec<String>>,
        ) -> Result<&'a str> {
            validate(descriptor, None, Some("agent_web_overlay"), components)
        }
        let base = json!({"id":"web.composer.fill","description":"Fill.","type":"colour",
            "pointer":"/components/composer/{layer}/surface/fill",
            "overlay_pointer":"/composer/{layer}/surface/fill",
            "parameters":{"layer":["common","desktop","mobile","widget"]},
            "layers":["agent"],"examples":["blue message box"]});
        assert_eq!(web(&base, &components).unwrap(), "web.composer.fill");
        let mut unknown_component = base.clone();
        unknown_component["pointer"] = json!("/components/nope/{layer}/surface/fill");
        unknown_component["overlay_pointer"] = json!("/nope/{layer}/surface/fill");
        assert!(web(&unknown_component, &components).is_err());
        let mut layout_key = base.clone();
        layout_key["pointer"] = json!("/components/composer/{layer}/rows/fill");
        layout_key["overlay_pointer"] = json!("/composer/{layer}/rows/fill");
        assert!(web(&layout_key, &components).is_err());
        let mut mismatched = base.clone();
        mismatched["pointer"] = json!("/components/composer/{layer}/surface/fill/{other}");
        assert!(web(&mismatched, &components).is_err());
        let mut no_overlay = base.clone();
        no_overlay
            .as_object_mut()
            .unwrap()
            .remove("overlay_pointer");
        assert!(web(&no_overlay, &components).is_err());
        let mut wrong_layer = base.clone();
        wrong_layer["parameters"] = json!({"layer":["common","tablet"]});
        assert!(web(&wrong_layer, &components).is_err());
        let mut app_layer = base.clone();
        app_layer["layers"] = json!(["app"]);
        assert!(web(&app_layer, &components).is_err());
        let whole = json!({"id":"web.look","description":"Look.","type":"enum","enum":["glass","default"],
            "whole_document":true,"layers":["agent"],"examples":["glass look"]});
        assert_eq!(web(&whole, &components).unwrap(), "web.look");
        let mut pointerless_whole = whole.clone();
        pointerless_whole["overlay_pointer"] = json!("/composer/{layer}/surface/fill");
        assert!(web(&pointerless_whole, &components).is_err());
    }
}
