//! Per-agent sparse overlays of `config/chat/chat-preferences.json` (`chat`: execution-mode preferences
//! and attachment limits), the web chat appearance overlay (`web`, validated and resolved
//! by the webapp module's `web_config`), the controls each member level has (`controls`, see
//! [`crate::controls`]) and the model backup policy (`model_backup`, owned by
//! the models module), stored encrypted in that agent's database. The base JSON stays
//! authoritative: overlays merge over it, attachment limits only tighten, and an overlay that no
//! longer validates against the current base is ignored at read time instead of failing reads.
use crate::{configuration::validate_chat_config, RecordCodec};
use anyhow::anyhow;
use serde_json::{json, Map, Value};
use sqlx::SqlitePool;

/// The web chat appearance overlay document.
pub const WEB_DOCUMENT: &str = "web";
/// Where a committed web overlay revision is left for the API process's open chat streams
/// (`/runtime/control/look/<agent>`): the two processes share this folder, not memory.
pub const LOOK_FOLDER: &str = "control/look";

/// The file that tells the API process an agent's look moved: its committed web revision.
pub fn look_file(agent: &str) -> String {
    let safe: String = agent
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(128)
        .collect();
    format!("{LOOK_FOLDER}/{safe}")
}

/// The short token an open chat compares: the app's chat-file digest and the agent's committed
/// web revision. Computed, never stored as a counter; equal inputs give the same token, and any
/// change to either gives a different one.
pub fn look_version(app_digest: &str, web_revision: i64) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(app_digest.as_bytes());
    hasher.update([0]);
    hasher.update(web_revision.to_le_bytes());
    hex::encode(&hasher.finalize()[..6])
}
/// The welcome text and starter questions shown in an empty chat (display only: never stored in
/// the conversation or sent to the model). Readable by anyone admitted to the agent and, while
/// its website widget is enabled, by website visitors.
pub const WELCOME_DOCUMENT: &str = "welcome";
pub const MAX_WELCOME_CHARS: usize = 500;
pub const MAX_STARTERS: usize = 4;
pub const MAX_STARTER_CHARS: usize = 120;
pub const MAX_OVERLAY_BYTES: usize = 64 * 1024;
const LIMITS: [&str; 2] = ["max_file_size_mb", "max_per_message"];

pub fn known_document(document: &str) -> bool {
    matches!(
        document,
        "chat"
            | WEB_DOCUMENT
            | WELCOME_DOCUMENT
            | crate::controls::DOCUMENT
            | webagent_models::levels::DOCUMENT
            | webagent_models::backup_policy::DOCUMENT
    )
}

/// Agent-plane document key; the `agent:<id>:` prefix routes to that agent's database.
pub fn key(agent_id: &str, document: &str) -> String {
    format!("agent:{agent_id}:ui_config:{document}")
}

/// The client's `mergeProfile` rules: objects merge key by key; arrays and scalars replace.
pub fn deep_merge(base: &Value, overlay: &Value) -> Value {
    let Value::Object(overlay) = overlay else {
        return overlay.clone();
    };
    let mut merged = base.as_object().cloned().unwrap_or_default();
    for (key, value) in overlay {
        let next = deep_merge(merged.get(key).unwrap_or(&Value::Null), value);
        merged.insert(key.clone(), next);
    }
    Value::Object(merged)
}

/// Which kind of colour value a settings object is: "paint nothing", a light/dark pair, or neither.
fn colour_kind(value: &Value) -> Option<&'static str> {
    let object = value.as_object()?;
    if object.get("$none") == Some(&Value::Bool(true)) {
        Some("none")
    } else if object.contains_key("light") || object.contains_key("dark") {
        Some("pair")
    } else {
        None
    }
}

/// [`merge_patch`] as the Chat designer lays a Designer proposal over a look (the page's `mergePatch` in
/// `designer-ask.js` follows the same rule): a colour value that changes between "paint nothing" and a light/dark
/// pair is replaced whole, because mixing both is a value Save refuses; everything else merges as usual, so
/// changing one colour of a pair keeps the other. Save's own merge is not this one.
pub fn merge_design_patch(target: &mut Map<String, Value>, patch: &Map<String, Value>) {
    for (key, value) in patch {
        match value {
            Value::Null => {
                target.remove(key);
            }
            Value::Object(inner) => {
                let mut child = match target.remove(key) {
                    Some(old) => match (colour_kind(&old), colour_kind(value)) {
                        (Some(from), Some(to)) if from != to => Map::new(),
                        _ => match old {
                            Value::Object(child) => child,
                            _ => Map::new(),
                        },
                    },
                    None => Map::new(),
                };
                merge_design_patch(&mut child, inner);
                if !child.is_empty() {
                    target.insert(key.clone(), Value::Object(child));
                }
            }
            _ => {
                target.insert(key.clone(), value.clone());
            }
        }
    }
}

/// RFC 7386 merge patch: `null` removes a key so it falls back to base; objects left empty are pruned.
pub fn merge_patch(target: &mut Map<String, Value>, patch: &Map<String, Value>) {
    for (key, value) in patch {
        match value {
            Value::Null => {
                target.remove(key);
            }
            Value::Object(patch) => {
                let mut child = match target.remove(key) {
                    Some(Value::Object(child)) => child,
                    _ => Map::new(),
                };
                merge_patch(&mut child, patch);
                if !child.is_empty() {
                    target.insert(key.clone(), Value::Object(child));
                }
            }
            _ => {
                target.insert(key.clone(), value.clone());
            }
        }
    }
}

/// An agent may lower an installation attachment limit, or set one where base has none, never raise it.
fn merged_chat(base: &Value, overlay: &Value) -> Value {
    let mut merged = deep_merge(base, overlay);
    for name in LIMITS {
        let Some(limit) = base["chat_limits"]["attachments"][name].as_u64() else {
            continue;
        };
        if let Some(slot) = merged.pointer_mut(&format!("/chat_limits/attachments/{name}")) {
            if slot.as_u64().is_some_and(|value| value > limit) {
                *slot = json!(limit);
            }
        }
    }
    merged
}

fn reserved_key(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(key, value)| {
            matches!(key.as_str(), "__proto__" | "constructor" | "prototype") || reserved_key(value)
        }),
        Value::Array(items) => items.iter().any(reserved_key),
        _ => false,
    }
}

/// Check one overlay against the current base; a chat overlay must leave a valid merged chat-preferences.json.
pub fn validate(document: &str, base: &Value, overlay: &Value) -> Result<(), String> {
    if !overlay.is_object() {
        return Err("Overlay must be an object".into());
    }
    if serde_json::to_vec(overlay).map_or(true, |bytes| bytes.len() > MAX_OVERLAY_BYTES) {
        return Err("Overlay exceeds 64 KiB".into());
    }
    // Browsers merge these documents into plain objects.
    if reserved_key(overlay) {
        return Err("Overlay contains a reserved key".into());
    }
    match document {
        "chat" => {
            validate_chat_config(base).map_err(|_| "Base chat configuration is invalid")?;
            validate_chat_config(&merged_chat(base, overlay)).map_err(|error| error.to_string())
        }
        WEB_DOCUMENT => {
            webagent_webapp::web_config::check(base, overlay).map_err(|error| error.to_string())
        }
        webagent_models::backup_policy::DOCUMENT => {
            let base = webagent_models::backup_policy::BackupPolicy::from_value(base.clone())
                .map_err(|_| "Base model backup policy is invalid")?;
            webagent_models::backup_policy::merged(&base, overlay)
                .map(|_| ())
                .map_err(|error| error.to_string())
        }
        WELCOME_DOCUMENT => validate_welcome(overlay),
        crate::controls::DOCUMENT => crate::controls::validate(base, overlay),
        webagent_models::levels::DOCUMENT => webagent_models::levels::validate(overlay),
        _ => Err("Unknown chat configuration document".into()),
    }
}

/// `{text, starters}`: plain text only (drawn with textContent, links not made clickable).
/// `text` up to 500 characters (line breaks allowed), up to 4 starters of 120 characters on one
/// line each; no other keys and no other control characters.
fn validate_welcome(overlay: &Value) -> Result<(), String> {
    let map = overlay.as_object().ok_or("Welcome must be an object")?;
    if let Some(key) = map.keys().find(|key| *key != "text" && *key != "starters") {
        return Err(format!("Unknown welcome key {key}"));
    }
    let plain = |text: &str, lines: bool| {
        !text
            .chars()
            .any(|c| c.is_control() && !(lines && c == '\n'))
    };
    match &map.get("text") {
        None | Some(Value::Null) => {}
        Some(Value::String(text)) => {
            if text.chars().count() > MAX_WELCOME_CHARS || !plain(text, true) {
                return Err("Welcome text is up to 500 characters of plain text".into());
            }
        }
        Some(_) => return Err("Welcome text must be text".into()),
    }
    match &map.get("starters") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::Array(items)) => {
            if items.len() > MAX_STARTERS {
                return Err("Up to 4 starter questions".into());
            }
            for item in items {
                let text = item.as_str().ok_or("Starter questions must be text")?;
                if text.trim().is_empty()
                    || text.chars().count() > MAX_STARTER_CHARS
                    || !plain(text, false)
                {
                    return Err("Each starter question is 1 to 120 characters on one line".into());
                }
            }
            Ok(())
        }
        Some(_) => Err("Starter questions must be a list".into()),
    }
}

/// The welcome a chat draws: `{text, starters}` with blanks removed, or `None` when empty.
pub fn welcome_view(overlay: &Value) -> Option<Value> {
    if validate_welcome(overlay).is_err() {
        return None;
    }
    let text = overlay["text"].as_str().unwrap_or("").trim().to_owned();
    let starters: Vec<String> = overlay["starters"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_owned())
                .collect()
        })
        .unwrap_or_default();
    (!text.is_empty() || !starters.is_empty()).then(|| json!({"text": text, "starters": starters}))
}

/// The document a client or enforcement point uses; an overlay invalid against the current base is ignored.
pub fn effective(document: &str, base: &Value, overlay: &Value) -> Value {
    // The web document ignores an invalid overlay itself and answers the editor's view.
    if document == WEB_DOCUMENT {
        return webagent_webapp::web_config::effective(base, overlay);
    }
    if validate(document, base, overlay).is_err() {
        return base.clone();
    }
    match document {
        "chat" => merged_chat(base, overlay),
        _ => deep_merge(base, overlay),
    }
}

/// Contrast warnings for a saved overlay; only the web document has any.
pub fn warnings(document: &str, base: &Value, overlay: &Value) -> Vec<String> {
    if document != WEB_DOCUMENT {
        return Vec::new();
    }
    webagent_webapp::web_config::validate(base, overlay).unwrap_or_default()
}

pub enum Change<'a> {
    Patch(&'a Value),
    Reset,
}

#[derive(Debug)]
pub enum SaveError {
    Conflict,
    Invalid(String),
    Storage(anyhow::Error),
}

impl From<anyhow::Error> for SaveError {
    fn from(error: anyhow::Error) -> Self {
        Self::Storage(error)
    }
}

impl From<sqlx::Error> for SaveError {
    fn from(error: sqlx::Error) -> Self {
        Self::Storage(error.into())
    }
}

fn empty() -> Value {
    json!({"overlay":{},"revision":0,"updated_at":null,"updated_by":null})
}

/// Read the stored record `{overlay, revision, updated_at, updated_by}`; absent means an empty overlay at revision 0.
pub async fn read<C: RecordCodec>(
    pool: &SqlitePool,
    codec: &C,
    agent_id: &str,
    document: &str,
) -> anyhow::Result<Value> {
    let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
        .bind(key(agent_id, document))
        .fetch_optional(pool)
        .await?;
    Ok(raw
        .map(|raw| codec.unseal(&raw))
        .transpose()?
        .unwrap_or_else(empty))
}

/// The `web` and `controls` records of one agent, read by one statement: together they decide what
/// its chat shows and allows.
pub async fn read_chat<C: RecordCodec>(
    pool: &SqlitePool,
    codec: &C,
    agent_id: &str,
) -> anyhow::Result<(Value, Value)> {
    let (web, controls) = (
        key(agent_id, WEB_DOCUMENT),
        key(agent_id, crate::controls::DOCUMENT),
    );
    let rows: Vec<(String, Vec<u8>)> =
        sqlx::query_as("SELECT key,value FROM docs WHERE key IN (?,?)")
            .bind(&web)
            .bind(&controls)
            .fetch_all(pool)
            .await?;
    let (mut found_web, mut found_controls) = (empty(), empty());
    for (name, raw) in rows {
        let record = codec.unseal(&raw)?;
        if name == web {
            found_web = record;
        } else {
            found_controls = record;
        }
    }
    Ok((found_web, found_controls))
}

/// Revision-fenced merge patch or reset in one agent-pool transaction. The empty UPDATE takes
/// SQLite's writer reservation before the read, so the API and loop processes cannot interleave.
#[allow(clippy::too_many_arguments)]
pub async fn save<C: RecordCodec>(
    pool: &SqlitePool,
    codec: &C,
    agent_id: &str,
    document: &str,
    change: Change<'_>,
    expected_revision: i64,
    base: &Value,
    actor: &str,
    now: i64,
) -> Result<Value, SaveError> {
    if !known_document(document) {
        return Err(SaveError::Invalid(
            "Unknown chat configuration document".into(),
        ));
    }
    let key = key(agent_id, document);
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE docs SET value=value WHERE 0")
        .execute(&mut *tx)
        .await?;
    let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
        .bind(&key)
        .fetch_optional(&mut *tx)
        .await?;
    let current = raw
        .map(|raw| codec.unseal(&raw))
        .transpose()?
        .unwrap_or_else(empty);
    let revision = current["revision"]
        .as_i64()
        .ok_or_else(|| anyhow!("Invalid chat configuration record"))?;
    if revision != expected_revision {
        return Err(SaveError::Conflict);
    }
    let mut overlay = current["overlay"].as_object().cloned().unwrap_or_default();
    // Only what was saved before: a change that names an unknown control is still refused.
    if document == crate::controls::DOCUMENT {
        crate::controls::drop_retired(base, &mut overlay);
    }
    match change {
        Change::Reset => overlay.clear(),
        Change::Patch(patch) => merge_patch(
            &mut overlay,
            patch
                .as_object()
                .ok_or_else(|| SaveError::Invalid("Patch must be an object".into()))?,
        ),
    }
    let overlay = Value::Object(overlay);
    // An empty overlay is the base itself and must always be saveable.
    if !overlay.as_object().unwrap().is_empty() {
        validate(document, base, &overlay).map_err(SaveError::Invalid)?;
    }
    let record =
        json!({"overlay":overlay,"revision":revision + 1,"updated_at":now,"updated_by":actor});
    sqlx::query(
        "INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
    )
    .bind(&key)
    .bind(codec.seal(&record)?)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(record)
}

#[cfg(test)]
mod design_patch_tests {
    use super::*;

    /// The merge cases the page's test reads too (`designer-ask.test.mjs`), so what the Designer validated is what
    /// the page shows.
    #[test]
    fn design_patches_merge_as_the_page_merges_them() {
        let cases: Value = serde_json::from_str(include_str!("merge-patch.cases.json")).unwrap();
        for case in cases["cases"].as_array().unwrap() {
            let mut target = case["target"].as_object().unwrap().clone();
            merge_design_patch(&mut target, case["patch"].as_object().unwrap());
            assert_eq!(Value::Object(target), case["result"], "{}", case["name"]);
        }
    }

    /// The SHA-256 of each shared file. The page's node test (`designer-ask.test.mjs`) asserts the same
    /// values on its copies, so a change to one copy alone fails a test on its side; change both copies and both
    /// lists together.
    const SHARED_FILES: [(&str, &str, &str); 3] = [
        (
            "merge-patch.cases.json",
            include_str!("merge-patch.cases.json"),
            "149ca2032fb986ad5928babc7b84183807b0514b03d09c8450d13a200c0856ae",
        ),
        (
            "removed-controls.cases.json",
            include_str!("removed-controls.cases.json"),
            "f9b9cd84783c6bca68561a2885808a21b9f42c3488b164d7c64a20dcbb1ef7d9",
        ),
        (
            "designer-answers.json",
            include_str!("designer-answers.json"),
            "e54e9f83a763cf71130d44cf2acdf4986580331c39b636b9e28f49364b0c9976",
        ),
    ];

    #[test]
    fn the_shared_files_are_the_agreed_versions() {
        use sha2::{Digest, Sha256};
        for (name, text, sha) in SHARED_FILES {
            let digest: String = Sha256::digest(text.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            assert_eq!(
                digest, sha,
                "{name} changed: update it beside the page too, then both hash lists"
            );
        }
    }

    /// The page's tests read their own copies beside the page (the UI test mount has no `crates/`, the Rust
    /// build no `web/`); where the whole checkout is present (the broker's focused crate run) both copies must
    /// be the same bytes.
    #[test]
    fn the_page_reads_the_same_shared_cases() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let page = root.join("web/pages/agent/chat-designer");
        if !page.is_dir() {
            eprintln!("skipped: no checkout web/ beside this build");
            return;
        }
        for (name, ours) in [
            (
                "merge-patch.cases.json",
                include_str!("merge-patch.cases.json"),
            ),
            (
                "removed-controls.cases.json",
                include_str!("removed-controls.cases.json"),
            ),
            (
                "designer-answers.json",
                include_str!("designer-answers.json"),
            ),
        ] {
            let theirs = std::fs::read_to_string(page.join(name)).unwrap();
            assert_eq!(
                theirs, ours,
                "{name}: the page's copy differs from crates/modules/chat/src/{name}"
            );
        }
    }
}
