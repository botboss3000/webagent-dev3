//! Which chat controls each member level of an agent has (docs/web-chat-config.md, "Controls per
//! member level").
//!
//! Three inputs decide: the app's catalogue (`config/web/chat-controls.json`: every control, and
//! each setup's lowest level for it), the agent's `controls` document (its setup and its own
//! changes), and the arrangement (the lists of control ids in the resolved chat files, where a
//! control missing from every list is in the warehouse). A person holds a control when it is
//! placed and their level, or a level below it, is the one named. Holding a control is also the
//! permission: the server refuses the action, or leaves out the data, of a control not held.
//!
//! Everything here is pure except [`live`], which reads the catalogue through the live-file reader.
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use webagent_webapp::web_config;

/// The agent's own record: `{setup, who: {"<group>.<control>": "<lowest level>"}}`.
pub const DOCUMENT: &str = "controls";
/// The app's catalogue of controls and setups (a live file).
pub const CATALOGUE: &str = "config/web/chat-controls.json";
const CATALOGUE_LIMIT: u64 = 256 * 1024;

/// Where a control can sit: `chat` (header, message box, Chat options), `mine` and `replies` (the
/// buttons under a person's and the agent's messages and their More menus), `menu` and `swipe`
/// (a session row) and `launcher` (the website widget's launcher).
pub const GROUPS: [&str; 6] = ["chat", "mine", "replies", "menu", "swipe", "launcher"];
/// The rows the Chat options entry `details` stands for.
pub const DETAILS: [&str; 7] = [
    "sub-agents",
    "tasks",
    "issues",
    "builds",
    "artifacts",
    "actions",
    "main-notes",
];
const OPERATOR: &str = "operator";
const VISITOR: &str = "visitor";
/// The chat files whose lists place controls.
const FILES: [&str; 5] = [
    "chat-footer.json",
    "chat-header.json",
    "chat-messages.json",
    "chat-sessions.json",
    "chat-widget.json",
];

/// Who is looking or acting: their member level on the agent with every level below it, and
/// whether they administer the app. Empty rungs hold nothing but the fixed controls.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Viewer {
    pub rungs: Vec<String>,
    pub administrator: bool,
}

impl Viewer {
    /// From an access decision already read for this person and agent.
    pub fn of(access: &webagent_access::authority::LiveAccess) -> Self {
        let level = &access.capability_level;
        Self {
            // The first link of the chain is the level itself, then every level below it.
            rungs: level
                .chain
                .first()
                .map_or_else(|| vec![level.id.clone()], |(rungs, _)| rungs.clone()),
            administrator: access.principal.administrator(),
        }
    }

    /// A built-in level by name, with nothing known below it.
    pub fn level(id: &str) -> Self {
        Self {
            rungs: vec![id.to_owned()],
            administrator: false,
        }
    }

    /// The person nobody knows yet: a signed-out reader, or a website visitor before signing in.
    pub fn visitor() -> Self {
        Self::level(VISITOR)
    }

    pub fn is_visitor(&self) -> bool {
        !self.administrator && self.rungs.iter().all(|rung| rung == VISITOR)
    }

    /// Operators and app administrators have everything the agent's owner placed.
    fn operates(&self) -> bool {
        self.administrator || self.rungs.iter().any(|rung| rung == OPERATOR)
    }
}

#[derive(Debug, Deserialize)]
pub struct Setup {
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// The setup's own arrangement, in the shape of a `web` overlay; the agent's goes over it.
    #[serde(default)]
    pub arrange: Map<String, Value>,
}

#[derive(Debug, Deserialize)]
pub struct Control {
    pub title: String,
    /// Always there: no level can lose it.
    #[serde(default)]
    pub fixed: bool,
    /// The lowest level that has it, per setup.
    #[serde(default)]
    pub who: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct Catalogue {
    pub default_setup: String,
    #[serde(default)]
    pub agent_setups: BTreeMap<String, String>,
    /// Whether a website sign-in may use the session and message actions its level shows.
    #[serde(default)]
    pub website_actions: bool,
    pub setups: BTreeMap<String, Setup>,
    pub controls: BTreeMap<String, BTreeMap<String, Control>>,
}

impl Catalogue {
    /// Parses and checks the catalogue: known groups, and a named level per setup for every
    /// control that is not fixed.
    pub fn parse(bytes: &[u8]) -> anyhow::Result<Self> {
        let found: Self = serde_json::from_slice(bytes)?;
        for setup in std::iter::once(&found.default_setup).chain(found.agent_setups.values()) {
            anyhow::ensure!(found.setups.contains_key(setup), "Unknown setup {setup}");
        }
        for (group, controls) in &found.controls {
            anyhow::ensure!(
                GROUPS.contains(&group.as_str()),
                "Unknown control group {group}"
            );
            for (id, control) in controls.iter().filter(|(_, control)| !control.fixed) {
                for setup in found.setups.keys() {
                    anyhow::ensure!(
                        control.who.get(setup).is_some_and(|level| level_ok(level)),
                        "{group}.{id} names no level for the setup {setup}"
                    );
                }
            }
        }
        Ok(found)
    }

    fn control(&self, key: &str) -> Option<&Control> {
        let (group, id) = key.split_once('.')?;
        // The old id of the session button: a saved arrangement may still place it.
        let id = if id == "session-shelf" {
            "session-button"
        } else {
            id
        };
        self.controls.get(group)?.get(id)
    }

    /// The setup an agent stands on: its own, else the app's choice for that agent, else the default.
    pub fn setup<'a>(&'a self, agent: &str, overlay: &'a Value) -> &'a str {
        overlay["setup"]
            .as_str()
            .filter(|setup| self.setups.contains_key(*setup))
            .or_else(|| self.agent_setups.get(agent).map(String::as_str))
            .unwrap_or(&self.default_setup)
    }

    /// The lowest level that has `key`: the agent's own choice, else its setup's. A control the
    /// catalogue does not know is the operators' alone.
    pub fn who<'a>(&'a self, setup: &str, overlay: &'a Value, key: &str) -> &'a str {
        overlay["who"][key]
            .as_str()
            .or_else(|| self.control(key)?.who.get(setup).map(String::as_str))
            .unwrap_or(OPERATOR)
    }

    /// The setup's arrangement with the agent's own `web` overlay over it.
    pub fn layered(&self, setup: &str, web: &Value) -> Value {
        match self.setups.get(setup) {
            Some(found) if !found.arrange.is_empty() => {
                crate::agent_config::deep_merge(&Value::Object(found.arrange.clone()), web)
            }
            _ => web.clone(),
        }
    }

    /// What the editor shows beside the stored record: the setup in force and every control's
    /// lowest level.
    pub fn view(&self, agent: &str, overlay: &Value) -> Value {
        let setup = self.setup(agent, overlay);
        let mut who = Map::new();
        for (group, controls) in &self.controls {
            for (id, _) in controls.iter().filter(|(_, control)| !control.fixed) {
                let key = format!("{group}.{id}");
                let level = json!(self.who(setup, overlay, &key));
                who.insert(key, level);
            }
        }
        json!({"setup": setup, "who": who})
    }

    /// Everything `viewer` holds, given what the arrangement placed.
    pub fn held(
        &self,
        setup: &str,
        overlay: &Value,
        placed: &BTreeSet<String>,
        viewer: &Viewer,
    ) -> Held {
        let keys = placed
            .iter()
            .filter(|key| {
                self.control(key).is_some_and(|control| control.fixed)
                    || viewer.operates()
                    || viewer
                        .rungs
                        .iter()
                        .any(|rung| rung == self.who(setup, overlay, key))
            })
            .cloned()
            .collect();
        Held {
            keys,
            administrator: viewer.administrator,
            all: false,
        }
    }
}

/// A level id as the member levels page makes them.
fn level_ok(level: &str) -> bool {
    !level.is_empty()
        && level.len() <= 64
        && level
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

/// Checks a `controls` overlay: a known setup, known controls that can be hidden, and level ids.
/// Whether a level still exists is not checked: a deleted one leaves the control to operators.
pub fn validate(base: &Value, overlay: &Value) -> Result<(), String> {
    let map = overlay.as_object().ok_or("Controls must be an object")?;
    if let Some(key) = map.keys().find(|key| *key != "setup" && *key != "who") {
        return Err(format!("Unknown controls key {key}"));
    }
    match map.get("setup") {
        None | Some(Value::Null) => {}
        Some(Value::String(setup)) if base["setups"][setup].is_object() => {}
        Some(_) => return Err("Unknown setup".into()),
    }
    let who = match map.get("who") {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::Object(who)) => who,
        Some(_) => return Err("who must be an object".into()),
    };
    for (key, level) in who {
        let known = key
            .split_once('.')
            .map(|(group, id)| &base["controls"][group][id])
            .filter(|control| control.is_object())
            .ok_or_else(|| format!("Unknown control {key}"))?;
        if known["fixed"] == true {
            return Err(format!("{key} is always shown"));
        }
        if !level.as_str().is_some_and(level_ok) {
            return Err(format!("{key} needs a member level"));
        }
    }
    Ok(())
}

/// Leaves out saved levels of controls the catalogue no longer has, so that a control the app gave
/// up does not keep an agent's other levels from being saved.
pub fn drop_retired(base: &Value, overlay: &mut Map<String, Value>) {
    if let Some(who) = overlay.get_mut("who").and_then(Value::as_object_mut) {
        who.retain(|key, _| {
            key.split_once('.')
                .is_some_and(|(group, id)| base["controls"][group][id].is_object())
        });
    }
}

/// Something a person does, or a kind of data they read, that only a held control allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Attach,
    Dictation,
    Mode,
    Model,
    /// Choosing the chat's browser (Browser Control set to Both).
    Browser,
    /// The context figures and folding the conversation.
    Context,
    Undo,
    Fork,
    Tasks,
    Actions,
    MainNotes,
    SubAgents,
    Cost,
    ModelName,
    Report,
    Rename,
    Pin,
    Dismiss,
    Archive,
}

impl Action {
    pub const ALL: [Self; 19] = [
        Self::Attach,
        Self::Dictation,
        Self::Mode,
        Self::Model,
        Self::Browser,
        Self::Context,
        Self::Undo,
        Self::Fork,
        Self::Tasks,
        Self::Actions,
        Self::MainNotes,
        Self::SubAgents,
        Self::Cost,
        Self::ModelName,
        Self::Report,
        Self::Rename,
        Self::Pin,
        Self::Dismiss,
        Self::Archive,
    ];

    /// The controls that allow it; holding any one of them is enough.
    pub fn keys(self) -> &'static [&'static str] {
        match self {
            Self::Attach => &["chat.attach"],
            Self::Dictation => &["chat.mic"],
            Self::Mode => &["chat.mode"],
            Self::Model => &["chat.models"],
            Self::Browser => &["chat.browser"],
            Self::Context => &["chat.context-summary", "mine.context", "replies.context"],
            Self::Undo => &["mine.undo"],
            Self::Fork => &["replies.fork"],
            Self::Tasks => &["chat.tasks"],
            Self::Actions => &["chat.actions"],
            Self::MainNotes => &["chat.main-notes"],
            Self::SubAgents => &["chat.sub-agents"],
            Self::Cost => &["mine.cost", "replies.cost"],
            Self::ModelName => &["mine.model", "replies.model", "chat.models"],
            Self::Report => &["mine.report", "replies.report"],
            Self::Rename => &["menu.rename", "swipe.rename"],
            Self::Pin => &["menu.pin", "swipe.pin"],
            Self::Dismiss => &["menu.flag", "swipe.flag"],
            Self::Archive => &["menu.archive", "swipe.archive"],
        }
    }

    /// What it is called in a refusal.
    fn title(self) -> &'static str {
        match self {
            Self::Attach => "Attaching files",
            Self::Dictation => "Dictation",
            Self::Mode => "Changing the mode",
            Self::Model => "Choosing a model",
            Self::Browser => "Choosing the browser",
            Self::Context => "Context and compaction",
            Self::Undo => "Undo",
            Self::Fork => "Fork",
            Self::Tasks => "The task list",
            Self::Actions => "Recorded actions",
            Self::MainNotes => "Main Notes",
            Self::SubAgents => "Sub-agent chats",
            Self::Cost => "Costs",
            Self::ModelName => "The model's name",
            Self::Report => "Reporting an issue",
            Self::Rename => "Renaming a chat",
            Self::Pin => "Pinning a chat",
            Self::Dismiss => "Dismissing a chat's status",
            Self::Archive => "Archiving a chat",
        }
    }

    /// The text of a refusal.
    pub fn refusal(self) -> String {
        format!(
            "{} is switched off for your access level on this agent",
            self.title()
        )
    }
}

/// The controls one person holds on one agent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Held {
    keys: BTreeSet<String>,
    administrator: bool,
    all: bool,
}

impl Held {
    /// For work that does not come from a person's request to a chat (the loop, tests that call a
    /// handler directly), which the chat's own access check does not cover either.
    pub fn everything() -> Self {
        Self {
            all: true,
            ..Self::default()
        }
    }

    /// Of these controls only the ones in `keys`: for a page that serves no others.
    #[must_use]
    pub fn only(mut self, keys: &[&str]) -> Self {
        self.keys.retain(|key| keys.contains(&key.as_str()));
        self.administrator = false;
        self.all = false;
        self
    }

    pub fn has(&self, key: &str) -> bool {
        self.all || self.keys.contains(key)
    }

    /// Whether any of `groups` holds `id`; `details` stands for the rows it opens.
    fn shows(&self, groups: &[&str], id: &str) -> bool {
        if self.all {
            return true;
        }
        if id == "details" && groups.contains(&"chat") {
            return DETAILS
                .iter()
                .any(|row| self.keys.contains(&format!("chat.{row}")));
        }
        groups
            .iter()
            .any(|group| self.keys.contains(&format!("{group}.{id}")))
    }

    pub fn allows(&self, action: Action) -> bool {
        // App administrators read the figures and report from any chat they can open: their
        // debugging rows do not depend on the arrangement.
        let debugging = matches!(
            action,
            Action::Cost | Action::ModelName | Action::Report | Action::Context
        );
        self.all
            || (self.administrator && debugging)
            || action.keys().iter().any(|key| self.keys.contains(*key))
    }

    /// The held keys in order, as the browser gets them.
    pub fn list(&self) -> Vec<&str> {
        self.keys.iter().map(String::as_str).collect()
    }

    /// The figures a hidden control would have shown leave a public run row.
    pub fn strip_run(&self, row: &mut Value) {
        let mut clear = |action: Action, fields: &[&str]| {
            if self.allows(action) {
                return;
            }
            for field in fields {
                if row.get(*field).is_some() {
                    row[*field] = Value::Null;
                }
            }
        };
        clear(
            Action::Context,
            &["context_summary", "context_controls", "compactions"],
        );
        clear(Action::Cost, &["usage"]);
        clear(Action::ModelName, &["model"]);
        if let Some(usage) = row.get_mut("usage").filter(|_| !self.administrator) {
            webagent_usage::hide_catalog_cost(usage);
        }
    }

    /// `usage`, the figures of a whole chat, as this reader may see them.
    #[must_use]
    pub fn usage(&self, mut usage: Value) -> Value {
        if !self.allows(Action::Cost) {
            return Value::Null;
        }
        if !self.administrator {
            webagent_usage::hide_catalog_cost(&mut usage);
        }
        usage
    }
}

type Visit<'a> = dyn FnMut(&[&str], &mut Vec<Value>) + 'a;

fn cells(row: &mut Value, visit: &mut Visit<'_>) {
    for cell in ["left", "center", "right"] {
        if let Some(Value::Array(ids)) = row.get_mut(cell) {
            visit(&["chat"], ids);
        }
    }
}

/// Every list of control ids in one resolved chat file, with the groups each list belongs to.
fn lists(file: &str, document: &mut Value, visit: &mut Visit<'_>) {
    match file {
        "chat-header.json" => {
            for row in document
                .get_mut("rows")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                cells(row, visit);
            }
        }
        "chat-footer.json" => {
            for stage in ["idle", "compact", "primary"] {
                let Some(stage) = document.get_mut(stage).filter(|stage| stage.is_object()) else {
                    continue;
                };
                for (_, row) in stage
                    .get_mut("rows")
                    .and_then(Value::as_object_mut)
                    .into_iter()
                    .flatten()
                {
                    cells(row, visit);
                }
                // Side columns list ids per row; the bands above and below hold them in `controls`.
                for zone in ["left", "right", "above", "below"] {
                    for (_, row) in stage
                        .get_mut(zone)
                        .and_then(|zone| zone.get_mut("rows"))
                        .and_then(Value::as_object_mut)
                        .into_iter()
                        .flatten()
                    {
                        let ids = match row {
                            Value::Array(ids) => Some(ids),
                            other => other.get_mut("controls").and_then(Value::as_array_mut),
                        };
                        if let Some(ids) = ids {
                            visit(&["chat"], ids);
                        }
                    }
                }
            }
            if let Some(Value::Array(ids)) = document.pointer_mut("/controls/chat-options/items") {
                visit(&["chat"], ids);
            }
        }
        "chat-messages.json" => {
            for (pointer, groups) in [
                ("/gutters/user/order", &["mine"][..]),
                ("/gutters/user/more", &["mine"][..]),
                ("/gutters/agent/order", &["replies"][..]),
                ("/gutters/agent/more", &["replies"][..]),
                // The one More list both sides share while they have none of their own.
                ("/gutters/more_menu/order", &["mine", "replies"][..]),
            ] {
                if let Some(Value::Array(ids)) = document.pointer_mut(pointer) {
                    visit(groups, ids);
                }
            }
        }
        "chat-sessions.json" => {
            for group in ["menu", "swipe"] {
                if let Some(Value::Array(ids)) = document.pointer_mut(&format!("/{group}/order")) {
                    visit(&[group], ids);
                }
            }
        }
        _ => {}
    }
}

/// The launcher's corner buttons that are switched on, by type.
fn corners(document: &mut Value) -> impl Iterator<Item = &mut Map<String, Value>> {
    document
        .pointer_mut("/launcher/corner_buttons")
        .filter(|corners| corners["enabled"] != false)
        .and_then(Value::as_object_mut)
        .into_iter()
        .flat_map(|corners| corners.values_mut())
        .filter_map(Value::as_object_mut)
        .filter(|corner| corner.get("enabled") != Some(&Value::Bool(false)))
}

/// Every control the arrangement places in any layout, as `<group>.<id>`. The rest are in the
/// warehouse.
pub fn placed(base: &Value, web: &Value) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for profile in web_config::PROFILES {
        for file in FILES {
            let Ok(Some(mut resolved)) = web_config::resolve_file(base, file, profile, web) else {
                continue;
            };
            placed_in(file, &mut resolved.document, &mut found);
        }
    }
    found
}

/// The controls one resolved settings file places, as `<group>.<id>` (the rule [`placed`]
/// applies to every layout and file; the page's `placedControls` follows the same one).
fn placed_in(file: &str, document: &mut Value, found: &mut BTreeSet<String>) {
    lists(file, &mut *document, &mut |groups, ids| {
        for id in ids.iter().filter_map(Value::as_str) {
            for group in groups {
                found.insert(format!("{group}.{id}"));
                if id == "details" {
                    found.extend(DETAILS.iter().map(|row| format!("{group}.{row}")));
                }
            }
        }
    });
    if file == "chat-widget.json" {
        found.extend(
            corners(&mut *document)
                .filter_map(|corner| Some(format!("launcher.{}", corner.get("type")?.as_str()?))),
        );
    }
}

fn empty_list(document: &Value, pointer: &str) -> bool {
    document
        .pointer(pointer)
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty)
}

/// Removes what `held` does not have from one resolved chat file, and the buttons that would then
/// open nothing. `chat-shell.json` also carries the held list, for the places with no list here.
pub fn narrow(file: &str, document: &mut Value, held: &Held) {
    lists(file, document, &mut |groups, ids| {
        ids.retain(|id| id.as_str().is_some_and(|id| held.shows(groups, id)));
    });
    match file {
        "chat-footer.json" => {
            if empty_list(document, "/controls/chat-options/items") {
                lists(file, document, &mut |_, ids| {
                    ids.retain(|id| id != "chat-options");
                });
            }
            if !held.has("chat.context-summary") {
                if let Some(ring) = document.pointer_mut("/controls/chat-options/context_ring") {
                    *ring = json!(false);
                }
            }
        }
        "chat-messages.json" => {
            for (side, group) in [("user", "mine"), ("agent", "replies")] {
                let own = format!("/gutters/{side}/more");
                let list = if document.pointer(&own).is_some() {
                    own
                } else {
                    "/gutters/more_menu/order".to_owned()
                };
                // Administrators keep More: their debugging rows are always in it.
                if empty_list(document, &list) && !held.administrator {
                    lists(file, document, &mut |groups, ids| {
                        if groups == [group] {
                            ids.retain(|id| id != "more");
                        }
                    });
                }
            }
            if !held.has("chat.sub-agents") && !held.has("chat.builds") {
                if let Some(render) = document.pointer_mut("/kinds/background_update/render") {
                    *render = json!("hidden");
                }
            }
        }
        "chat-widget.json" => {
            for corner in corners(document) {
                let shown = corner
                    .get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|kind| held.shows(&["launcher"], kind));
                if !shown {
                    corner.insert("enabled".into(), json!(false));
                }
            }
        }
        "chat-shell.json" => {
            document["held"] = json!(held.list());
        }
        _ => {}
    }
}

/// The catalogue as it stands now, with the digest of its bytes; a live preview's, while its page
/// settings are answered.
pub fn live() -> anyhow::Result<(Catalogue, String)> {
    use sha2::{Digest, Sha256};
    let bytes = match webagent_webapp::live_preview::previewed_setting(CATALOGUE) {
        Some(bytes) => bytes,
        None => webagent_configuration::live::read(CATALOGUE, CATALOGUE_LIMIT, |bytes| {
            Catalogue::parse(bytes).map(|_| ())
        })?,
    };
    let digest = hex::encode(&Sha256::digest(&bytes)[..16]);
    Ok((Catalogue::parse(&bytes)?, digest))
}

/// The catalogue as JSON, the base a `controls` overlay is checked against.
pub fn live_value() -> anyhow::Result<Value> {
    webagent_configuration::live::json(CATALOGUE, CATALOGUE_LIMIT, |value| {
        Catalogue::parse(&serde_json::to_vec(value)?).map(|_| ())
    })
}

/// One agent's chat as its two records and the app's files make it.
pub struct Chat {
    pub catalogue: Catalogue,
    pub base: Value,
    /// Every app file the chat is drawn from, for tags and look tokens.
    pub digest: String,
    pub setup: String,
    /// The setup's arrangement with the agent's valid `web` overlay over it.
    pub web: Value,
    controls: Value,
    placed: Arc<BTreeSet<String>>,
    /// The agent's stored arrangement no longer fits the app's files, so what it left in the
    /// warehouse is not known.
    unread: bool,
    /// The `web` and `controls` revisions together: both only rise, so any save moves it.
    pub revision: i64,
}

const PLACED_KEPT: usize = 256;

/// `placed` for the exact inputs named by `key`, computed once while they last.
fn placed_once(key: String, make: impl FnOnce() -> BTreeSet<String>) -> Arc<BTreeSet<String>> {
    static KEPT: Mutex<Option<HashMap<String, Arc<BTreeSet<String>>>>> = Mutex::new(None);
    if let Ok(kept) = KEPT.lock() {
        if let Some(found) = kept.as_ref().and_then(|kept| kept.get(&key)) {
            return found.clone();
        }
    }
    let made = Arc::new(make());
    if let Ok(mut kept) = KEPT.lock() {
        let kept = kept.get_or_insert_with(HashMap::new);
        if kept.len() >= PLACED_KEPT {
            kept.clear();
        }
        kept.insert(key, made.clone());
    }
    made
}

/// The app's chat files and the catalogue in one digest: a change to either moves every look.
pub fn look_digest() -> anyhow::Result<String> {
    Ok(joined(&web_config::load_live()?.digest, &live()?.1))
}

fn joined(chat: &str, catalogue: &str) -> String {
    format!("{chat}{catalogue}")
}

impl Chat {
    /// `web` and `controls` are the agent's stored records; an overlay the current files no longer
    /// accept is ignored, as everywhere else.
    pub fn load(agent: &str, web: &Value, controls: &Value) -> anyhow::Result<Self> {
        let loaded = web_config::load_live()?;
        let (catalogue, catalogue_digest) = live()?;
        let own = &controls["overlay"];
        let setup = catalogue.setup(agent, own).to_owned();
        let unread = web_config::check(&loaded.base, &web["overlay"]).is_err();
        let overlay = if unread {
            json!({})
        } else {
            web["overlay"].clone()
        };
        let layered = catalogue.layered(&setup, &overlay);
        let digest = joined(&loaded.digest, &catalogue_digest);
        let web_revision = web["revision"].as_i64().unwrap_or(0);
        // The digest, the setup and the agent's own revision name the arrangement exactly.
        let key = format!("{digest}|{setup}|{agent}|{web_revision}");
        let placed = placed_once(key, || placed(&loaded.base, &layered));
        Ok(Self {
            catalogue,
            base: loaded.base,
            digest,
            setup,
            web: layered,
            controls: own.clone(),
            placed,
            unread,
            revision: web_revision + controls["revision"].as_i64().unwrap_or(0),
        })
    }

    /// What `viewer` holds here. Under an arrangement that cannot be read only operators keep more
    /// than the fixed controls.
    pub fn held(&self, viewer: &Viewer) -> Held {
        let nobody = Viewer::default();
        let viewer = if self.unread && !viewer.operates() {
            &nobody
        } else {
            viewer
        };
        self.catalogue
            .held(&self.setup, &self.controls, &self.placed, viewer)
    }

    /// One chat file for one layout as `held` sees it; `None` when the app has no such file.
    pub fn file(
        &self,
        file: &str,
        profile: &str,
        held: &Held,
    ) -> anyhow::Result<Option<web_config::Resolved>> {
        let mut resolved = web_config::resolve_file(&self.base, file, profile, &self.web)
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        if let Some(found) = &mut resolved {
            narrow(file, &mut found.document, held);
        }
        Ok(resolved)
    }

    /// The session menu and swipe buttons, in order, for a row of this agent's chat.
    pub fn row_controls(&self, profile: &str, held: &Held) -> anyhow::Result<Value> {
        let document = self
            .file("chat-sessions.json", profile, held)?
            .map_or(Value::Null, |found| found.document);
        Ok(json!({"menu": document["menu"]["order"], "swipe": document["swipe"]["order"]}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The removed-control cases the page's test reads too
    /// (`designer-ask.test.mjs`), so the two rules cannot drift apart.
    #[test]
    fn removed_controls_match_the_page_cases() {
        let cases: Value =
            serde_json::from_str(include_str!("removed-controls.cases.json")).unwrap();
        let of = |side: &Value| {
            let mut found = BTreeSet::new();
            for files in side.as_object().unwrap().values() {
                for (file, document) in files.as_object().unwrap() {
                    placed_in(file, &mut document.clone(), &mut found);
                }
            }
            found
        };
        for case in cases["cases"].as_array().unwrap() {
            let after = of(&case["after"]);
            let removed: Vec<String> = of(&case["before"]).difference(&after).cloned().collect();
            let expected: Vec<String> = serde_json::from_value(case["removed"].clone()).unwrap();
            assert_eq!(removed, expected, "{}", case["name"]);
        }
    }

    /// The shipped files with a catalogue whose levels differ.
    fn chat(web: Value, controls: Value) -> Chat {
        let mut chat = Chat::load(
            "agent",
            &json!({"overlay": web, "revision": 1}),
            &json!({"overlay": controls, "revision": 1}),
        )
        .unwrap();
        // Not the shared copy: each test names its own arrangement under one revision.
        chat.placed = Arc::new(placed(&chat.base, &chat.web));
        chat
    }
    fn member() -> Viewer {
        Viewer {
            rungs: vec!["member".into(), "visitor".into()],
            administrator: false,
        }
    }

    #[test]
    fn the_shipped_catalogue_knows_every_control_the_app_places() {
        let found = chat(json!({}), json!({}));
        // The More list both sides share names Refresh, which only the agent's messages draw.
        for key in found
            .placed
            .iter()
            .filter(|key| !key.ends_with(".details") && *key != "mine.refresh")
        {
            assert!(found.catalogue.control(key).is_some(), "{key}");
        }
        for action in Action::ALL {
            for key in action.keys().iter().filter(|key| **key != "swipe.flag") {
                assert!(found.catalogue.control(key).is_some(), "{key}");
            }
        }
        for setup in found.catalogue.setups.values() {
            web_config::check(&found.base, &Value::Object(setup.arrange.clone())).unwrap();
        }
    }

    #[test]
    fn a_level_holds_what_names_it_or_a_level_below() {
        let found = chat(
            json!({}),
            json!({"who": {"chat.mode": "member", "chat.models": "operator", "mine.undo": "level_gone"}}),
        );
        let visitor = found.held(&Viewer::visitor());
        assert!(!visitor.allows(Action::Mode) && visitor.allows(Action::Attach));
        assert!(visitor.has("chat.send"), "fixed controls stay");
        let held = found.held(&member());
        assert!(held.allows(Action::Mode) && !held.allows(Action::Model));
        // A level that no longer exists leaves the control to operators.
        assert!(!held.allows(Action::Undo));
        assert!(found.held(&Viewer::level("operator")).allows(Action::Undo));
        assert!(!found.held(&Viewer::default()).allows(Action::Attach));
        let broken = chat(json!({"nope": {}}), json!({}));
        assert!(!broken.held(&member()).allows(Action::Attach));
        assert!(broken
            .held(&Viewer::level("operator"))
            .allows(Action::Attach));
    }

    #[test]
    fn the_old_session_button_id_follows_the_buttons_rules() {
        let row = json!([{"left": ["session-shelf"], "center": [], "right": []}]);
        let found = chat(json!({"header": {"common": {"rows": row}}}), json!({}));
        for viewer in [Viewer::visitor(), member()] {
            assert!(found.held(&viewer).has("chat.session-shelf"));
        }
    }

    #[test]
    fn a_page_with_few_controls_holds_no_others() {
        let found = chat(json!({}), json!({}));
        let administrator = Viewer {
            administrator: true,
            ..Viewer::level("operator")
        };
        let held = found.held(&administrator).only(&["chat.send", "nope"]);
        assert!(held.has("chat.send"));
        // Neither a control the page left out nor one the level never held.
        assert!(!held.has("mine.copy") && !held.has("nope"));
        assert!(!held.allows(Action::Mode) && !held.allows(Action::Context));
    }

    #[test]
    fn a_control_in_the_warehouse_is_nobodys() {
        let found = chat(
            json!({"controls": {"common": {"controls": {"chat-options": {"items": ["attach"]}}},
                "widget": {"controls": {"chat-options": {"items": ["attach"]}}}}}),
            json!({}),
        );
        let held = found.held(&Viewer::level("operator"));
        assert!(held.allows(Action::Attach) && !held.allows(Action::Mode));
        // An administrator's debugging figures do not depend on the arrangement.
        let administrator = found.held(&Viewer {
            administrator: true,
            ..member()
        });
        assert!(!administrator.allows(Action::Mode) && administrator.allows(Action::Context));
    }

    #[test]
    fn files_lose_what_is_not_held_and_the_buttons_left_empty() {
        let hidden: Map<String, Value> = [
            "attach",
            "mode",
            "browser",
            "models",
            "context-summary",
            "tasks",
            "artifacts",
            "actions",
            "main-notes",
            "sub-agents",
            "builds",
            "issues",
        ]
        .iter()
        .map(|id| (format!("chat.{id}"), json!("operator")))
        .collect();
        let found = chat(json!({}), json!({"who": hidden}));
        let held = found.held(&member());
        let shell = found
            .file("chat-shell.json", "desktop", &held)
            .unwrap()
            .unwrap();
        assert!(shell.document["held"]
            .as_array()
            .unwrap()
            .contains(&json!("mine.copy")));
        let messages = found
            .file("chat-messages.json", "desktop", &held)
            .unwrap()
            .unwrap();
        assert_eq!(
            messages.document["kinds"]["background_update"]["render"],
            "hidden"
        );
        // The Chat designer link is always listed; only managers are answered by it.
        let footer = found
            .file("chat-footer.json", "desktop", &held)
            .unwrap()
            .unwrap();
        assert_eq!(
            footer.document["controls"]["chat-options"]["items"],
            json!(["chat-configurator"])
        );
        assert_eq!(
            footer.document["controls"]["chat-options"]["context_ring"],
            false
        );
    }

    #[test]
    fn figures_leave_a_run_row_with_their_controls() {
        let found = chat(
            json!({}),
            json!({"who": {"mine.cost": "operator", "replies.cost": "operator"}}),
        );
        let mut row = json!({"id": "r", "usage": {"known_cost_usd": 1}, "model": {"model": "m"}});
        found.held(&member()).strip_run(&mut row);
        assert_eq!(
            row,
            json!({"id": "r", "usage": null, "model": {"model": "m"}})
        );
    }

    /// Whoever holds the cost control reads what own models cost; an administrator reads it all.
    #[test]
    fn only_an_administrator_reads_what_catalog_models_cost() {
        let found = chat(json!({}), json!({}));
        let usage = json!({"known_cost_usd": 0.75, "own_cost_usd": 0.25, "unknown_cost_calls": 0,
            "latest": {"cost_usd": 0.5}});
        let owner = Viewer::level(OPERATOR);
        let administrator = Viewer {
            administrator: true,
            ..owner.clone()
        };
        for (viewer, known, latest) in [
            (owner, 0.25, Value::Null),
            (administrator, 0.75, json!(0.5)),
        ] {
            let held = found.held(&viewer);
            let mut row = json!({"id": "r", "usage": usage});
            held.strip_run(&mut row);
            for shown in [&row["usage"], &held.usage(usage.clone())] {
                assert_eq!(shown["known_cost_usd"], known);
                assert_eq!(shown["latest"]["cost_usd"], latest);
            }
        }
        assert!(Held::default().usage(usage).is_null());
    }

    #[test]
    fn a_record_names_known_controls_and_levels() {
        let base = live_value().unwrap();
        for good in [
            json!({}),
            json!({"setup": "simple"}),
            json!({"who": {"chat.mode": "member", "menu.pin": "level_0a"}}),
        ] {
            validate(&base, &good).unwrap();
        }
        for bad in [
            json!({"setup": "none"}),
            json!({"who": {"chat.send": "member"}}),
            json!({"who": {"chat.nope": "member"}}),
            json!({"who": {"chat.mode": "Member!"}}),
            json!({"other": 1}),
        ] {
            assert!(validate(&base, &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_control_the_app_gave_up_leaves_the_saved_levels() {
        let base = live_value().unwrap();
        let mut saved = json!({"setup": "simple", "who": {"menu.copy_agent_id": "member", "menu.pin": "member"}});
        assert!(validate(&base, &saved).is_err());
        drop_retired(&base, saved.as_object_mut().unwrap());
        assert_eq!(
            saved,
            json!({"setup": "simple", "who": {"menu.pin": "member"}})
        );
        validate(&base, &saved).unwrap();
    }
}
