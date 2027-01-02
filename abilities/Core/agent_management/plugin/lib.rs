//! Agent Management as an ability plugin. It reaches the app only through the host
//! requests its `plugin.json` declares, made as the chatting user; the app checks each
//! request against that declaration and against the caller's own permissions. The same
//! code runs as a standalone process in dev builds (`main.rs`) and linked into stable
//! builds (root feature `stable-abilities`).
use serde_json::{json, Map, Value};
use std::future::Future;

/// Tools this plugin runs. The ability's session and sub agent tools are served by Chat and
/// Orchestration in the app.
pub const TOOLS: [&str; 14] = [
    "list_agent_templates",
    "list_my_agents",
    "get_agent",
    "list_agent_tools",
    "create_agent",
    "update_agent",
    "set_agent_tool",
    "edit_agent_prompt",
    "set_agent_ability",
    "manage_agent_skills",
    "manage_agent_chat_config",
    "manage_widget_triggers",
    "manage_session",
    "watch_sessions",
];

/// Host requests this plugin makes; `plugin.json` declares exactly these.
pub const REQUESTS: [&str; 26] = [
    "agents.list",
    "agents.identity.read",
    "agents.abilities.read",
    "agents.create",
    "agents.identity.update",
    "agents.tool_mode.set",
    "agents.ability_visibility.set",
    "agents.slot.write",
    "agents.chat_config.read",
    "agents.chat_config.patch",
    "agents.chat_config.reset",
    "agents.chat_images.list",
    "agents.chat_images.add",
    "agents.chat_images.remove",
    "agents.widget_triggers.read",
    "agents.widget_triggers.write",
    "skills.list",
    "skills.read",
    "skills.save",
    "skills.remove",
    "sessions.read",
    "sessions.update",
    "sessions.archive",
    "sessions.unarchive",
    "sessions.watch",
    "ability.settings",
];

const ARGUMENTS: [&str; 19] = [
    "agent_id",
    "ability_id",
    "tool",
    "slot",
    "session_id",
    "action",
    "request",
    "name",
    "description",
    "instructions",
    "expected_revision",
    "document",
    "patch",
    "prompt",
    "expires_ms",
    "path",
    "svg",
    "attachment_id",
    "image",
];

const MAX_PROMPT: usize = 16_000;
/// Largest read result returned whole; bigger ones come back as a summary.
const RESULT_BUDGET: usize = 7_000;
const LONG_TEXT: usize = 200;
const LONG_LIST: usize = 20;
const MAX_PATH: usize = 512;
const MAX_WATCH_MS: u64 = 30 * 86_400 * 1000;

/// The app, as one plugin call sees it.
pub trait Host {
    /// Make the declared request `name`. `params` fill its route; `body` is its JSON body.
    fn request(
        &self,
        name: &str,
        params: Value,
        body: Value,
    ) -> impl Future<Output = Result<Value, String>> + Send;
}

/// One tool call and the facts the host supplies with it.
pub struct Call<'a> {
    pub tool: &'a str,
    pub arguments: &'a Value,
    /// Stable for this call and its retries; used as the client request id.
    pub request_id: &'a str,
    pub now_ms: u64,
}

/// Run one tool and return its output.
pub async fn call<H: Host + Sync>(host: &H, call: Call<'_>) -> Result<Value, String> {
    let args = Arguments::parse(call.arguments)?;
    let mut body = args.object("request")?;
    let tool = call.tool;
    match tool {
        "list_agent_templates" => Ok(json!({"templates":[{"id":"blank","name":"Blank agent",
            "description":"Caller-owned agent with platform defaults; no new access grants."}]})),
        "list_my_agents" => {
            let find = args.text("find").unwrap_or_default();
            host.request("agents.list", json!({}), json!({ "find": find }))
                .await
        }
        "get_agent" => {
            let params = json!({"agent_id": args.agent()?});
            let result = host
                .request("agents.identity.read", params, json!({}))
                .await?;
            bounded(result, args.path()?)
        }
        "list_agent_tools" => {
            let params = json!({"agent_id": args.agent()?});
            let result = host
                .request("agents.abilities.read", params, json!({}))
                .await?;
            bounded(result, args.path()?)
        }
        "create_agent" => {
            body.insert("client_request_id".into(), json!(call.request_id));
            host.request("agents.create", json!({}), Value::Object(body))
                .await
        }
        "update_agent" => {
            let params = json!({"agent_id": args.agent()?});
            host.request("agents.identity.update", params, Value::Object(body))
                .await
        }
        "set_agent_tool" => {
            let params = json!({"agent_id": args.agent()?,
                "ability_id": args.id("ability_id")?, "tool": args.id("tool")?});
            host.request("agents.tool_mode.set", params, Value::Object(body))
                .await
        }
        "set_agent_ability" => {
            let params = json!({"agent_id": args.agent()?, "ability_id": args.id("ability_id")?});
            host.request("agents.ability_visibility.set", params, Value::Object(body))
                .await
        }
        "edit_agent_prompt" => {
            let params = json!({"agent_id": args.agent()?, "slot": args.id("slot")?});
            host.request("agents.slot.write", params, Value::Object(body))
                .await
        }
        "manage_agent_skills" => skills(host, &args).await,
        "manage_agent_chat_config" => {
            let path = args.path()?;
            let result = chat_config(host, &args).await?;
            // A change is saved by now: a path that fits nothing must not read as a refusal.
            let path = path.filter(|path| {
                args.text("action") == Some("read") || result.pointer(path).is_some()
            });
            bounded(result, path)
        }
        "manage_widget_triggers" => {
            let params = json!({"agent_id": args.agent()?});
            match args.text("action") {
                Some("read") => {
                    host.request("agents.widget_triggers.read", params, json!({}))
                        .await
                }
                Some("save") => {
                    if !body.get("expected_revision").is_some_and(Value::is_u64) {
                        return Err(
                            "invalid_arguments: Trigger rules revision required: read first".into(),
                        );
                    }
                    let named = body.remove("remove_rules");
                    let stored = host
                        .request("agents.widget_triggers.read", params.clone(), json!({}))
                        .await?;
                    if stored["revision"] != body["expected_revision"] {
                        return Err("invalid_arguments: Nothing was saved: the trigger rules \
                            changed, read again"
                            .into());
                    }
                    let rules = body.get("rules").unwrap_or(&Value::Null);
                    removals_named(&stored["rules"], rules, named.as_ref())?;
                    host.request("agents.widget_triggers.write", params, Value::Object(body))
                        .await
                }
                _ => Err("Unknown widget triggers action".into()),
            }
        }
        "watch_sessions" => watch(host, &args, call.now_ms).await,
        "manage_session" => {
            let params = json!({"session_id": args.session("session_id")?});
            body.insert("client_request_id".into(), json!(call.request_id));
            let request = match args.text("action") {
                Some("update") => "sessions.update",
                Some("archive") => "sessions.archive",
                Some("unarchive") => "sessions.unarchive",
                _ => return Err("Unknown session action".into()),
            };
            host.request(request, params, Value::Object(body)).await
        }
        _ => Err("Unknown Agent Management tool".into()),
    }
}

async fn skills<H: Host + Sync>(host: &H, args: &Arguments<'_>) -> Result<Value, String> {
    let agent = args.agent()?;
    match args.text("action") {
        Some("list") => {
            host.request("skills.list", json!({"agent_id": agent}), json!({}))
                .await
        }
        Some("read") => {
            let params = json!({"agent_id": agent, "name": args.id("name")?});
            host.request("skills.read", params, json!({})).await
        }
        Some(action @ ("save" | "remove")) => {
            let params = json!({"agent_id": agent, "name": args.id("name")?});
            let revision = args
                .integer("expected_revision")
                .ok_or("Skill revision required")?;
            let body = json!({"description": args.text("description"),
                "instructions": args.text("instructions"), "expected_revision": revision});
            let request = if action == "save" {
                "skills.save"
            } else {
                "skills.remove"
            };
            host.request(request, params, body).await
        }
        _ => Err("Unknown skill action".into()),
    }
}

async fn chat_config<H: Host + Sync>(host: &H, args: &Arguments<'_>) -> Result<Value, String> {
    let document = match args.text("document") {
        Some(document @ ("chat" | "web" | "welcome")) => document,
        _ => return Err("Unknown chat configuration document".into()),
    };
    let agent = args.agent()?;
    if let Some(action @ ("images" | "add_image" | "remove_image")) = args.text("action") {
        if document != "web" {
            return Err("Images belong to the web document".into());
        }
        return chat_images(host, args, agent, action).await;
    }
    let params = json!({"agent_id": agent, "document": document});
    let revision = || {
        args.integer("expected_revision")
            .ok_or("Chat configuration revision required")
    };
    match args.text("action") {
        Some("read") => {
            host.request("agents.chat_config.read", params, json!({}))
                .await
        }
        Some("patch") => {
            let patch = args
                .value("patch")
                .ok_or("Chat configuration patch required")?;
            let body = json!({"patch": patch, "expected_revision": revision()?});
            host.request("agents.chat_config.patch", params, body).await
        }
        Some("reset") => {
            let body = json!({"expected_revision": revision()?});
            host.request("agents.chat_config.reset", params, body).await
        }
        _ => Err("Unknown chat configuration action".into()),
    }
}

/// List, add or remove the images an agent's chat look may use. `image` is the id or the `src`
/// link a listing gave.
async fn chat_images<H: Host + Sync>(
    host: &H,
    args: &Arguments<'_>,
    agent: &str,
    action: &str,
) -> Result<Value, String> {
    let params = json!({"agent_id": agent});
    match action {
        "images" => {
            host.request("agents.chat_images.list", params, json!({}))
                .await
        }
        "add_image" => {
            let body = match (args.text("svg"), args.text("attachment_id")) {
                (Some(svg), None) => json!({"svg": svg}),
                (None, Some(id)) => json!({"attachment_id": id}),
                _ => return Err("add_image needs svg or attachment_id, one of them".into()),
            };
            host.request("agents.chat_images.add", params, body).await
        }
        _ => {
            let image = args.text("image").ok_or("remove_image needs image")?;
            let file = image.rsplit('/').next().unwrap_or(image);
            let id = file.split('.').next().unwrap_or(file);
            let params = json!({"agent_id": agent, "image": id});
            host.request("agents.chat_images.remove", params, json!({}))
                .await
        }
    }
}

/// The ids of a list of trigger rules.
fn rule_ids(rules: &Value) -> Vec<&str> {
    rules
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|rule| rule["id"].as_str())
        .collect()
}

/// A save replaces every rule, so a stored rule it leaves out must be named in `remove_rules`,
/// and a named one must not be in the new list. Like every refusal before a write it starts with
/// `invalid_arguments:`; without that the engine reports an unknown outcome and drops the reason.
fn removals_named(stored: &Value, rules: &Value, named: Option<&Value>) -> Result<(), String> {
    let kept = rule_ids(rules);
    let named: Vec<&str> = named
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if let Some(both) = named.iter().find(|id| kept.contains(*id)) {
        return Err(format!(
            "invalid_arguments: Nothing was saved: rule {both} is in both rules and remove_rules"
        ));
    }
    let dropped: Vec<&str> = rule_ids(stored)
        .into_iter()
        .filter(|id| !kept.contains(id) && !named.contains(id))
        .collect();
    if dropped.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "invalid_arguments: Nothing was saved: rules leaves out stored rules {}. Add them as \
             read returned them, or name the ones to delete in request.remove_rules",
            dropped.join(", ")
        ))
    }
}

/// Watch another of the caller's sessions: the host re-authorizes the call and its
/// Automation dependency before subscribing this session to it.
async fn watch<H: Host + Sync>(
    host: &H,
    args: &Arguments<'_>,
    now_ms: u64,
) -> Result<Value, String> {
    let settings = host
        .request("ability.settings", json!({}), json!({}))
        .await?;
    if settings["allow_session_watch"] == false {
        return Err("Session watching is disabled".into());
    }
    let target = args.session("session_id")?;
    host.request("sessions.read", json!({"session_id": target}), json!({}))
        .await?;
    let prompt = args
        .text("prompt")
        .filter(|prompt| !prompt.trim().is_empty() && prompt.len() <= MAX_PROMPT)
        .ok_or("Bounded watch prompt required")?;
    let expires = args
        .integer("expires_ms")
        .and_then(|value| u64::try_from(value).ok())
        .filter(|value| *value > now_ms && *value <= now_ms.saturating_add(MAX_WATCH_MS))
        .ok_or("Watch expiry must be within 30 days")?;
    let body = json!({"prompt": prompt, "expires_ms": expires});
    host.request("sessions.watch", json!({"session_id": target}), body)
        .await
}

/// Keep a large read result small: `path` (a JSON pointer such as `/abilities/2`) picks one
/// part, and a result still over the budget comes back as a summary whose shortened text,
/// lists and objects each name the path that fetches them whole.
fn bounded(value: Value, path: Option<&str>) -> Result<Value, String> {
    let base = path.unwrap_or("");
    let value = match path {
        Some(pointer) => value.pointer(pointer).cloned().ok_or_else(|| {
            format!("invalid_arguments: No result part at path {pointer}; call without path to see the summary")
        })?,
        None => value,
    };
    let full_bytes = value.to_string().len();
    if full_bytes <= RESULT_BUDGET {
        return Ok(value);
    }
    let summary = (1..=4)
        .rev()
        .map(|depth| shorten(&value, base, depth))
        .find(|summary| summary.to_string().len() <= RESULT_BUDGET)
        .unwrap_or_else(|| shorten(&value, base, 0));
    Ok(json!({
        "summary": summary,
        "full_bytes": full_bytes,
        "detail": "Result over the size budget: long text, lists and nested objects are shortened, each marker naming its path. Call again with the same arguments plus path set to one of those paths to read that part whole.",
    }))
}

/// Shorten one value for a summary; `depth` is how many object or list levels stay open.
fn shorten(value: &Value, pointer: &str, depth: usize) -> Value {
    match value {
        Value::String(text) if text.len() > LONG_TEXT => {
            let mut cut = 120;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            json!(format!(
                "{}… [{} bytes; path {pointer}]",
                &text[..cut],
                text.len()
            ))
        }
        Value::Array(items) if depth == 0 => {
            json!(format!("[list of {} items; path {pointer}]", items.len()))
        }
        Value::Object(map) if depth == 0 => {
            let keys: Vec<&str> = map.keys().take(8).map(String::as_str).collect();
            json!(format!(
                "[object with {} keys ({}); path {pointer}]",
                map.len(),
                keys.join(", ")
            ))
        }
        Value::Array(items) => {
            let mut shown: Vec<Value> = items
                .iter()
                .take(LONG_LIST)
                .enumerate()
                .map(|(index, item)| shorten(item, &format!("{pointer}/{index}"), depth - 1))
                .collect();
            if items.len() > LONG_LIST {
                shown.push(json!(format!(
                    "[{} more items; path {pointer}/{LONG_LIST} and on]",
                    items.len() - LONG_LIST
                )));
            }
            Value::Array(shown)
        }
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| {
                    let escaped = key.replace('~', "~0").replace('/', "~1");
                    (
                        key.clone(),
                        shorten(item, &format!("{pointer}/{escaped}"), depth - 1),
                    )
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

#[cfg(test)]
mod bounded_tests {
    use super::*;

    #[test]
    fn large_results_become_summaries_with_paths_that_fetch_each_part() {
        let tools: Vec<Value> = (0..60)
            .map(|i| json!({"name": format!("tool{i}"), "guidance": "g".repeat(900)}))
            .collect();
        let full = json!({"revision": 3, "abilities": [{"id": "a", "tools": tools}]});
        assert!(full.to_string().len() > 50_000);
        let small = json!({"revision": 1});
        assert_eq!(bounded(small.clone(), None).unwrap(), small);

        let summary = bounded(full.clone(), None).unwrap();
        assert!(summary.to_string().len() <= RESULT_BUDGET + 1_000);
        assert_eq!(summary["summary"]["revision"], 3);
        assert!(summary.to_string().contains("path /abilities/0/tools"));

        let part = bounded(full.clone(), Some("/abilities/0/tools/5")).unwrap();
        assert_eq!(part, full["abilities"][0]["tools"][5]);
        assert!(bounded(full, Some("/missing")).is_err());
    }
}

/// A tool's arguments; unknown names are refused like the schemas do.
struct Arguments<'a>(&'a Map<String, Value>);

impl<'a> Arguments<'a> {
    fn parse(value: &'a Value) -> Result<Self, String> {
        let object = value.as_object().ok_or("Arguments must be an object")?;
        if let Some(unknown) = object.keys().find(|key| !ARGUMENTS.contains(&key.as_str())) {
            return Err(format!("Unknown argument: {unknown}"));
        }
        Ok(Self(object))
    }

    fn value(&self, name: &str) -> Option<&'a Value> {
        self.0.get(name).filter(|value| !value.is_null())
    }

    fn text(&self, name: &str) -> Option<&'a str> {
        self.value(name).and_then(Value::as_str)
    }

    /// The optional `path`: a JSON pointer into the result.
    fn path(&self) -> Result<Option<&'a str>, String> {
        match self.text("path") {
            None => Ok(None),
            Some(path) if path.starts_with('/') && path.len() <= MAX_PATH => Ok(Some(path)),
            Some(_) => {
                Err("invalid_arguments: path must be a JSON pointer starting with / (at most 512 bytes)".into())
            }
        }
    }

    fn integer(&self, name: &str) -> Option<i64> {
        self.value(name).and_then(Value::as_i64)
    }

    /// The `request` body: an object, empty when omitted.
    fn object(&self, name: &str) -> Result<Map<String, Value>, String> {
        match self.value(name) {
            None => Ok(Map::new()),
            Some(Value::Object(object)) => Ok(object.clone()),
            Some(_) => Err("Request must be an object".into()),
        }
    }

    /// An identifier that stays inside one route segment.
    fn id(&self, name: &str) -> Result<&'a str, String> {
        let value = self.text(name).ok_or("Required identifier missing")?;
        if valid_id(value) {
            Ok(value)
        } else {
            Err("Invalid identifier".into())
        }
    }

    /// The agent as it was named: the app finds it by id, short name or exact display name.
    fn agent(&self) -> Result<&'a str, String> {
        self.text("agent_id")
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "agent_id missing".into())
    }

    fn session(&self, name: &str) -> Result<&'a str, String> {
        let value = self.id(name)?;
        if valid_uuid(value) {
            Ok(value)
        } else {
            Err("Invalid session identifier".into())
        }
    }
}

/// 1–128 ASCII letters, digits, `_` or `-`.
pub fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// A hyphenated UUID.
pub fn valid_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

/// Run a future to completion on this thread. Plugin host requests answer synchronously
/// in the standalone process, so a waker that does nothing is enough.
pub fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        std::thread::yield_now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Records requests and answers each from a fixed table.
    struct Fake {
        seen: Mutex<Vec<(String, Value, Value)>>,
        settings: Value,
        triggers: Value,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                seen: Mutex::new(Vec::new()),
                settings: json!({}),
                triggers: json!({"revision": 1, "rules": []}),
            }
        }
        fn seen(&self) -> Vec<(String, Value, Value)> {
            self.seen
                .lock()
                .map(|seen| seen.clone())
                .unwrap_or_default()
        }
    }

    impl Host for Fake {
        fn request(
            &self,
            name: &str,
            params: Value,
            body: Value,
        ) -> impl Future<Output = Result<Value, String>> + Send {
            if let Ok(mut seen) = self.seen.lock() {
                seen.push((name.to_owned(), params, body));
            }
            let reply = if name == "ability.settings" {
                self.settings.clone()
            } else if name == "agents.widget_triggers.read" {
                self.triggers.clone()
            } else {
                json!({"ok": name})
            };
            std::future::ready(Ok(reply))
        }
    }

    fn run(host: &Fake, tool: &str, arguments: Value) -> Result<Value, String> {
        let call = Call {
            tool,
            arguments: &arguments,
            request_id: "req-1",
            now_ms: 1_000,
        };
        crate::block_on(super::call(host, call))
    }

    const SESSION: &str = "0b7c1d2e-3f40-4a5b-8c6d-7e8f90a1b2c3";

    #[test]
    fn tools_make_only_declared_requests_with_fixed_names() {
        let host = Fake::new();
        run(&host, "get_agent", json!({"agent_id":"agent-a"})).unwrap();
        run(
            &host,
            "set_agent_tool",
            json!({"agent_id":"a","ability_id":"b","tool":"c","request":{"mode":"off"}}),
        )
        .unwrap();
        run(&host, "create_agent", json!({"request":{"name":"New"}})).unwrap();
        run(
            &host,
            "manage_session",
            json!({"session_id":SESSION,"action":"archive","request":{"expected_revision":3}}),
        )
        .unwrap();
        // Widget triggers: saving needs the revision read first.
        assert!(run(
            &host,
            "manage_widget_triggers",
            json!({"agent_id":"a","action":"save","request":{"rules":[]}})
        )
        .is_err());
        run(
            &host,
            "manage_widget_triggers",
            json!({"agent_id":"a","action":"read"}),
        )
        .unwrap();
        run(
            &host,
            "manage_widget_triggers",
            json!({"agent_id":"a","action":"save","request":{"expected_revision":1,"rules":[]}}),
        )
        .unwrap();
        let seen = host.seen();
        assert!(seen
            .iter()
            .all(|(name, _, _)| REQUESTS.contains(&name.as_str())));
        assert_eq!(
            seen[0],
            (
                "agents.identity.read".into(),
                json!({"agent_id":"agent-a"}),
                json!({})
            )
        );
        assert_eq!(
            seen[1].1,
            json!({"agent_id":"a","ability_id":"b","tool":"c"})
        );
        assert_eq!(seen[2].2, json!({"name":"New","client_request_id":"req-1"}));
        assert_eq!(seen[3].0, "sessions.archive");
        assert_eq!(
            seen[3].2,
            json!({"expected_revision":3,"client_request_id":"req-1"})
        );
    }

    #[test]
    fn a_triggers_save_names_every_rule_it_removes() {
        let mut host = Fake::new();
        host.triggers = json!({"revision": 1, "rules": [{"id": "cart"}, {"id": "exit"}]});
        // The answer, and the body of the write when there was one.
        let save = |request: Value| {
            let before = host.seen().len();
            let answer = run(
                &host,
                "manage_widget_triggers",
                json!({"agent_id": "a", "action": "save", "request": request}),
            );
            let written = host
                .seen()
                .into_iter()
                .skip(before)
                .find(|(name, _, _)| name == "agents.widget_triggers.write")
                .map(|(_, _, body)| body);
            assert_eq!(written.is_some(), answer.is_ok());
            if let Err(refusal) = &answer {
                assert!(refusal.starts_with("invalid_arguments: "), "{refusal}");
            }
            answer.map(|_| written.unwrap_or_default())
        };
        let one = json!([{"id": "cart"}]);
        let both = json!([{"id": "cart"}, {"id": "exit"}]);
        let refused = save(json!({"expected_revision": 1, "rules": one})).unwrap_err();
        assert!(
            refused.contains("exit") && !refused.contains("cart"),
            "{refused}"
        );
        // A renamed rule is a new one: the old id still has to be named.
        let renamed = json!([{"id": "cart"}, {"id": "leave"}]);
        assert!(save(json!({"expected_revision": 1, "rules": renamed})).is_err());
        assert!(save(json!({"expected_revision": 1})).is_err());
        assert!(save(json!({"rules": both})).is_err());
        assert!(
            save(json!({"expected_revision": 1, "rules": both, "remove_rules": ["exit"]})).is_err()
        );
        assert!(
            save(json!({"expected_revision": 9, "rules": one, "remove_rules": ["exit"]})).is_err()
        );
        assert_eq!(
            save(json!({"expected_revision": 1, "rules": one, "remove_rules": ["exit"]})).unwrap(),
            json!({"expected_revision": 1, "rules": one})
        );
        let more = json!([{"id": "cart"}, {"id": "exit"}, {"id": "new"}]);
        assert!(save(json!({"expected_revision": 1, "rules": more})).is_ok());
    }

    /// #692, #799: the engine shows a refusal that starts with `invalid_arguments: ` as it is;
    /// without it the caller reads an internal error.
    #[test]
    fn a_wrong_path_is_refused_by_name() {
        let host = Fake::new();
        for tool in ["get_agent", "list_agent_tools", "manage_agent_chat_config"] {
            for path in ["Web/browser_control", "/none"] {
                let arguments =
                    json!({"agent_id":"a","document":"web","action":"read","path":path});
                let refused = run(&host, tool, arguments).unwrap_err();
                assert!(
                    refused.starts_with("invalid_arguments: "),
                    "{tool}: {refused}"
                );
            }
        }
        // A saved change answers with its result, whatever the path.
        let saved = json!({"agent_id":"a","document":"web","action":"reset",
            "expected_revision":1,"path":"/none"});
        assert!(run(&host, "manage_agent_chat_config", saved).is_ok());
    }

    #[test]
    fn identifiers_cannot_escape_a_route_segment() {
        let host = Fake::new();
        for value in ["../accounts", "x?admin=1", "x/y", "x%2fy", ""] {
            let args = json!({"agent_id": "a", "ability_id": value, "request": {}});
            assert!(run(&host, "set_agent_ability", args).is_err(), "{value}");
        }
        // The app turns an agent's name into its id before it builds the route.
        assert!(run(&host, "get_agent", json!({"agent_id": " "})).is_err());
        assert!(run(
            &host,
            "manage_session",
            json!({"session_id":"agent-a","action":"update"})
        )
        .is_err());
        assert!(run(&host, "get_agent", json!({"agent_id":"a","url":"/admin"})).is_err());
        assert!(host.seen().is_empty());
    }

    #[test]
    fn session_watch_checks_the_setting_bounds_and_target_first() {
        let host = Fake::new();
        let watch =
            |expires: u64| json!({"session_id":SESSION,"prompt":"Tell me","expires_ms":expires});
        run(&host, "watch_sessions", watch(2_000)).unwrap();
        let names: Vec<String> = host.seen().into_iter().map(|(name, _, _)| name).collect();
        assert_eq!(
            names,
            ["ability.settings", "sessions.read", "sessions.watch"]
        );
        assert!(run(&host, "watch_sessions", watch(1_000 + MAX_WATCH_MS + 1)).is_err());
        let off = Fake {
            settings: json!({"allow_session_watch": false}),
            ..Fake::new()
        };
        assert_eq!(
            run(&off, "watch_sessions", watch(2_000)),
            Err("Session watching is disabled".into())
        );
        assert_eq!(off.seen().len(), 1);
    }

    #[test]
    fn skills_and_chat_config_need_revisions_for_writes() {
        let host = Fake::new();
        assert!(run(
            &host,
            "manage_agent_skills",
            json!({"agent_id":"a","action":"save","name":"s"})
        )
        .is_err());
        run(&host, "manage_agent_skills", json!({"agent_id":"a","action":"save","name":"s","instructions":"Do","expected_revision":0})).unwrap();
        assert!(run(
            &host,
            "manage_agent_chat_config",
            json!({"agent_id":"a","document":"chat","action":"reset"})
        )
        .is_err());
        assert!(run(
            &host,
            "manage_agent_chat_config",
            json!({"agent_id":"a","document":"other","action":"read"})
        )
        .is_err());
        assert!(run(
            &host,
            "manage_agent_chat_config",
            json!({"agent_id":"a","document":"session_dropdown","action":"read"})
        )
        .is_err());
        run(&host, "manage_agent_chat_config", json!({"agent_id":"a","document":"chat","action":"patch","patch":{"x":1},"expected_revision":4})).unwrap();
        run(&host, "manage_agent_chat_config", json!({"agent_id":"a","document":"web","action":"patch","patch":{"composer":{"common":{}}},"expected_revision":0})).unwrap();
        let seen = host.seen();
        assert_eq!(
            seen[0],
            (
                "skills.save".into(),
                json!({"agent_id":"a","name":"s"}),
                json!({"description":null,"instructions":"Do","expected_revision":0})
            )
        );
        assert_eq!(seen[1].2, json!({"patch":{"x":1},"expected_revision":4}));
        assert_eq!(seen[2].1, json!({"agent_id":"a","document":"web"}));
    }

    #[test]
    fn chat_images_are_listed_added_and_removed_by_id_or_link() {
        let host = Fake::new();
        let call = |extra: Value| {
            let mut arguments = json!({"agent_id":"a","document":"web"});
            for (key, value) in extra.as_object().unwrap() {
                arguments[key] = value.clone();
            }
            run(&host, "manage_agent_chat_config", arguments)
        };
        call(json!({"action":"images"})).unwrap();
        call(json!({"action":"add_image","svg":"<svg/>"})).unwrap();
        call(json!({"action":"add_image","attachment_id":"file-1"})).unwrap();
        call(json!({"action":"remove_image","image":"/chat-images/a/0af1.svg"})).unwrap();
        for refused in [
            json!({"action":"add_image"}),
            json!({"action":"add_image","svg":"<svg/>","attachment_id":"file-1"}),
            json!({"action":"remove_image"}),
            json!({"action":"images","document":"chat"}),
        ] {
            assert!(call(refused.clone()).is_err(), "{refused}");
        }
        let agent = json!({"agent_id":"a"});
        assert_eq!(
            host.seen(),
            [
                ("agents.chat_images.list".into(), agent.clone(), json!({})),
                (
                    "agents.chat_images.add".into(),
                    agent.clone(),
                    json!({"svg":"<svg/>"})
                ),
                (
                    "agents.chat_images.add".into(),
                    agent,
                    json!({"attachment_id":"file-1"})
                ),
                (
                    "agents.chat_images.remove".into(),
                    json!({"agent_id":"a","image":"0af1"}),
                    json!({})
                ),
            ]
        );
    }

    /// This ability's folder, or its copy under `V3_ABILITIES_ROOT` when that is set.
    fn ability_folder() -> std::path::PathBuf {
        std::env::var_os("V3_ABILITIES_ROOT").map_or_else(
            || std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")),
            |root| std::path::PathBuf::from(root).join("Core/agent_management"),
        )
    }

    /// The `parameters.properties` names of `tool`'s tool.json in [`ability_folder`].
    fn declared(tool: &str) -> std::collections::BTreeSet<String> {
        let path = ability_folder()
            .join("tools")
            .join(tool)
            .join(format!("{tool}.tool.json"));
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let json: Value = serde_json::from_str(&text).expect("tool.json parses");
        json["parameters"]["properties"]
            .as_object()
            .map(|properties| properties.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// One allowlist serves every tool, so each tool must accept all it declares and
    /// every allowed name must be declared by some tool; the engine's schema check
    /// refuses names a tool does not declare before the plugin runs.
    #[test]
    fn tools_accept_their_declared_arguments() {
        // A packaged plugin build carries only the plugin's source, not the ability's tools/
        // folder; the check runs wherever the tool definitions sit next to the plugin.
        if !ability_folder().join("tools").is_dir() {
            use std::io::Write as _;
            // Straight to stderr: the test harness hides a passing test's `eprintln!`.
            let _ = writeln!(std::io::stderr(), "skipped: tools_accept_their_declared_arguments: the tool definitions are not next to this build");
            return;
        }
        let mut union = std::collections::BTreeSet::new();
        for tool in TOOLS {
            let declared = declared(tool);
            let refused: Vec<&String> = declared
                .iter()
                .filter(|name| !ARGUMENTS.contains(&name.as_str()))
                .collect();
            assert!(
                refused.is_empty(),
                "{tool}: declared but refused: {refused:?}"
            );
            union.extend(declared);
        }
        let undeclared: Vec<&&str> = ARGUMENTS
            .iter()
            .filter(|name| !union.contains(**name))
            .collect();
        assert!(
            undeclared.is_empty(),
            "accepted but declared by no tool: {undeclared:?}"
        );
    }
}
