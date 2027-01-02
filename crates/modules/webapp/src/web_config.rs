//! Per-agent appearance of the web chat: the component registry, the keyed merge, strict
//! validation of an agent's overlay and the resolved documents the browser reads.
//!
//! Pure: no storage, no authorization, no files read here except in [`load_live`]. The chat
//! module stores and fences the overlay; the root adapter serves the result. Spec:
//! `docs/web-chat-config.md`.
//!
//! The base the functions take is `{"files": {<name>: <file JSON>}, "styles": {<recipes>}}`,
//! built by [`base_from_files`]. Each file under `config/web/chat/` may carry a `components`
//! block (`{"composer": ["surface", "motion"]}`) naming the components it owns and which of its
//! keys an agent may override. An overlay is `{"styles": {...}, "<component>": {"<layer>":
//! {<keys>}}}` with layer one of `common`, `desktop`, `mobile`, `widget`.
//!
//! Merge order is app base (`common` then profile) then agent (`common` then profile). In an
//! overlay `{"$none": true}` means "paint nothing" and resolves to JSON null; a stored patch
//! cannot hold a bare null because a merge patch uses null to delete a key.
use crate::chat_images::link_ok;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// The layers a base file and an overlay entry may use.
pub const LAYERS: [&str; 4] = ["common", "desktop", "mobile", "widget"];
/// The mounts a browser asks for.
pub const PROFILES: [&str; 3] = ["desktop", "mobile", "widget"];
/// Replace `null` in an overlay with this marker object to paint nothing for a key.
pub const NONE_KEY: &str = "$none";

const TONES: [&str; 8] = webagent_configuration::catalog::COLOUR_TONES;
const INK_WORDS: [&str; 3] = ["inherit", "auto", "theme"];
const BORDERS: [&str; 3] = ["line", "hairline", "strong"];
const BORDER_TONES: [&str; 4] = ["muted", "accent", "danger", "success"];
const BORDER_STYLES: [&str; 4] = ["solid", "dashed", "dotted", "double"];
const HIGHLIGHTS: [&str; 2] = ["top", "inner"];
/// Most shadows one surface may stack (a hard offset, a soft drop and a ring, plus one spare).
const MAX_SHADOWS: usize = 4;
/// How a background image fills its element, and where it sits.
const IMAGE_FITS: [&str; 4] = ["cover", "contain", "stretch", "tile"];
const IMAGE_POSITIONS: [&str; 9] = [
    "center",
    "top",
    "bottom",
    "left",
    "right",
    "top-left",
    "top-right",
    "bottom-left",
    "bottom-right",
];
const SURFACE_KEYS: [&str; 19] = [
    "style",
    "fill",
    "fill_alpha",
    "image",
    "border",
    "border_tone",
    "border_width_px",
    "border_style",
    "elevation",
    "highlight",
    "bevel_px",
    "backdrop",
    "ink",
    "radius_px",
    "padding_px",
    "height_px",
    "margin_px",
    "shadows",
    "outline",
];
/// Non-surface keys whose value is a colour (`colour`: a bubble accent line) and gets the exact colour grammar.
const COLOUR_LEAVES: [&str; 4] = ["background", "accent", "colour", "placeholder_tone"];
/// Font keys the chat theme may name; must match `config/web/fonts.json`.
const FONT_KEYS: [&str; 18] = [
    "system",
    "inter",
    "serif",
    "rounded",
    "mono",
    "fraunces",
    "dm-serif-display",
    "instrument-serif",
    "dm-sans",
    "lexend",
    "nunito",
    "space-grotesk",
    "archivo",
    "bricolage-grotesque",
    "ibm-plex-sans",
    "ibm-plex-mono",
    "libre-baskerville",
    "courier-prime",
];
/// The surface keys the website widget's button, badge, corner buttons and messages paint
/// (`web/chat/widget/launcher-look.js` runs on other websites, without the chat's styles).
const LAUNCHER_SURFACE_KEYS: [&str; 10] = [
    "fill",
    "fill_alpha",
    "ink",
    "border_width_px",
    "border_style",
    "border_tone",
    "radius_px",
    "padding_px",
    "shadows",
    "outline",
];
/// The button's own numbers and what each may be.
const LAUNCHER_NUMBERS: [(&str, f64, f64); 7] = [
    ("size_px", 36.0, 120.0),
    ("icon_size_px", 10.0, 96.0),
    ("offset_x_px", 0.0, 200.0),
    ("offset_y_px", 0.0, 200.0),
    ("label_size_px", 8.0, 32.0),
    ("label_weight", 100.0, 900.0),
    ("label_gap_px", 0.0, 40.0),
];
/// Most picture layers one button may stack; the words match `MOTIONS` in `launcher-look.js`.
const MAX_ART_LAYERS: usize = 12;
const ART_IDLE: [&str; 7] = [
    "none", "spin", "wobble", "blink", "pulse", "float", "cursor",
];
const ART_POINTER: [&str; 4] = ["none", "look", "turn", "tilt"];
const ART_NEWS: [&str; 12] = [
    "none", "bounce", "shake", "spin", "lift", "rise", "pop", "snip", "flash", "ripple", "print",
    "flip",
];
const MAX_STRING_CHARS: usize = 200;
const MAX_STYLES: usize = 16;
const MAX_ARRAY_ITEMS: usize = 64;
const MAX_PLAIN_NUMBER: f64 = 100_000.0;
/// WCAG AA for normal text; below this in either theme is warned, never refused.
const MIN_CONTRAST: f64 = 4.5;

/// A rule an overlay or base broke, worded for the person editing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invalid(String);

impl Invalid {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Invalid {}

type Check<T> = Result<T, Invalid>;

/// One component a base file owns and the keys of its layer blocks an agent may override.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component {
    pub file: String,
    pub keys: Vec<String>,
}

/// The documents a request resolved from, and a digest of every byte they came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Loaded {
    pub base: Value,
    pub digest: String,
}

/// One resolved file: the flat document for a profile, and the control ids the overlay named
/// that the file does not have (dropped, for the caller to log once).
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub document: Value,
    pub dropped: Vec<String>,
}

/// Build the base value from parsed files (`name` is the file name, e.g. `chat-footer.json`).
pub fn base_from_files(files: BTreeMap<String, Value>, styles: Value) -> Value {
    json!({"files": files, "styles": styles})
}

fn files(base: &Value) -> Option<&Map<String, Value>> {
    base.get("files").and_then(Value::as_object)
}

fn shared_styles(base: &Value) -> Option<&Map<String, Value>> {
    base.get("styles").and_then(Value::as_object)
}

/// The components each file declares; a name may belong to one file only.
pub fn registry(base: &Value) -> Check<BTreeMap<String, Component>> {
    let mut found = BTreeMap::new();
    for (file, document) in files(base).into_iter().flatten() {
        let Some(declared) = document.get("components") else {
            continue;
        };
        let declared = declared
            .as_object()
            .ok_or_else(|| Invalid::new(format!("{file}: components must be an object")))?;
        for (name, keys) in declared {
            let keys = keys
                .as_array()
                .and_then(|keys| {
                    keys.iter()
                        .map(|key| key.as_str().map(str::to_owned))
                        .collect::<Option<Vec<_>>>()
                })
                .ok_or_else(|| Invalid::new(format!("{file}: component {name} needs key names")))?;
            let component = Component {
                file: file.clone(),
                keys,
            };
            if found.insert(name.clone(), component).is_some() {
                return Err(Invalid::new(format!("Component {name} is declared twice")));
            }
        }
    }
    Ok(found)
}

fn is_none(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|map| map.len() == 1 && map.get(NONE_KEY) == Some(&Value::Bool(true)))
}

/// Replace every `$none` marker with null.
fn clean(value: &Value) -> Value {
    if is_none(value) {
        return Value::Null;
    }
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), clean(value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(clean).collect()),
        other => other.clone(),
    }
}

fn item_id(value: &Value) -> Option<&str> {
    value.get("id").and_then(Value::as_str)
}

fn keyed(items: &[Value]) -> bool {
    !items.is_empty() && items.iter().all(|item| item_id(item).is_some())
}

fn removed(value: &Value) -> bool {
    value.get("removed") == Some(&Value::Bool(true))
}

/// Base over base (profile over common): objects merge key by key, a list whose items all carry
/// an `id` merges item by item, any other list or scalar replaces, null is kept as a value.
pub fn merge(base: &Value, overlay: &Value) -> Value {
    merge_layer(base, overlay, false)
}

fn merge_layer(base: &Value, overlay: &Value, agent: bool) -> Value {
    if is_none(overlay) {
        return Value::Null;
    }
    match (base, overlay) {
        (Value::Object(base), Value::Object(overlay)) => {
            let mut merged = base.clone();
            for (key, value) in overlay {
                let next = match base.get(key) {
                    Some(inherited) => {
                        let mut next = merge_layer(inherited, value, agent);
                        // A layout the agent replaced never hides a control the app has, unless
                        // the file lets an agent's rows drop controls (`rows_may_drop`: the header);
                        // then only the ones its `rows_keep` names come back.
                        let free = base.get("rows_may_drop") == Some(&Value::Bool(true));
                        if agent && key == "rows" {
                            if !free {
                                append_missing(inherited, &mut next);
                            } else if let Some(kept) = base.get("rows_keep") {
                                return_kept(kept, &mut next);
                            }
                        }
                        next
                    }
                    None => clean(value),
                };
                merged.insert(key.clone(), next);
            }
            Value::Object(merged)
        }
        (Value::Array(base), Value::Array(overlay)) if keyed(base) && keyed(overlay) => {
            Value::Array(merge_keyed(base, overlay, agent))
        }
        _ => clean(overlay),
    }
}

fn merge_keyed(base: &[Value], overlay: &[Value], agent: bool) -> Vec<Value> {
    let mut merged = Vec::with_capacity(base.len() + overlay.len());
    for item in base {
        match overlay.iter().find(|next| item_id(next) == item_id(item)) {
            Some(next) if removed(next) => {}
            Some(next) => {
                let mut next = next.clone();
                if let Some(map) = next.as_object_mut() {
                    map.remove("removed");
                }
                merged.push(merge_layer(item, &next, agent));
            }
            None => merged.push(item.clone()),
        }
    }
    for next in overlay {
        if !removed(next) && !base.iter().any(|item| item_id(item) == item_id(next)) {
            merged.push(clean(next));
        }
    }
    merged
}

/// Control ids named anywhere in row cells (`left`, `center`, `right`).
fn row_ids(rows: &Value, found: &mut BTreeSet<String>) {
    match rows {
        Value::Array(items) => items.iter().for_each(|item| row_ids(item, found)),
        Value::Object(map) => {
            for (key, value) in map {
                if matches!(key.as_str(), "left" | "center" | "right") {
                    found.extend(
                        value
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|id| id.as_str().map(str::to_owned)),
                    );
                } else {
                    row_ids(value, found);
                }
            }
        }
        _ => {}
    }
}

/// Add the control ids that `before` laid out and `after` lost to the last row's right cell.
fn append_missing(before: &Value, after: &mut Value) {
    let (mut had, mut has) = (BTreeSet::new(), BTreeSet::new());
    row_ids(before, &mut had);
    row_ids(after, &mut has);
    let lost: Vec<Value> = had.difference(&has).map(|id| json!(id)).collect();
    if lost.is_empty() {
        return;
    }
    let last = match after {
        Value::Array(rows) => rows.last_mut(),
        Value::Object(rows) => rows
            .iter_mut()
            .max_by_key(|(key, _)| key.parse::<u64>().unwrap_or(0))
            .map(|(_, row)| row),
        _ => None,
    };
    if let Some(row) = last.and_then(Value::as_object_mut) {
        let cell = row.entry("right").or_insert_with(|| json!([]));
        if let Some(cell) = cell.as_array_mut() {
            cell.extend(lost);
        }
    }
}

/// Put the controls `kept` names that `rows` lost back in the second row's right cell, adding the
/// rows when they are missing.
fn return_kept(kept: &Value, rows: &mut Value) {
    let mut has = BTreeSet::new();
    row_ids(rows, &mut has);
    let lost: Vec<Value> = kept
        .as_array()
        .into_iter()
        .flatten()
        .filter(|id| id.as_str().is_some_and(|id| !has.contains(id)))
        .cloned()
        .collect();
    if lost.is_empty() {
        return;
    }
    if !rows.is_array() {
        *rows = json!([]);
    }
    let Some(rows) = rows.as_array_mut() else {
        return;
    };
    while rows.len() < 2 {
        rows.push(json!({"left": [], "center": [], "right": []}));
    }
    if let Some(row) = rows[1].as_object_mut() {
        let cell = row.entry("right").or_insert_with(|| json!([]));
        if let Some(cell) = cell.as_array_mut() {
            cell.extend(lost);
        }
    }
}

/// One layer block of a base file; absent or not an object reads as empty.
fn layer(document: &Value, name: &str) -> Value {
    document
        .get(name)
        .filter(|block| block.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}))
}

/// Control ids a base file knows: every `controls` key and every id placed in a row.
fn known_controls(document: &Value) -> BTreeSet<String> {
    fn walk(value: &Value, found: &mut BTreeSet<String>) {
        let Value::Object(map) = value else { return };
        for (key, value) in map {
            match key.as_str() {
                "controls" => found.extend(
                    value
                        .as_object()
                        .into_iter()
                        .flatten()
                        .map(|(id, _)| id.clone()),
                ),
                "rows" => row_ids(value, found),
                _ => walk(value, found),
            }
        }
    }
    let mut found = BTreeSet::new();
    for name in LAYERS {
        walk(&layer(document, name), &mut found);
    }
    found
}

fn profile_checked(profile: &str) -> Check<()> {
    if PROFILES.contains(&profile) {
        Ok(())
    } else {
        Err(Invalid::new("profile must be desktop, mobile or widget"))
    }
}

/// Apply one overlay entry's layer to `flat`, restricted to the component's keys.
fn apply_entry(
    flat: &mut Value,
    name: &str,
    component: &Component,
    part: &Map<String, Value>,
    known: &BTreeSet<String>,
    dropped: &mut Vec<String>,
) {
    let mut picked = Map::new();
    for key in &component.keys {
        if let Some(value) = part.get(key) {
            picked.insert(key.clone(), value.clone());
        }
    }
    if let Some(Value::Object(controls)) = picked.get_mut("controls") {
        controls.retain(|id, _| {
            let keep = known.contains(id);
            if !keep {
                dropped.push(format!("{name}.controls.{id}"));
            }
            keep
        });
    }
    *flat = merge_layer(flat, &Value::Object(picked), true);
}

/// `file` for one profile: base common, then profile, then the agent's entries for the
/// components that file owns. `None` when the base has no such file.
pub fn resolve_file(
    base: &Value,
    file: &str,
    profile: &str,
    overlay: &Value,
) -> Check<Option<Resolved>> {
    profile_checked(profile)?;
    let Some(document) = files(base).and_then(|files| files.get(file)) else {
        return Ok(None);
    };
    let mut flat = merge(&layer(document, "common"), &layer(document, profile));
    let (known, mut dropped) = (known_controls(document), Vec::new());
    for (name, component) in registry(base)? {
        if component.file != file {
            continue;
        }
        let Some(entry) = overlay.get(&name).and_then(Value::as_object) else {
            continue;
        };
        for layer_name in ["common", profile] {
            if let Some(part) = entry.get(layer_name).and_then(Value::as_object) {
                apply_entry(&mut flat, &name, &component, part, &known, &mut dropped);
            }
        }
    }
    if let (Some(styles), Some(map)) = (
        overlay
            .get("styles")
            .filter(|styles| styles.as_object().is_some_and(|map| !map.is_empty())),
        flat.as_object_mut(),
    ) {
        map.insert("styles".into(), clean(styles));
    }
    Ok(Some(Resolved {
        document: flat,
        dropped,
    }))
}

/// Most characters of a description the header's line shows, as in `agent-details.js`.
const LINE_CHARS: usize = 160;

/// The line of `description` that a resolved `chat-header.json` shows on the page: its first line with
/// words. `None` where the header has no agent's details, has their description off or has a line
/// of its own in its place.
pub fn described_line(header: &Value, description: &str) -> Option<String> {
    let placed = header["rows"].as_array()?.iter().any(|row| {
        ["left", "center", "right"].iter().any(|cell| {
            row[*cell]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|id| id == "agent-details"))
        })
    });
    let own = &header["controls"]["agent-details"];
    let replaced = own["subtitle"]
        .as_str()
        .is_some_and(|text| !text.trim().is_empty());
    if !placed || own["description"] == false || replaced {
        return None;
    }
    let line = description
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    Some(line.chars().take(LINE_CHARS).collect())
}

fn pick(document: &Value, keys: &[String]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|key| Some((key.clone(), document.get(key)?.clone())))
            .collect(),
    )
}

/// What an editor shows: for each component and layer, the values its keys resolve to, and the
/// shared recipes with the agent's own on top.
pub fn effective(base: &Value, overlay: &Value) -> Value {
    let overlay = if check(base, overlay).is_ok() {
        overlay.clone()
    } else {
        json!({})
    };
    let mut components = Map::new();
    for (name, component) in registry(base).unwrap_or_default() {
        let mut layers = Map::new();
        for layer_name in LAYERS {
            let resolved = if layer_name == "common" {
                resolve_common(base, &component.file, &overlay, &name)
            } else {
                resolve_file(base, &component.file, layer_name, &overlay)
                    .ok()
                    .flatten()
                    .map(|resolved| resolved.document)
            };
            layers.insert(
                layer_name.into(),
                pick(&resolved.unwrap_or(Value::Null), &component.keys),
            );
        }
        components.insert(name, Value::Object(layers));
    }
    let mut styles = shared_styles(base).cloned().unwrap_or_default();
    for (name, recipe) in overlay
        .get("styles")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        styles.insert(name.clone(), clean(recipe));
    }
    json!({"components": components, "styles": styles})
}

/// The common layer alone, with the agent's common entries on top.
fn resolve_common(base: &Value, file: &str, overlay: &Value, name: &str) -> Option<Value> {
    let document = files(base)?.get(file)?;
    let mut flat = layer(document, "common");
    let registry = registry(base).ok()?;
    let component = registry.get(name)?;
    if let Some(part) = overlay
        .get(name)
        .and_then(|entry| entry.get("common"))
        .and_then(Value::as_object)
    {
        apply_entry(
            &mut flat,
            name,
            component,
            part,
            &known_controls(document),
            &mut Vec::new(),
        );
    }
    Some(flat)
}

// ---------------------------------------------------------------- validation

struct Context<'a> {
    base: &'a Value,
    /// Style names a surface may name: the shared recipes and the overlay's own.
    styles: BTreeSet<String>,
}

fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "true or false",
        Value::Number(_) => "a number",
        Value::String(_) => "text",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

/// Check an overlay against the current base. `Ok` carries contrast warnings (a poor result in
/// either theme is reported, never refused).
pub fn validate(base: &Value, overlay: &Value) -> Check<Vec<String>> {
    check(base, overlay)?;
    Ok(contrast_warnings(base, overlay))
}

/// The refusals of [`validate`] without the contrast warnings.
pub fn check(base: &Value, overlay: &Value) -> Check<()> {
    let overlay_map = overlay
        .as_object()
        .ok_or_else(|| Invalid::new("Overlay must be an object"))?;
    let registry = registry(base)?;
    let mut context = Context {
        base,
        styles: shared_styles(base)
            .into_iter()
            .flatten()
            .map(|(name, _)| name.clone())
            .collect(),
    };
    if let Some(styles) = overlay_map.get("styles") {
        context.styles.extend(check_styles(styles)?);
    }
    for (name, entry) in overlay_map {
        if name == "styles" {
            continue;
        }
        let component = registry
            .get(name)
            .ok_or_else(|| Invalid::new(format!("Unknown component {}", shown(name))))?;
        check_component(&context, name, component, entry)?;
    }
    Ok(())
}

/// A name from untrusted input, bounded and without control characters.
fn shown(text: &str) -> String {
    let clipped: String = text.chars().filter(|c| !c.is_control()).take(40).collect();
    format!("'{clipped}'")
}

fn check_styles(styles: &Value) -> Check<Vec<String>> {
    let map = styles
        .as_object()
        .ok_or_else(|| Invalid::new("styles must be an object"))?;
    if map.len() > MAX_STYLES {
        return Err(Invalid::new(format!("At most {MAX_STYLES} styles")));
    }
    let context = Context {
        base: &Value::Null,
        styles: BTreeSet::new(),
    };
    let mut names = Vec::new();
    for (name, recipe) in map {
        let valid_name = name.len() <= 40
            && name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !valid_name {
            return Err(Invalid::new(format!(
                "Style name {} must be lowercase letters, digits and underscores",
                shown(name)
            )));
        }
        let recipe = recipe
            .as_object()
            .ok_or_else(|| Invalid::new(format!("styles.{name} must be an object")))?;
        if recipe.contains_key("style") {
            return Err(Invalid::new(format!(
                "styles.{name} cannot name another style"
            )));
        }
        check_surface(&context, &format!("styles.{name}"), recipe)?;
        names.push(name.clone());
    }
    Ok(names)
}

fn check_component(
    context: &Context<'_>,
    name: &str,
    component: &Component,
    entry: &Value,
) -> Check<()> {
    let entry = entry
        .as_object()
        .ok_or_else(|| Invalid::new(format!("{name} must be an object of layers")))?;
    let document = files(context.base).and_then(|files| files.get(&component.file));
    let known = document.map(known_controls).unwrap_or_default();
    for (layer_name, part) in entry {
        if !LAYERS.contains(&layer_name.as_str()) {
            return Err(Invalid::new(format!(
                "{name}: layer must be common, desktop, mobile or widget, not {}",
                shown(layer_name)
            )));
        }
        let part = part
            .as_object()
            .ok_or_else(|| Invalid::new(format!("{name}.{layer_name} must be an object")))?;
        let inherited = document.map(|document| {
            if layer_name == "common" {
                layer(document, "common")
            } else {
                merge(&layer(document, "common"), &layer(document, layer_name))
            }
        });
        for (key, value) in part {
            if !component.keys.contains(key) {
                return Err(Invalid::new(format!(
                    "{name} cannot override {}; it may override {}",
                    shown(key),
                    component.keys.join(", ")
                )));
            }
            let inherited = inherited.as_ref().and_then(|inherited| inherited.get(key));
            if name == "theme" && key == "theme" {
                check_theme(&format!("{name}.{layer_name}.{key}"), value)?;
                continue;
            }
            if name == "appearance" && key == "appearance" {
                check_appearance(
                    &format!("{name}.{layer_name}.{key}"),
                    value,
                    layer_name == "common",
                )?;
                continue;
            }
            if key == "rows" {
                check_rows(context, &format!("{name}.{layer_name}.{key}"), value)?;
                continue;
            }
            if matches!(key.as_str(), "idle" | "compact" | "primary") {
                check_stage(context, &format!("{name}.{layer_name}.{key}"), value)?;
                continue;
            }
            check_value(
                context,
                &format!("{name}.{layer_name}.{key}"),
                key,
                inherited,
                value,
                &known,
            )?;
        }
    }
    Ok(())
}

/// Validate the `theme` component block (colour/ink/brand/strength/font).
fn check_theme(path: &str, value: &Value) -> Check<()> {
    if value.is_null() {
        return Ok(());
    }
    let obj = value
        .as_object()
        .ok_or_else(|| Invalid::new(format!("{path} must be an object")))?;
    for (key, val) in obj {
        let at = format!("{path}.{key}");
        match key.as_str() {
            "colour" | "ink" | "brand" => {
                if val.is_null() {
                    continue;
                }
                check_colour(&at, val, key == "ink")?;
            }
            "strength" => {
                if val.is_null() {
                    continue;
                }
                let so = val
                    .as_object()
                    .ok_or_else(|| Invalid::new(format!("{at} must be an object")))?;
                for (sk, sv) in so {
                    let sat = format!("{at}.{sk}");
                    match sk.as_str() {
                        "lift" | "tint" | "border" | "muted" => {
                            if sv.is_null() {
                                continue;
                            }
                            number_between(&sat, sv, 0.0, 60.0)?;
                        }
                        _ => return Err(Invalid::new(format!("{sat} is not a strength setting"))),
                    }
                }
            }
            "font" => {
                if val.is_null() {
                    continue;
                }
                let fo = val
                    .as_object()
                    .ok_or_else(|| Invalid::new(format!("{at} must be an object")))?;
                for (fk, fv) in fo {
                    let fat = format!("{at}.{fk}");
                    match fk.as_str() {
                        "family" | "mono" => {
                            if fv.is_null() {
                                continue;
                            }
                            let text = fv
                                .as_str()
                                .ok_or_else(|| Invalid::new(format!("{fat} must be a string")))?;
                            if !FONT_KEYS.contains(&text) {
                                return Err(Invalid::new(format!(
                                    "{fat} must be one of {}",
                                    FONT_KEYS.join(", ")
                                )));
                            }
                        }
                        "scale" => {
                            if fv.is_null() {
                                continue;
                            }
                            number_between(&fat, fv, 0.8, 1.4)?;
                        }
                        _ => return Err(Invalid::new(format!("{fat} is not a font setting"))),
                    }
                }
            }
            _ => {
                return Err(Invalid::new(format!("{at} is not a theme setting")));
            }
        }
    }
    Ok(())
}

/// The appearance groups (docs/web-chat-config.md, "Grouped appearance").
const APPEARANCE_GROUPS: [&str; 4] = ["composer", "composer_controls", "misc", "messages"];
const APPEARANCE_BORDERS: [&str; 4] = ["none", "hairline", "line", "strong"];

fn object_at<'a>(path: &str, value: &'a Value) -> Check<&'a Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| Invalid::new(format!("{path} must be an object")))
}

/// Validate the grouped `appearance` block. Outside `common` only shape keys may change.
fn check_appearance(path: &str, value: &Value, common: bool) -> Check<()> {
    if value.is_null() || is_none(value) {
        return Ok(());
    }
    for (key, val) in object_at(path, value)? {
        let at = format!("{path}.{key}");
        if key == "theme" {
            check_appearance_theme(&at, val, common)?;
        } else if key == "messages" {
            for (side, part) in object_at(&at, val)? {
                if side != "agent" && side != "user" {
                    return Err(Invalid::new(format!("{at}.{side} is not agent or user")));
                }
                check_appearance_group(&format!("{at}.{side}"), part, common, false)?;
            }
        } else if APPEARANCE_GROUPS.contains(&key.as_str()) {
            check_appearance_group(&at, val, common, key == "composer_controls")?;
        } else {
            return Err(Invalid::new(format!(
                "{at} is not an appearance group; use theme, {}",
                APPEARANCE_GROUPS.join(", ")
            )));
        }
    }
    Ok(())
}

fn check_appearance_theme(path: &str, value: &Value, common: bool) -> Check<()> {
    for (key, val) in object_at(path, value)? {
        let at = format!("{path}.{key}");
        if val.is_null() {
            continue;
        }
        if !common && key != "shape" {
            return Err(Invalid::new(format!(
                "{at}: only shape may differ per layout"
            )));
        }
        match key.as_str() {
            "base" | "accent" => check_colour(&at, val, false)?,
            "border_shift" => {
                number_between(&at, val, 0.0, 0.3)?;
            }
            "shape" => check_appearance_shape(&at, val, true)?,
            "font" => check_appearance_font(&at, val)?,
            "states" => {
                for (state, part) in object_at(&at, val)? {
                    let sat = format!("{at}.{state}");
                    for (k, v) in object_at(&sat, part)? {
                        let kat = format!("{sat}.{k}");
                        match (state.as_str(), k.as_str()) {
                            ("hover" | "pressed", "shift") => {
                                number_between(&kat, v, -0.3, 0.3)?;
                            }
                            ("active", "accent_mix") | ("disabled", "opacity") => {
                                number_between(&kat, v, 0.0, 1.0)?;
                            }
                            _ => return Err(Invalid::new(format!("{kat} is not a state setting"))),
                        }
                    }
                }
            }
            _ => {
                return Err(Invalid::new(format!(
                    "{at} is not an appearance theme setting"
                )))
            }
        }
    }
    Ok(())
}

fn check_appearance_group(path: &str, value: &Value, common: bool, controls: bool) -> Check<()> {
    for (key, val) in object_at(path, value)? {
        let at = format!("{path}.{key}");
        if val.is_null() || is_none(val) {
            continue;
        }
        if !common && key != "shape" {
            return Err(Invalid::new(format!(
                "{at}: only shape may differ per layout"
            )));
        }
        match key.as_str() {
            "tone" => {
                for (k, v) in object_at(&at, val)? {
                    if k != "shift" {
                        return Err(Invalid::new(format!("{at}.{k} is not a tone setting")));
                    }
                    number_between(&format!("{at}.shift"), v, -0.3, 0.3)?;
                }
            }
            "color" => check_colour(&at, val, false)?,
            "ink" => check_colour(&at, val, true)?,
            "shape" => check_appearance_shape(&at, val, false)?,
            "font" => check_appearance_font(&at, val)?,
            // misc only: the pop-up shadow list, replacing the agent card's scaled shadows.
            "shadows" if path.ends_with(".misc") => check_shadows(&at, val)?,
            // misc only: every other group has a surface of its own to put an image on.
            "image" if path.ends_with(".misc") => check_image(&at, val)?,
            "send" if controls => {
                for (k, v) in object_at(&at, val)? {
                    match k.as_str() {
                        "color" => check_colour(&format!("{at}.color"), v, false)?,
                        "ink" => check_colour(&format!("{at}.ink"), v, true)?,
                        _ => return Err(Invalid::new(format!("{at}.{k} is not a send setting"))),
                    }
                }
            }
            _ => return Err(Invalid::new(format!("{at} is not an appearance setting"))),
        }
    }
    Ok(())
}

fn check_appearance_shape(path: &str, value: &Value, theme: bool) -> Check<()> {
    for (key, val) in object_at(path, value)? {
        let at = format!("{path}.{key}");
        if val.is_null() {
            continue;
        }
        match key.as_str() {
            "radius_px" => {
                number_between(&at, val, 0.0, 64.0)?;
            }
            "elevation" => {
                let level = number_between(&at, val, 0.0, 4.0)?;
                if level.fract() != 0.0 {
                    return Err(Invalid::new(format!("{at} must be a whole number")));
                }
            }
            "blur_px" => {
                number_between(&at, val, 0.0, 64.0)?;
            }
            "border_width_px" => {
                number_between(&at, val, 0.0, 16.0)?;
            }
            "saturate" => {
                number_between(&at, val, 0.0, 4.0)?;
            }
            "fill_alpha" => {
                number_between(&at, val, 0.0, 1.0)?;
            }
            "inner_scale" if theme => {
                number_between(&at, val, 0.0, 1.0)?;
            }
            "border" => word_of(&at, val, &APPEARANCE_BORDERS)?,
            // The border colour: shaded from the fill (derived), the text colour (ink) or a colour.
            "border_tone"
                if val
                    .as_str()
                    .is_some_and(|word| word == "derived" || word == "ink") => {}
            "border_tone" => check_colour(&at, val, false)?,
            _ => return Err(Invalid::new(format!("{at} is not a shape setting"))),
        }
    }
    Ok(())
}

fn check_appearance_font(path: &str, value: &Value) -> Check<()> {
    for (key, val) in object_at(path, value)? {
        let at = format!("{path}.{key}");
        if val.is_null() {
            continue;
        }
        match key.as_str() {
            "family" => word_of(&at, val, &FONT_KEYS)?,
            "size_px" => {
                number_between(&at, val, 8.0, 40.0)?;
            }
            _ => return Err(Invalid::new(format!("{at} is not a font setting"))),
        }
    }
    Ok(())
}

fn check_value(
    context: &Context<'_>,
    path: &str,
    key: &str,
    inherited: Option<&Value>,
    value: &Value,
    known: &BTreeSet<String>,
) -> Check<()> {
    let in_launcher = path.starts_with("widget.launcher.");
    if key == "surface" {
        if is_none(value) {
            return Ok(());
        }
        let surface = value
            .as_object()
            .ok_or_else(|| Invalid::new(format!("{path} must be an object")))?;
        if let Some(unpainted) = surface
            .keys()
            .find(|key| in_launcher && !LAUNCHER_SURFACE_KEYS.contains(&key.as_str()))
        {
            return Err(Invalid::new(format!(
                "{path}.{unpainted}: the widget's button paints only {}",
                LAUNCHER_SURFACE_KEYS.join(", ")
            )));
        }
        return check_surface(context, path, surface);
    }
    if value.is_null() {
        return Err(Invalid::new(format!(
            "{path}: use {{\"{NONE_KEY}\": true}} to paint nothing"
        )));
    }
    if is_none(value) {
        return if matches!(inherited, Some(Value::Null)) {
            Ok(())
        } else {
            Err(Invalid::new(format!("{path} cannot be none")))
        };
    }
    if COLOUR_LEAVES.contains(&key) {
        return check_colour(path, value, false);
    }
    if in_launcher && key == "art" {
        return check_art(path, value);
    }
    if let Some((_, low, high)) = LAUNCHER_NUMBERS
        .iter()
        .find(|(name, _, _)| in_launcher && *name == key)
    {
        return number_between(path, value, *low, *high).map(|_| ());
    }
    // The picture behind the button's icon is a key of its own, not part of its surface.
    if key == "image" && inherited.is_some() {
        return check_image(path, value);
    }
    let Some(inherited) = inherited else {
        return Err(Invalid::new(format!(
            "{path} is not a setting an agent can change"
        )));
    };
    match (inherited, value) {
        (Value::Object(inherited), Value::Object(value)) => {
            for (child, next) in value {
                let known_here = key != "controls" || known.contains(child);
                // An id the app does not have is dropped when resolved, not refused.
                if !known_here {
                    continue;
                }
                let inner = if key == "controls" {
                    Some(&Value::Null)
                } else {
                    None
                };
                let base_child = inherited.get(child).or(inner);
                check_value(
                    context,
                    &format!("{path}.{child}"),
                    child,
                    base_child,
                    next,
                    known,
                )?;
            }
            Ok(())
        }
        (Value::Null, Value::Object(value)) => {
            // A control the rows place but `controls` does not describe: only surfaces.
            for (child, next) in value {
                check_value(
                    context,
                    &format!("{path}.{child}"),
                    child,
                    None,
                    next,
                    known,
                )?;
            }
            Ok(())
        }
        (Value::Array(_), Value::Array(items)) => {
            if items.len() > MAX_ARRAY_ITEMS {
                return Err(Invalid::new(format!("{path} has too many items")));
            }
            items.iter().try_for_each(|item| check_free(path, "", item))
        }
        (Value::String(_), Value::String(text)) => check_text(path, key, text),
        (Value::Number(_), Value::Number(_)) | (Value::Bool(_), Value::Bool(_)) => {
            check_free(path, key, value)
        }
        (Value::Null, Value::String(_) | Value::Number(_) | Value::Bool(_)) => {
            check_free(path, key, value)
        }
        _ => Err(Invalid::new(format!(
            "{path} must be {}, not {}",
            kind(inherited),
            kind(value)
        ))),
    }
}

/// A row layout: at most three rows, each with left, center and right cells listing control ids
/// and an optional surface. An id the app does not have is dropped when resolved, not refused.
/// A list of control ids, each a short lowercase name; an id the app does not have is dropped when
/// resolved, not refused.
fn check_ids(path: &str, value: &Value) -> Check<()> {
    const MAX_CELL_IDS: usize = 16;
    let ids = value
        .as_array()
        .ok_or_else(|| Invalid::new(format!("{path} must be a list of control ids")))?;
    if ids.len() > MAX_CELL_IDS {
        return Err(Invalid::new(format!("{path} has too many controls")));
    }
    for id in ids {
        let ok = id.as_str().is_some_and(|id| {
            !id.is_empty()
                && id.len() <= 40
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
        if !ok {
            return Err(Invalid::new(format!("{path} must list control ids")));
        }
    }
    Ok(())
}

/// A surface block, or the none marker.
fn check_optional_surface(context: &Context<'_>, path: &str, value: &Value) -> Check<()> {
    if is_none(value) {
        return Ok(());
    }
    let surface = value
        .as_object()
        .ok_or_else(|| Invalid::new(format!("{path} must be an object")))?;
    check_surface(context, path, surface)
}

/// One of `allowed` words.
fn check_word(path: &str, value: &Value, allowed: &[&str]) -> Check<()> {
    match value.as_str() {
        Some(word) if allowed.contains(&word) => Ok(()),
        _ => Err(Invalid::new(format!(
            "{path} must be one of {}",
            allowed.join(", ")
        ))),
    }
}

/// Numbered rows ("1" to "3"), each checked by `row`.
fn check_numbered(
    path: &str,
    value: &Value,
    mut row: impl FnMut(&str, &Value) -> Check<()>,
) -> Check<()> {
    let rows = value
        .as_object()
        .ok_or_else(|| Invalid::new(format!("{path} must be an object of numbered rows")))?;
    for (key, spec) in rows {
        if !["1", "2", "3"].contains(&key.as_str()) {
            return Err(Invalid::new(format!("{path}.{key} must be row 1, 2 or 3")));
        }
        row(&format!("{path}.{key}"), spec)?;
    }
    Ok(())
}

/// A composer stage (chat-footer.json idle, compact or primary): the bar's numbered rows of
/// left, center and right cells, the `left` / `right` side columns (numbered rows of ids, align
/// top/middle/bottom, fold) and the `above` / `below` bands (numbered rows of controls with wrap
/// and align), each with an optional surface.
fn check_stage(context: &Context<'_>, path: &str, value: &Value) -> Check<()> {
    let stage = value
        .as_object()
        .ok_or_else(|| Invalid::new(format!("{path} must be an object")))?;
    for (key, part) in stage {
        let at = format!("{path}.{key}");
        match key.as_str() {
            "rows" => check_numbered(&at, part, |row_at, row| {
                let row = row
                    .as_object()
                    .ok_or_else(|| Invalid::new(format!("{row_at} must be an object")))?;
                for (cell, ids) in row {
                    let cell_at = format!("{row_at}.{cell}");
                    match cell.as_str() {
                        "left" | "center" | "right" => check_ids(&cell_at, ids)?,
                        _ => return Err(Invalid::new(format!("{cell_at} is not a row setting"))),
                    }
                }
                Ok(())
            })?,
            "left" | "right" | "above" | "below" => {
                let side = matches!(key.as_str(), "left" | "right");
                let zone = part
                    .as_object()
                    .ok_or_else(|| Invalid::new(format!("{at} must be an object")))?;
                for (setting, item) in zone {
                    let item_at = format!("{at}.{setting}");
                    match (side, setting.as_str()) {
                        (_, "surface") => check_optional_surface(context, &item_at, item)?,
                        (true, "align") => {
                            check_word(&item_at, item, &["top", "middle", "bottom"])?
                        }
                        (true, "fold") if item.is_boolean() => {}
                        (true, "rows") => check_numbered(&item_at, item, check_ids)?,
                        (false, "rows") => check_numbered(&item_at, item, |row_at, row| {
                            let row = row.as_object().ok_or_else(|| {
                                Invalid::new(format!("{row_at} must be an object"))
                            })?;
                            for (name, field) in row {
                                let field_at = format!("{row_at}.{name}");
                                match name.as_str() {
                                    "controls" => check_ids(&field_at, field)?,
                                    "wrap" => check_word(&field_at, field, &["wrap", "scroll"])?,
                                    "align" => {
                                        check_word(&field_at, field, &["start", "center", "end"])?
                                    }
                                    "surface" => check_optional_surface(context, &field_at, field)?,
                                    _ => {
                                        return Err(Invalid::new(format!(
                                            "{field_at} is not a band row setting"
                                        )))
                                    }
                                }
                            }
                            Ok(())
                        })?,
                        _ => return Err(Invalid::new(format!("{item_at} is not a {key} setting"))),
                    }
                }
            }
            _ => return Err(Invalid::new(format!("{at} is not a stage setting"))),
        }
    }
    Ok(())
}

fn check_rows(context: &Context<'_>, path: &str, value: &Value) -> Check<()> {
    const MAX_ROWS: usize = 3;
    let rows = value
        .as_array()
        .ok_or_else(|| Invalid::new(format!("{path} must be a list of rows")))?;
    if rows.len() > MAX_ROWS {
        return Err(Invalid::new(format!(
            "{path} has more than {MAX_ROWS} rows"
        )));
    }
    for (index, row) in rows.iter().enumerate() {
        let at = format!("{path}[{index}]");
        let row = row
            .as_object()
            .ok_or_else(|| Invalid::new(format!("{at} must be an object")))?;
        for (cell, ids) in row {
            let cell_at = format!("{at}.{cell}");
            match cell.as_str() {
                "left" | "center" | "right" => check_ids(&cell_at, ids)?,
                "surface" => check_optional_surface(context, &cell_at, ids)?,
                _ => return Err(Invalid::new(format!("{cell_at} is not a row setting"))),
            }
        }
    }
    Ok(())
}

/// A scalar or nested value that has no base to compare with: bounded and free of CSS hazards.
fn check_free(path: &str, key: &str, value: &Value) -> Check<()> {
    match value {
        Value::String(text) => check_text(path, key, text),
        Value::Number(number) => number
            .as_f64()
            .filter(|n| n.is_finite() && n.abs() <= MAX_PLAIN_NUMBER)
            .map(|_| ())
            .ok_or_else(|| Invalid::new(format!("{path} is out of range"))),
        Value::Bool(_) => Ok(()),
        _ => Err(Invalid::new(format!("{path} must be a plain value"))),
    }
}

fn check_text(path: &str, key: &str, text: &str) -> Check<()> {
    let lower = text.to_ascii_lowercase();
    let hazard = [
        "url(",
        "var(",
        "expression(",
        "javascript:",
        "/*",
        "*/",
        "{",
        "}",
    ]
    .iter()
    .any(|bad| lower.contains(bad));
    if text.chars().count() > MAX_STRING_CHARS || text.chars().any(char::is_control) || hazard {
        return Err(Invalid::new(format!(
            "{path} is too long or contains characters that are not allowed"
        )));
    }
    let words: &[&str] = match key {
        "theme" => &["light", "dark"],
        "tail_at" => &["top", "bottom"],
        "font" => &FONT_KEYS,
        "mode" => &["button", "pill"],
        "shape" => &["circle", "rounded-square", "pill"],
        "position" => &[
            "left",
            "right",
            "top-left",
            "top-right",
            "bottom-left",
            "bottom-right",
        ],
        "layout" => &["floating", "panel"],
        "side" => &["left", "right"],
        "hover" => &["grow", "lift", "tilt", "none"],
        "entrance" => &["none", "pop", "slide", "fade"],
        "place" => &["above", "beside"],
        // The session shelf's views (chat-sessions.json `views`).
        "first" => &["section", "list"],
        "shown" => &["both", "section", "list"],
        "open_motion" => &[
            "none", "pop", "rise", "bounce", "spin", "unfold", "stamp", "blur", "wipe",
        ],
        "make_room" => &["push", "over"],
        "width_unit" | "height_unit" => &["px", "%"],
        _ => &[],
    };
    if !words.is_empty() && !words.contains(&text) {
        return Err(Invalid::new(format!(
            "{path} must be one of {}",
            words.join(", ")
        )));
    }
    if key == "icon"
        && !(text.len() <= 40
            && text
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
    {
        return Err(Invalid::new(format!("{path} must be a Lucide icon name")));
    }
    match key {
        "enter_behavior" if !["newline", "send", "auto"].contains(&text) => Err(Invalid::new(
            format!("{path} must be newline, send or auto"),
        )),
        "list_enter" if !["list", "send"].contains(&text) => {
            Err(Invalid::new(format!("{path} must be list or send")))
        }
        "easing" if !easing_ok(&lower) => Err(Invalid::new(format!(
            "{path} must be a CSS easing keyword or cubic-bezier(numbers)"
        ))),
        _ => Ok(()),
    }
}

fn easing_ok(text: &str) -> bool {
    let keyword = !text.is_empty() && text.chars().all(|c| c.is_ascii_lowercase() || c == '-');
    let bezier = text
        .strip_prefix("cubic-bezier(")
        .and_then(|rest| rest.strip_suffix(')'))
        .is_some_and(|inner| {
            inner
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | ' ' | '-'))
        });
    keyword || bezier
}

fn number_between(path: &str, value: &Value, low: f64, high: f64) -> Check<f64> {
    value
        .as_f64()
        .filter(|n| n.is_finite() && (low..=high).contains(n))
        .ok_or_else(|| Invalid::new(format!("{path} must be a number from {low} to {high}")))
}

fn word_of(path: &str, value: &Value, words: &[&str]) -> Check<()> {
    match value.as_str() {
        Some(word) if words.contains(&word) => Ok(()),
        _ => Err(Invalid::new(format!(
            "{path} must be one of {}",
            words.join(", ")
        ))),
    }
}

fn check_surface(context: &Context<'_>, path: &str, surface: &Map<String, Value>) -> Check<()> {
    for (key, value) in surface {
        let at = format!("{path}.{key}");
        if !SURFACE_KEYS.contains(&key.as_str()) {
            return Err(Invalid::new(format!("{at} is not a surface setting")));
        }
        if is_none(value) {
            continue;
        }
        if value.is_null() {
            return Err(Invalid::new(format!(
                "{at}: use {{\"{NONE_KEY}\": true}} to paint nothing"
            )));
        }
        match key.as_str() {
            "style" => {
                let name = value.as_str().unwrap_or_default();
                if !context.styles.contains(name) {
                    return Err(Invalid::new(format!(
                        "Unknown style {} at {at}",
                        shown(name)
                    )));
                }
            }
            "fill" => check_colour(&at, value, false)?,
            "image" => check_image(&at, value)?,
            "ink" => check_colour(&at, value, true)?,
            "border_tone" => match value.as_str() {
                Some(word) if BORDER_TONES.contains(&word) => {}
                _ => check_colour(&at, value, false)?,
            },
            "fill_alpha" => {
                number_between(&at, value, 0.0, 1.0)?;
            }
            "elevation" => {
                let level = number_between(&at, value, 0.0, 4.0)?;
                if level.fract() != 0.0 {
                    return Err(Invalid::new(format!(
                        "{at} must be a whole number from 0 to 4"
                    )));
                }
            }
            "border" => word_of(&at, value, &BORDERS)?,
            "border_style" => word_of(&at, value, &BORDER_STYLES)?,
            "border_width_px" => {
                number_between(&at, value, 0.0, 16.0)?;
            }
            "highlight" => word_of(&at, value, &HIGHLIGHTS)?,
            "bevel_px" => {
                number_between(&at, value, 0.0, 16.0)?;
            }
            // One number, or [vertical, horizontal].
            "padding_px" => match value {
                Value::Array(items) if items.len() == 2 => {
                    for item in items {
                        number_between(&at, item, 0.0, 64.0)?;
                    }
                }
                _ => {
                    number_between(&at, value, 0.0, 64.0)?;
                }
            },
            "height_px" => {
                number_between(&at, value, 0.0, 200.0)?;
            }
            // One number, "pill", or [top-left, top-right, bottom-right, bottom-left].
            "radius_px" => match value {
                Value::Array(items) if items.len() == 4 => {
                    for item in items {
                        number_between(&at, item, 0.0, 64.0)?;
                    }
                }
                _ if value.as_str() == Some("pill") => {}
                _ => {
                    number_between(&at, value, 0.0, 64.0)?;
                }
            },
            "margin_px" => match value {
                Value::Array(items) if items.len() == 4 => {
                    for item in items {
                        number_between(&at, item, 0.0, 64.0)?;
                    }
                }
                _ => {
                    number_between(&at, value, 0.0, 64.0)?;
                }
            },
            "shadows" => check_shadows(&at, value)?,
            "outline" => check_outline(&at, value)?,
            "backdrop" => {
                let backdrop = value
                    .as_object()
                    .ok_or_else(|| Invalid::new(format!("{at} must be an object")))?;
                for (inner, number) in backdrop {
                    if is_none(number) {
                        continue;
                    }
                    let (low, high) = match inner.as_str() {
                        "blur_px" => (0.0, 64.0),
                        "saturate" => (0.0, 4.0),
                        _ => {
                            return Err(Invalid::new(format!(
                                "{at}.{inner} is not a backdrop setting"
                            )))
                        }
                    };
                    number_between(&format!("{at}.{inner}"), number, low, high)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// A background image: a link to a picture this app serves (or one per theme) and how it is laid.
fn check_image(path: &str, value: &Value) -> Check<()> {
    for (key, val) in object_at(path, value)? {
        let at = format!("{path}.{key}");
        if is_none(val) {
            continue;
        }
        match key.as_str() {
            "src" => check_image_link(&at, val)?,
            "fit" => word_of(&at, val, &IMAGE_FITS)?,
            "position" => word_of(&at, val, &IMAGE_POSITIONS)?,
            "tile_px" => {
                number_between(&at, val, 8.0, 2000.0)?;
            }
            "opacity" => {
                number_between(&at, val, 0.0, 1.0)?;
            }
            _ => return Err(Invalid::new(format!("{at} is not an image setting"))),
        }
    }
    Ok(())
}

/// One link for both themes, or `{light, dark}` with "" for a theme that shows no image.
fn check_image_link(path: &str, value: &Value) -> Check<()> {
    let ok = match value {
        Value::String(link) => link_ok(link),
        Value::Object(pair) => {
            pair.len() == 2
                && ["light", "dark"].iter().all(|theme| {
                    pair.get(*theme)
                        .and_then(Value::as_str)
                        .is_some_and(|link| link.is_empty() || link_ok(link))
                })
        }
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(Invalid::new(format!(
            "{path} must be the link of an image added to this agent (/chat-images/...), or a {{light, dark}} pair of them"
        )))
    }
}

/// The button's picture layers, the first at the back: each a picture, where it sits as a share of
/// the button, and how it moves by itself, toward the pointer, near it, and when a message comes.
fn check_art(path: &str, value: &Value) -> Check<()> {
    let layers = value
        .as_array()
        .ok_or_else(|| Invalid::new(format!("{path} must be a list of picture layers")))?;
    if layers.len() > MAX_ART_LAYERS {
        return Err(Invalid::new(format!(
            "{path} has more than {MAX_ART_LAYERS} pictures"
        )));
    }
    for (index, layer) in layers.iter().enumerate() {
        let at = format!("{path}[{index}]");
        let layer = object_at(&at, layer)?;
        for (key, field) in layer {
            let here = format!("{at}.{key}");
            let (low, high) = match key.as_str() {
                "src" => {
                    check_image_link(&here, field)?;
                    continue;
                }
                "idle" => {
                    word_of(&here, field, &ART_IDLE)?;
                    continue;
                }
                "pointer" => {
                    word_of(&here, field, &ART_POINTER)?;
                    continue;
                }
                "news" => {
                    word_of(&here, field, &ART_NEWS)?;
                    continue;
                }
                "origin_pct" => {
                    let point = field.as_array().filter(|point| point.len() == 2);
                    for number in point
                        .ok_or_else(|| Invalid::new(format!("{here} must be [across, down]")))?
                    {
                        number_between(&here, number, -100.0, 200.0)?;
                    }
                    continue;
                }
                "near" => {
                    check_art_near(&here, field)?;
                    continue;
                }
                "size_pct" => (5.0, 300.0),
                "x_pct" | "y_pct" => (-150.0, 150.0),
                "opacity" => (0.0, 1.0),
                "idle_ms" => (200.0, 60_000.0),
                "news_delay_ms" => (0.0, 5000.0),
                "pointer_amount" => (-180.0, 180.0),
                _ => return Err(Invalid::new(format!("{here} is not a picture setting"))),
            };
            number_between(&here, field, low, high)?;
        }
        if !layer.contains_key("src") {
            return Err(Invalid::new(format!("{at} needs a picture (src)")));
        }
    }
    Ok(())
}

/// How a layer changes while the pointer is close to the button.
fn check_art_near(path: &str, value: &Value) -> Check<()> {
    for (key, field) in object_at(path, value)? {
        let here = format!("{path}.{key}");
        let (low, high) = match key.as_str() {
            "x_pct" | "y_pct" => (-150.0, 150.0),
            "turn_deg" => (-360.0, 360.0),
            "open_deg" => (-180.0, 180.0),
            "scale_pct" => (10.0, 400.0),
            "opacity" => (0.0, 1.0),
            _ => return Err(Invalid::new(format!("{here} is not a picture setting"))),
        };
        number_between(&here, field, low, high)?;
    }
    Ok(())
}

/// A surface's own shadow list: each entry an offset, blur, spread, colour and optional inset.
fn check_shadows(path: &str, value: &Value) -> Check<()> {
    let items = value
        .as_array()
        .ok_or_else(|| Invalid::new(format!("{path} must be a list of shadows")))?;
    if items.len() > MAX_SHADOWS {
        return Err(Invalid::new(format!(
            "{path} has more than {MAX_SHADOWS} shadows"
        )));
    }
    for (index, item) in items.iter().enumerate() {
        let at = format!("{path}[{index}]");
        let shadow = item
            .as_object()
            .ok_or_else(|| Invalid::new(format!("{at} must be an object")))?;
        for (key, field) in shadow {
            let here = format!("{at}.{key}");
            match key.as_str() {
                "x_px" | "y_px" | "spread_px" => {
                    number_between(&here, field, -64.0, 64.0)?;
                }
                "blur_px" => {
                    number_between(&here, field, 0.0, 128.0)?;
                }
                "colour" => check_colour(&here, field, false)?,
                "inset" => {
                    if !field.is_boolean() {
                        return Err(Invalid::new(format!("{here} must be true or false")));
                    }
                }
                _ => return Err(Invalid::new(format!("{here} is not a shadow setting"))),
            }
        }
        if !shadow.contains_key("colour") {
            return Err(Invalid::new(format!("{at} needs a colour")));
        }
    }
    Ok(())
}

/// A line drawn apart from the border; a negative offset draws it inside the surface.
fn check_outline(path: &str, value: &Value) -> Check<()> {
    if is_none(value) {
        return Ok(());
    }
    let outline = value
        .as_object()
        .ok_or_else(|| Invalid::new(format!("{path} must be an object")))?;
    for (key, field) in outline {
        let here = format!("{path}.{key}");
        match key.as_str() {
            "width_px" => {
                number_between(&here, field, 0.0, 16.0)?;
            }
            "offset_px" => {
                number_between(&here, field, -32.0, 32.0)?;
            }
            "style" => word_of(&here, field, &BORDER_STYLES)?,
            "colour" => check_colour(&here, field, false)?,
            _ => return Err(Invalid::new(format!("{here} is not an outline setting"))),
        }
    }
    Ok(())
}

// ------------------------------------------------------------------- colours

/// A colour as the paint code accepts it: a tone, or a literal inside a `{light, dark}` pair.
/// A single literal is refused so the author chooses both themes; a tone already has both.
fn check_colour(path: &str, value: &Value, ink: bool) -> Check<()> {
    let refused = |reason: &str| Invalid::new(format!("{path}: {reason}"));
    match value {
        Value::String(text) => {
            if tone_or_word(text, ink) {
                Ok(())
            } else if parse_literal(text).is_some() {
                Err(refused(
                    "give the colour for both themes: a {light, dark} pair or a tone name",
                ))
            } else {
                Err(refused(&format!(
                    "{} is not a valid colour; give a tone name or the colour's hex value (for example #ffc0cb)",
                    describe(text)
                )))
            }
        }
        Value::Object(pair) => {
            let exact = pair.len() == 2 && pair.contains_key("light") && pair.contains_key("dark");
            if !exact {
                return Err(refused("a colour pair has exactly light and dark"));
            }
            for (theme, side) in pair {
                let ok = side
                    .as_str()
                    .is_some_and(|text| tone_or_word(text, false) || parse_literal(text).is_some());
                if !ok {
                    let shown = side
                        .as_str()
                        .map_or_else(|| kind(side).to_owned(), describe);
                    return Err(refused(&format!(
                        "{theme}: {shown} is not a valid colour; give a tone name or a hex value (for example #ffc0cb)"
                    )));
                }
            }
            Ok(())
        }
        _ => Err(refused("must be a tone name or a {light, dark} pair")),
    }
}

fn tone_or_word(text: &str, ink: bool) -> bool {
    TONES.contains(&text) || (ink && INK_WORDS.contains(&text))
}

/// A short description of a refused value that never repeats a long or hostile string whole.
fn describe(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    for (token, label) in [
        ("url(", "url()"),
        ("var(", "var()"),
        ("/*", "a comment"),
        ("*/", "a comment"),
        (";", "';'"),
        ("{", "a brace"),
        ("}", "a brace"),
    ] {
        if lower.contains(token) {
            return format!("a value containing {label}");
        }
    }
    format!(
        "'{}'",
        text.chars()
            .filter(|c| !c.is_control())
            .take(24)
            .collect::<String>()
    )
}

type Rgba = [f64; 4];

/// `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb[a](...)` or `hsl[a](...)` with numeric arguments only.
fn parse_literal(text: &str) -> Option<Rgba> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        return parse_hex(hex);
    }
    let lower = text.to_ascii_lowercase();
    let (is_hsl, inner) = ["rgba(", "rgb("]
        .iter()
        .find_map(|prefix| lower.strip_prefix(prefix).map(|rest| (false, rest)))
        .or_else(|| {
            ["hsla(", "hsl("]
                .iter()
                .find_map(|prefix| lower.strip_prefix(prefix).map(|rest| (true, rest)))
        })?;
    let inner = inner.strip_suffix(')')?;
    if !inner
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '%' | '/' | ' ' | '-' | '+'))
    {
        return None;
    }
    let parts: Vec<(f64, bool)> = inner
        .split([',', ' ', '/'])
        .filter(|part| !part.is_empty())
        .map(number_token)
        .collect::<Option<_>>()?;
    if !(parts.len() == 3 || parts.len() == 4) {
        return None;
    }
    let alpha = match parts.get(3) {
        Some(&(value, percent)) => {
            let value = if percent { value / 100.0 } else { value };
            (0.0..=1.0).contains(&value).then_some(value)?
        }
        None => 1.0,
    };
    if is_hsl {
        let hue = parts[0];
        let (saturation, lightness) = (parts[1], parts[2]);
        if hue.1 || !(0.0..=360.0).contains(&hue.0) {
            return None;
        }
        if !(0.0..=100.0).contains(&saturation.0) || !(0.0..=100.0).contains(&lightness.0) {
            return None;
        }
        let [r, g, b] = hsl_to_rgb(hue.0, saturation.0 / 100.0, lightness.0 / 100.0);
        return Some([r, g, b, alpha]);
    }
    let mut rgb = [0.0; 3];
    for (slot, &(value, percent)) in rgb.iter_mut().zip(&parts) {
        let value = if percent { value * 2.55 } else { value };
        if !(0.0..=255.0).contains(&value) {
            return None;
        }
        *slot = value;
    }
    Some([rgb[0], rgb[1], rgb[2], alpha])
}

fn number_token(token: &str) -> Option<(f64, bool)> {
    let (digits, percent) = match token.strip_suffix('%') {
        Some(rest) => (rest, true),
        None => (token, false),
    };
    let unsigned = digits.strip_prefix(['+', '-']).unwrap_or(digits);
    let shaped = !unsigned.is_empty()
        && unsigned.chars().all(|c| c.is_ascii_digit() || c == '.')
        && unsigned.matches('.').count() <= 1
        && unsigned.chars().any(|c| c.is_ascii_digit());
    if !shaped {
        return None;
    }
    digits.parse::<f64>().ok().map(|value| (value, percent))
}

fn parse_hex(hex: &str) -> Option<Rgba> {
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |index: usize, width: usize| -> Option<f64> {
        let part = hex.get(index..index + width)?;
        let value = u8::from_str_radix(part, 16).ok()?;
        Some(if width == 1 {
            f64::from(value) * 17.0
        } else {
            f64::from(value)
        })
    };
    match hex.len() {
        3 => Some([digit(0, 1)?, digit(1, 1)?, digit(2, 1)?, 1.0]),
        6 => Some([digit(0, 2)?, digit(2, 2)?, digit(4, 2)?, 1.0]),
        8 => Some([
            digit(0, 2)?,
            digit(2, 2)?,
            digit(4, 2)?,
            digit(6, 2)? / 255.0,
        ]),
        _ => None,
    }
}

fn hsl_to_rgb(hue: f64, saturation: f64, lightness: f64) -> [f64; 3] {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = (hue % 360.0) / 60.0;
    let second = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
    let (r, g, b) = match sector as u8 {
        0 => (chroma, second, 0.0),
        1 => (second, chroma, 0.0),
        2 => (0.0, chroma, second),
        3 => (0.0, second, chroma),
        4 => (second, 0.0, chroma),
        _ => (chroma, 0.0, second),
    };
    let shift = lightness - chroma / 2.0;
    [
        (r + shift) * 255.0,
        (g + shift) * 255.0,
        (b + shift) * 255.0,
    ]
}

// ------------------------------------------------------------------ contrast

/// A theme's resolved palette (base colours + mix strengths) used to compute tone RGBs.
#[derive(Debug, Clone)]
pub struct ThemePalette {
    pub page: [f64; 3],
    pub fg: [f64; 3],
    pub brand: [f64; 3],
    pub lift: f64,
    pub tint: f64,
    pub border: f64,
    pub muted: f64,
}

/// What a tone paints in a theme (the values `web/shell/tokens.css` computes); `None` when the
/// token is a translucent mix this check cannot judge.
fn tone_rgb(tone: &str, dark: bool) -> Option<[f64; 3]> {
    let pick = |light: [f64; 3], night: [f64; 3]| Some(if dark { night } else { light });
    match tone {
        "page" => pick([245.0, 245.0, 245.0], [13.0, 13.0, 13.0]),
        "elev" => pick([255.0, 255.0, 255.0], [28.0, 28.0, 28.0]),
        "tint" => pick([232.0, 232.0, 232.0], [42.0, 42.0, 42.0]),
        "tint_2" => pick([190.0, 190.0, 190.0], [80.0, 80.0, 80.0]),
        "tint_strong" => pick([219.0, 219.0, 219.0], [53.0, 53.0, 53.0]),
        "accent" => pick([0.0, 0.0, 0.0], [255.0, 255.0, 255.0]),
        "danger" => pick([220.0, 38.0, 38.0], [239.0, 68.0, 68.0]),
        _ => None,
    }
}

/// Resolve a theme's palette from the base + overlay for one side of light/dark. Returns `None`
/// when no `theme.colour` is set, so callers fall back to the app's default tones.
pub fn resolve_theme_palette(base: &Value, overlay: &Value, dark: bool) -> Option<ThemePalette> {
    let theme = resolved_theme_value(base, overlay)?;
    let colour = theme.get("colour")?;
    if colour.is_null() {
        return None;
    }
    let text = if let Some(obj) = colour.as_object() {
        obj.get(if dark { "dark" } else { "light" })?.as_str()?
    } else {
        colour.as_str()?
    };
    let page = if let Some(rgb) = tone_rgb(text, dark) {
        rgb
    } else {
        parse_literal(text).map(|[r, g, b, _]| [r, g, b])?
    };
    let ink_default = if dark { [255.0; 3] } else { [0.0; 3] };
    let ink = match theme.get("ink") {
        Some(Value::Null) | None => ink_default,
        Some(Value::String(s)) if s == "auto" || s == "inherit" => ink_default,
        Some(Value::String(s)) if s == "theme" => ink_default,
        Some(Value::String(s)) => tone_rgb(s, dark).unwrap_or(ink_default),
        Some(Value::Object(pair)) => {
            let t = if dark { "dark" } else { "light" };
            pair.get(t)
                .and_then(Value::as_str)
                .and_then(|s| {
                    tone_rgb(s, dark).or_else(|| parse_literal(s).map(|[r, g, b, _]| [r, g, b]))
                })
                .unwrap_or(ink_default)
        }
        _ => ink_default,
    };
    let brand = match theme.get("brand") {
        Some(Value::Null) | None => ink,
        Some(Value::String(s)) => tone_rgb(s, dark).unwrap_or(ink),
        Some(Value::Object(pair)) => {
            let t = if dark { "dark" } else { "light" };
            pair.get(t)
                .and_then(Value::as_str)
                .and_then(|s| {
                    tone_rgb(s, dark).or_else(|| parse_literal(s).map(|[r, g, b, _]| [r, g, b]))
                })
                .unwrap_or(ink)
        }
        _ => ink,
    };
    let strength = theme.get("strength").and_then(Value::as_object);
    let get = |key: &str, default: f64| {
        strength
            .and_then(|s| s.get(key))
            .and_then(Value::as_f64)
            .unwrap_or(default)
    };
    let (lift_d, tint_d, border_d, muted_d) = if dark {
        (8.0, 15.0, 19.0, 34.0)
    } else {
        (80.0, 4.0, 13.0, 53.0)
    };
    Some(ThemePalette {
        page,
        fg: ink,
        brand,
        lift: get("lift", lift_d),
        tint: get("tint", tint_d),
        border: get("border", border_d),
        muted: get("muted", muted_d),
    })
}

fn resolved_theme_value(base: &Value, overlay: &Value) -> Option<Value> {
    // Resolve chat-shell.json theme block from base + overlay.
    let resolved = resolve_file(base, "chat-shell.json", "desktop", overlay)
        .ok()
        .flatten()?;
    resolved.document.get("theme").cloned()
}

/// Compute a tone's RGB for a themed palette; falls back to `tone_rgb` when no palette.
pub fn themed_tone_rgb(tone: &str, dark: bool, palette: Option<&ThemePalette>) -> Option<[f64; 3]> {
    let Some(p) = palette else {
        return tone_rgb(tone, dark);
    };
    let white = [255.0, 255.0, 255.0];
    let _black = [0.0, 0.0, 0.0];
    match tone {
        "page" => Some(p.page),
        "elev" => Some(oklab_mix(p.page, white, p.lift / 100.0)),
        "tint" => Some(oklab_mix(p.page, p.fg, p.tint / 100.0)),
        "tint_2" => {
            let tint = oklab_mix(p.page, p.fg, p.tint / 100.0);
            Some(oklab_mix(tint, p.fg, 0.18))
        }
        "tint_strong" => {
            let tint = oklab_mix(p.page, p.fg, p.tint / 100.0);
            let tint_2 = oklab_mix(tint, p.fg, 0.18);
            Some(oklab_mix(tint, tint_2, 0.30))
        }
        "accent" => Some(p.brand),
        "danger" => tone_rgb("danger", dark),
        _ => tone_rgb(tone, dark),
    }
}

/// Mix two sRGB colours in Oklab space: `b_weight` (0..=1) is the share of `b`.
pub fn oklab_mix(a: [f64; 3], b: [f64; 3], b_weight: f64) -> [f64; 3] {
    let w = b_weight.clamp(0.0, 1.0);
    let la = srgb_to_oklab(a);
    let lb = srgb_to_oklab(b);
    let mixed = [
        la[0] * (1.0 - w) + lb[0] * w,
        la[1] * (1.0 - w) + lb[1] * w,
        la[2] * (1.0 - w) + lb[2] * w,
    ];
    oklab_to_srgb(mixed)
}

fn srgb_to_oklab(rgb: [f64; 3]) -> [f64; 3] {
    // sRGB -> linear
    let lin = |v: f64| {
        let c = v / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let r = lin(rgb[0]);
    let g = lin(rgb[1]);
    let b = lin(rgb[2]);
    // linear sRGB -> LMS
    let l = 0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b;
    let m = 0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b;
    let s = 0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b;
    // cube root
    let l_ = l.cbrt();
    let m_ = m.cbrt();
    let s_ = s.cbrt();
    // LMS -> Oklab
    [
        0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_,
        1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_,
        0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_,
    ]
}

fn oklab_to_srgb(lab: [f64; 3]) -> [f64; 3] {
    let l_ = lab[0] + 0.3963377774 * lab[1] + 0.2158037573 * lab[2];
    let m_ = lab[0] - 0.1055613458 * lab[1] - 0.0638541728 * lab[2];
    let s_ = lab[0] - 0.0894841775 * lab[1] - 1.2914855480 * lab[2];
    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;
    // LMS -> linear sRGB
    let r = 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
    let g = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
    let b = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s;
    let enc = |v: f64| {
        let c = v.clamp(0.0, 1.0);
        let out = if c <= 0.0031308 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (out * 255.0).round()
    };
    [enc(r), enc(g), enc(b)]
}

fn channel(value: f64) -> f64 {
    let c = value / 255.0;
    if c <= 0.03928 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(rgb: [f64; 3]) -> f64 {
    0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2])
}

fn ratio(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// A colour value (tone, literal or pair) as RGBA in one theme; ink words are not colours here.
fn colour_in(value: &Value, dark: bool, palette: Option<&ThemePalette>) -> Option<Rgba> {
    let text = match value {
        Value::String(text) => text.as_str(),
        Value::Object(pair) => pair.get(if dark { "dark" } else { "light" })?.as_str()?,
        _ => return None,
    };
    match themed_tone_rgb(text, dark, palette) {
        Some([r, g, b]) => Some([r, g, b, 1.0]),
        None => parse_literal(text),
    }
}

fn ink_in(value: &Value, dark: bool, palette: Option<&ThemePalette>) -> Option<[f64; 3]> {
    match value.as_str() {
        Some("theme") => Some(if dark { [255.0; 3] } else { [0.0; 3] }),
        Some("auto" | "inherit") => None,
        _ => colour_in(value, dark, palette).map(|[r, g, b, _]| [r, g, b]),
    }
}

/// The value of `key` on a surface, falling back to its named recipe.
fn surface_value<'a>(surface: &'a Value, styles: &'a Value, key: &str) -> Option<&'a Value> {
    surface.get(key).or_else(|| {
        let recipe = styles.get(surface.get("style")?.as_str()?)?;
        recipe.get(key)
    })
}

fn contrast_of(
    surface: &Value,
    styles: &Value,
    dark: bool,
    palette: Option<&ThemePalette>,
) -> Option<f64> {
    let fill = colour_in(surface_value(surface, styles, "fill")?, dark, palette)?;
    let ink = ink_in(surface_value(surface, styles, "ink")?, dark, palette)?;
    let alpha = surface_value(surface, styles, "fill_alpha")
        .and_then(Value::as_f64)
        .unwrap_or(1.0)
        * fill[3];
    let page = themed_tone_rgb("page", dark, palette)?;
    let seen = [0, 1, 2].map(|i| fill[i] * alpha + page[i] * (1.0 - alpha));
    Some(ratio(seen, ink))
}

/// Whether a surface paints a background image in either theme.
fn shows_image(surface: &Value, styles: &Value) -> bool {
    surface_value(surface, styles, "image")
        .and_then(|image| image.get("src"))
        .is_some_and(|src| !src.is_null())
}

/// Surfaces whose resolved block differs between `after` and `before`, with their paths.
fn changed_surfaces<'a>(
    after: &'a Value,
    before: &Value,
    path: &str,
    out: &mut Vec<(String, &'a Value)>,
) {
    let Value::Object(map) = after else { return };
    for (key, value) in map {
        let at = format!("{path}.{key}");
        if key == "surface" {
            if before.get(key) != Some(value) {
                out.push((at, value));
            }
        } else {
            changed_surfaces(value, before.get(key).unwrap_or(&Value::Null), &at, out);
        }
    }
}

fn contrast_warnings(base: &Value, overlay: &Value) -> Vec<String> {
    let mut warnings = BTreeSet::new();
    let none = json!({});
    let mut styles = Value::Object(shared_styles(base).cloned().unwrap_or_default());
    if let (Some(extra), Some(map)) = (
        overlay.get("styles").and_then(Value::as_object),
        styles.as_object_mut(),
    ) {
        map.extend(
            extra
                .iter()
                .map(|(name, recipe)| (name.clone(), clean(recipe))),
        );
    }
    let registry = registry(base).unwrap_or_default();
    let mut seen_files = BTreeSet::new();
    for name in overlay
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, _)| name)
    {
        if let Some(component) = registry.get(name) {
            seen_files.insert(component.file.clone());
        }
    }
    for file in seen_files {
        for profile in PROFILES {
            let after = resolve_file(base, &file, profile, overlay).ok().flatten();
            let before = resolve_file(base, &file, profile, &none).ok().flatten();
            let (Some(after), Some(before)) = (after, before) else {
                continue;
            };
            let mut changed = Vec::new();
            changed_surfaces(&after.document, &before.document, &file, &mut changed);
            for (path, surface) in changed {
                if shows_image(surface, &styles) {
                    warnings.insert(format!(
                        "{path}: text over a background image can't be measured; check it reads in both themes, or lower the image's opacity"
                    ));
                }
                for (theme, dark) in [("light", false), ("dark", true)] {
                    let palette = resolve_theme_palette(base, overlay, dark);
                    if let Some(found) = contrast_of(surface, &styles, dark, palette.as_ref()) {
                        if found < MIN_CONTRAST {
                            warnings.insert(format!(
                                "{path} ({profile}): text on this fill has contrast {found:.1}:1 in the {theme} theme, below {MIN_CONTRAST}:1"
                            ));
                        }
                    }
                }
            }
        }
    }
    warnings.into_iter().collect()
}

// -------------------------------------------------------------------- looks

/// The whole-look preset file: `{"looks": [{id, label, description, patch}]}`.
pub const LOOKS_FILE: &str = "config/web/looks.json";
/// The look id meaning "clear every override", and the one shown when no preset fits.
pub const DEFAULT_LOOK: &str = "default";
pub const CUSTOM_LOOK: &str = "custom";

/// The component holding the website chat's layout (floating window or side panel). It is where the
/// chat sits on the owner's website, not how it looks, so going back to the default look keeps it.
pub const LAYOUT_COMPONENT: &str = "widget.layout";

/// One whole-look preset: what it is called and the overlay-shaped patch it applies.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub id: String,
    pub label: String,
    pub description: String,
    pub patch: Value,
}

/// Read the presets through the live-file reader. `default` and `custom` are answers, never
/// presets, and ids are unique lowercase words.
pub fn looks_live() -> anyhow::Result<Vec<Look>> {
    use webagent_configuration::live;
    let bytes = live::read(LOOKS_FILE, FILE_LIMIT, |_| Ok(()))?;
    parse_looks(&bytes)
}

/// Parse the preset file's bytes (live reading and this stay separate so the refusals are
/// testable).
pub(crate) fn parse_looks(bytes: &[u8]) -> anyhow::Result<Vec<Look>> {
    let document: Value = serde_json::from_slice(bytes)?;
    let list = document
        .get("looks")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("{LOOKS_FILE} must hold a list under \"looks\""))?;
    let mut ids = BTreeSet::new();
    let mut looks = Vec::new();
    for entry in list {
        let id = entry.get("id").and_then(Value::as_str).unwrap_or_default();
        anyhow::ensure!(
            look_id_ok(id),
            "{LOOKS_FILE}: look id {id:?} must be lowercase words"
        );
        anyhow::ensure!(
            id != DEFAULT_LOOK && id != CUSTOM_LOOK,
            "{LOOKS_FILE}: {id} is reserved"
        );
        anyhow::ensure!(
            ids.insert(id.to_owned()),
            "{LOOKS_FILE}: duplicate look {id}"
        );
        let text = |key: &str| {
            entry
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
        };
        let patch = entry
            .get("patch")
            .filter(|patch| patch.as_object().is_some_and(|map| !map.is_empty()))
            .ok_or_else(|| anyhow::anyhow!("{LOOKS_FILE}: look {id} needs a patch object"))?;
        looks.push(Look {
            id: id.to_owned(),
            label: text("label").unwrap_or(id).to_owned(),
            description: text("description").unwrap_or_default().to_owned(),
            patch: patch.clone(),
        });
    }
    Ok(looks)
}

fn look_id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// The preset with this id.
pub fn look<'a>(looks: &'a [Look], id: &str) -> Option<&'a Look> {
    looks.iter().find(|look| look.id == id)
}

/// Whether every key and value of `patch` also appears in `overlay` (objects by subset, arrays
/// and scalars by equality): the overlay holds the whole look.
pub fn contains(overlay: &Value, patch: &Value) -> bool {
    match (overlay, patch) {
        (Value::Object(over), Value::Object(under)) => under
            .iter()
            .all(|(key, value)| over.get(key).is_some_and(|held| contains(held, value))),
        _ => overlay == patch,
    }
}

/// The preset whose whole patch the overlay holds, else `custom` when the overlay overrides
/// anything but the website chat's layout, else `default`.
pub fn look_of<'a>(looks: &'a [Look], overlay: &Value) -> &'a str {
    if let Some(found) = looks.iter().find(|look| contains(overlay, &look.patch)) {
        return &found.id;
    }
    let own = |map: &Map<String, Value>| map.keys().any(|key| key != LAYOUT_COMPONENT);
    match overlay.as_object().is_some_and(own) {
        true => CUSTOM_LOOK,
        false => DEFAULT_LOOK,
    }
}

// -------------------------------------------------------------------- files

const STYLES_FILE: &str = "config/web/styles.json";
const CHAT_FOLDER: &str = "config/web/chat";
const FILE_LIMIT: u64 = 1024 * 1024;

fn digest_of(parts: &[(String, Vec<u8>)]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for (name, bytes) in parts {
        hasher.update(name.as_bytes());
        hasher.update([0]);
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    hex::encode(&hasher.finalize()[..16])
}

/// Read every `config/web/chat/*.json` and the shared recipes through the live-file reader
/// (checkout first), and digest all their bytes. A file that is not a JSON object is an error.
pub fn load_live() -> anyhow::Result<Loaded> {
    use crate::live_preview::{list_settings, read_setting};
    let mut names = list_settings(CHAT_FOLDER)?;
    names.retain(|name| name.ends_with(".json"));
    names.sort();
    let mut parts = Vec::new();
    let mut parsed = BTreeMap::new();
    for name in names {
        let bytes = read_setting(&format!("{CHAT_FOLDER}/{name}"), FILE_LIMIT)?;
        let document: Value = serde_json::from_slice(&bytes)?;
        anyhow::ensure!(document.is_object(), "{name} must be a JSON object");
        parsed.insert(name.clone(), document);
        parts.push((name, bytes));
    }
    let bytes = read_setting(STYLES_FILE, FILE_LIMIT)?;
    let styles: Value = serde_json::from_slice(&bytes)?;
    parts.push(("styles.json".to_owned(), bytes));
    Ok(Loaded {
        base: base_from_files(
            parsed,
            styles.get("styles").cloned().unwrap_or_else(|| json!({})),
        ),
        digest: digest_of(&parts),
    })
}
