//! Widget Control: the website chat widget of the agent of the current chat. The app binds
//! every request's `agent_id` to that agent, so a tool can never reach another agent's widget;
//! the settings routes check that the caller manages it and that each write names the current
//! revision.
use serde_json::{json, Map, Value};
use std::future::Future;

/// Tools this plugin serves; `plugin.json` lists the same.
pub const TOOLS: [&str; 3] = ["widget_status", "widget_settings_write", "widget_verify"];

/// Host requests this plugin makes; `plugin.json` declares exactly these.
pub const REQUESTS: [&str; 7] = [
    "widget.settings.read",
    "widget.settings.write",
    "widget.site_check",
    "agents.chat_config.read",
    "agents.chat_config.patch",
    "agents.widget_triggers.read",
    "agents.widget_triggers.write",
];

/// The placeholder the app replaces with the current chat's agent.
const CURRENT: &str = "current";
/// Most allowed sites a widget may list (the settings route refuses more).
const MAX_SITES: usize = 32;
/// The look components a widget may override (docs/chat-widget.md, "Configure"). They exist only in the
/// widget, so both their `common` and `widget` layers draw only the widget.
const LOOK_COMPONENTS: [&str; 3] = ["widget.layout", "widget.window", "widget.launcher"];
/// The whole-chat theme, which the app chat shares: a widget look reaches only its `widget` layer.
const THEME: &str = "theme";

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
    pub request_id: &'a str,
    pub now_ms: u64,
}

/// Run one tool and return its output.
///
/// # Errors
/// Every refusal of this plugin's own comes before a write and starts with `invalid_arguments:`:
/// without that the engine reports an unknown outcome and drops the reason. An error of a host
/// request passes unchanged, since a write may have begun.
pub async fn call<H: Host + Sync>(host: &H, call: Call<'_>) -> Result<Value, String> {
    let args = call
        .arguments
        .as_object()
        .ok_or("invalid_arguments: Arguments must be an object")?;
    match call.tool {
        "widget_status" => status(host).await,
        "widget_settings_write" => write(host, args).await,
        "widget_verify" => verify(host, text(args, "url")?).await,
        _ => Err("invalid_arguments: Unknown Widget Control tool".into()),
    }
}

fn agent() -> Value {
    json!({"agent_id": CURRENT})
}

fn text<'a>(args: &'a Map<String, Value>, name: &str) -> Result<&'a str, String> {
    args.get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("invalid_arguments: {name} required"))
}

fn revision(args: &Map<String, Value>) -> Result<u64, String> {
    args.get("expected_revision")
        .and_then(Value::as_u64)
        .ok_or_else(|| {
            "invalid_arguments: expected_revision required: read it with widget_status first".into()
        })
}

/// The agent's id, from the embed code the app generated for it.
fn agent_id(settings: &Value) -> String {
    settings["install"]["embed_code"]
        .as_str()
        .and_then(|code| attribute(code, "data-agent"))
        .unwrap_or_default()
}

/// Everything about the widget in one read: switch, sites, install code, plan state and the
/// revision of each record a write names.
async fn status<H: Host + Sync>(host: &H) -> Result<Value, String> {
    let settings = host
        .request("widget.settings.read", agent(), json!({}))
        .await?;
    let look = host
        .request(
            "agents.chat_config.read",
            json!({"agent_id": CURRENT, "document": "web"}),
            json!({}),
        )
        .await?;
    let levels = host
        .request(
            "agents.chat_config.read",
            json!({"agent_id": CURRENT, "document": "controls"}),
            json!({}),
        )
        .await?;
    let triggers = host
        .request("agents.widget_triggers.read", agent(), json!({}))
        .await?;
    let mut widget_look = Map::new();
    for component in LOOK_COMPONENTS {
        let layers = &look["effective"]["components"][component];
        widget_look.insert(
            component.into(),
            json!({"common": layers["common"], "widget": layers["widget"]}),
        );
    }
    widget_look.insert(
        THEME.into(),
        json!({"widget": look["effective"]["components"][THEME]["widget"]}),
    );
    Ok(json!({
        "agent_id": agent_id(&settings),
        "enabled": settings["config"]["enabled"],
        "allowed_sites": settings["config"]["allowed_origins"],
        "revision": settings["revision"],
        "embed_code": settings["install"]["embed_code"],
        "loader": settings["install"]["loader"],
        "plan": settings["widget_plan"],
        "look": {"revision": look["revision"], "widget": widget_look},
        "levels": {"revision": levels["revision"], "who": levels["overlay"]["who"]},
        // The whole list: a triggers write replaces it, so keep the rules not being changed.
        "triggers": {"revision": triggers["revision"], "rules": triggers["rules"]},
    }))
}

/// `host` lower-cased from `site` (an origin, a page address or a bare host name).
fn site_host(site: &str) -> Result<String, String> {
    let site = site.trim();
    let rest = site.strip_prefix("https://").unwrap_or(site);
    if rest.contains("://") {
        return Err("invalid_arguments: Sites must be https addresses".into());
    }
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let valid = host.len() <= 200
        && host.contains('.')
        && !host.starts_with(['.', '-'])
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'));
    if valid {
        Ok(host)
    } else {
        Err(format!("invalid_arguments: Not a website address: {site}"))
    }
}

/// The https origins of a site: its apex and its `www.` name, together.
fn site_pair(site: &str) -> Result<[String; 2], String> {
    let host = site_host(site)?;
    let apex = host.strip_prefix("www.").unwrap_or(&host).to_owned();
    Ok([format!("https://{apex}"), format!("https://www.{apex}")])
}

/// Change the switch or the allowed sites, a look or level rule, or the trigger rules.
async fn write<H: Host + Sync>(host: &H, args: &Map<String, Value>) -> Result<Value, String> {
    let action = text(args, "action")?;
    match action {
        "enable" | "disable" | "add_site" | "remove_site" | "add_preview" | "remove_preview" => {
            let settings = host
                .request("widget.settings.read", agent(), json!({}))
                .await?;
            let expected = revision(args)?;
            if settings["revision"] != expected {
                return Err(
                    "invalid_arguments: The widget settings changed: read widget_status again"
                        .into(),
                );
            }
            let mut config = settings["config"].as_object().cloned().unwrap_or_default();
            let mut sites: Vec<String> = config
                .get("allowed_origins")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|o| o.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let named: Vec<String> = match action {
                "add_site" | "remove_site" => site_pair(text(args, "site")?)?.to_vec(),
                "add_preview" | "remove_preview" => {
                    vec![format!("https://{}", site_host(text(args, "site")?)?)]
                }
                _ => Vec::new(),
            };
            match action {
                "enable" => {
                    config.insert("enabled".into(), json!(true));
                }
                "disable" => {
                    config.insert("enabled".into(), json!(false));
                }
                "add_site" | "add_preview" => {
                    for site in &named {
                        if !sites.contains(site) {
                            sites.push(site.clone());
                        }
                    }
                }
                _ => sites.retain(|site| !named.contains(site)),
            }
            if sites.len() > MAX_SITES {
                return Err(format!(
                    "invalid_arguments: A widget lists at most {MAX_SITES} sites"
                ));
            }
            config.insert("allowed_origins".into(), json!(sites));
            let body = json!({"config": config, "expected_revision": expected});
            let saved = host.request("widget.settings.write", agent(), body).await?;
            Ok(json!({
                "action": action,
                "sites": named,
                "enabled": saved["config"]["enabled"],
                "allowed_sites": saved["config"]["allowed_origins"],
                "revision": saved["revision"],
                "plan": saved["widget_plan"],
            }))
        }
        "look" | "levels" => {
            let patch = args
                .get("patch")
                .filter(|patch| patch.is_object())
                .ok_or("invalid_arguments: patch required: an object")?;
            if action == "look" {
                look_patch_valid(patch)?;
            } else if patch
                .as_object()
                .is_some_and(|p| p.keys().any(|k| k != "who"))
            {
                return Err("invalid_arguments: A levels patch changes only who".into());
            }
            let document = if action == "look" { "web" } else { "controls" };
            let body = json!({"patch": patch, "expected_revision": revision(args)?});
            let saved = host
                .request(
                    "agents.chat_config.patch",
                    json!({"agent_id": CURRENT, "document": document}),
                    body,
                )
                .await?;
            Ok(json!({"action": action, "revision": saved["revision"]}))
        }
        "triggers" => {
            let rules = args
                .get("rules")
                .filter(|r| r.is_array())
                .ok_or("invalid_arguments: rules required: a list")?;
            let expected = revision(args)?;
            let stored = host
                .request("agents.widget_triggers.read", agent(), json!({}))
                .await?;
            if stored["revision"] != expected {
                return Err(
                    "invalid_arguments: The trigger rules changed: read widget_status again".into(),
                );
            }
            removals_named(&stored["rules"], rules, args.get("remove_rules"))?;
            let body = json!({"rules": rules, "expected_revision": expected});
            let saved = host
                .request("agents.widget_triggers.write", agent(), body)
                .await?;
            Ok(json!({"action": action, "revision": saved["revision"],
                "rules": saved["rules"].as_array().map_or(0, Vec::len)}))
        }
        _ => Err("invalid_arguments: Unknown widget settings action".into()),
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

/// A triggers write replaces every rule, so a stored rule it leaves out must be named in
/// `remove_rules`, and a named one must not be in the new list.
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
            "invalid_arguments: Nothing was saved: rules leaves out stored rules {}. Add them from \
             widget_status, or name the ones to delete in remove_rules",
            dropped.join(", ")
        ))
    }
}

/// A look patch, shaped like the `web` overlay (`{<component>: {<layer>: {...}}}`), reaches only what
/// draws the widget: the `common` or `widget` layer of the widget's own components, and the `widget`
/// layer of the theme.
fn look_patch_valid(patch: &Value) -> Result<(), String> {
    let refused = || {
        Err("invalid_arguments: A look patch is {\"widget.layout\"|\"widget.window\"|\"widget.launcher\": {\"common\"|\"widget\": {...}}, \"theme\": {\"widget\": {...}}}".to_owned())
    };
    let Some(components) = patch.as_object().filter(|map| !map.is_empty()) else {
        return refused();
    };
    for (name, layers) in components {
        let allowed: &[&str] = if LOOK_COMPONENTS.contains(&name.as_str()) {
            &["common", "widget"]
        } else if name == THEME {
            &["widget"]
        } else {
            return refused();
        };
        let fits = layers
            .as_object()
            .is_some_and(|layers| layers.keys().all(|key| allowed.contains(&key.as_str())));
        if !fits {
            return refused();
        }
    }
    Ok(())
}

/// The value of `name="…"` (or single quotes) in one tag's text; `data-name` is another attribute.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find(name) {
        let start = from + found;
        let at = start + name.len();
        from = at;
        if !lower[..start].ends_with(|c: char| c.is_whitespace() || c == '"' || c == '\'') {
            continue;
        }
        let rest = tag[at..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        let quote = rest.chars().next()?;
        if quote == '"' || quote == '\'' {
            return rest[1..].split(quote).next().map(str::to_owned);
        }
        return rest
            .split(|c: char| c.is_whitespace() || c == '>')
            .next()
            .map(str::to_owned);
    }
    None
}

/// The opening tags named `tag` in `html`.
fn tags<'a>(html: &'a str, tag: &str) -> Vec<&'a str> {
    let lower = html.to_ascii_lowercase();
    let open = format!("<{tag}");
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(start) = lower[from..].find(&open) {
        let start = from + start;
        let end = lower[start..]
            .find('>')
            .map_or(html.len(), |end| start + end);
        found.push(&html[start..end]);
        from = end.max(start + 1);
    }
    found
}

/// The `https://host` origin of an address.
fn origin_of(url: &str) -> String {
    let rest = url.strip_prefix("https://").unwrap_or(url);
    format!(
        "https://{}",
        rest.split(['/', '?', '#']).next().unwrap_or("")
    )
}

/// Whether CSP source list `sources` lets `origin` in.
fn source_allows(sources: &[&str], origin: &str) -> bool {
    let host = origin.trim_start_matches("https://");
    sources.iter().any(|source| {
        let source = source.trim_end_matches('/').to_ascii_lowercase();
        source == "*"
            || source == "https:"
            || source == origin
            || source == host
            || source
                .trim_start_matches("https://")
                .strip_prefix("*.")
                .is_some_and(|parent| host.ends_with(&format!(".{parent}")))
    })
}

/// Whether a source list has `'strict-dynamic'`: for scripts, browsers then ignore its addresses.
fn strict_dynamic(sources: &[&str]) -> bool {
    sources
        .iter()
        .any(|source| source.eq_ignore_ascii_case("'strict-dynamic'"))
}

/// Whether CSP source list `sources` lets the loader script from `app` run, where its tags on
/// the page carry `nonces`.
fn script_allowed(sources: &[&str], app: &str, nonces: &[String]) -> bool {
    nonces
        .iter()
        .any(|nonce| !nonce.is_empty() && sources.contains(&format!("'nonce-{nonce}'").as_str()))
        || (!strict_dynamic(sources) && source_allows(sources, app))
}

/// A policy from a `<meta>` tag, with the characters HTML may write as entities.
fn decoded(policy: &str) -> String {
    policy
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

/// The first of `names` that a policy sets (later names are fallbacks), with its sources.
fn directive<'a>(policy: &'a str, names: &[&'static str]) -> Option<(&'static str, Vec<&'a str>)> {
    for name in names {
        for part in policy.split(';') {
            let mut words = part.split_whitespace();
            if words.next().is_some_and(|d| d.eq_ignore_ascii_case(name)) {
                return Some((name, words.collect()));
            }
        }
    }
    None
}

/// The change that lets `app` in where `found` (a directive set in a policy, with its sources)
/// blocks `need`: the whole line to use and whether it replaces that directive or is new.
/// A specific directive replaces `default-src` for its kind, so one taken from `default-src` keeps
/// its sources (or the site's own files would be blocked) and is added as a new line.
/// A nonce is new for each page view, so the line holds [`NONCE`] in its place. No line lets a
/// script in under `'strict-dynamic'`: the loader tag needs the nonce instead.
fn csp_change(need: &str, found: &str, sources: &[&str], app: &str) -> Value {
    if need == "script" && strict_dynamic(sources) {
        return json!({"directive": found, "change": "nonce", "note":
            "'strict-dynamic' makes browsers ignore addresses, so no policy line helps. The site's \
             code must put the nonce it makes for each page view on the loader tag too \
             (nonce=\"...\"), the same one this directive lists; never a fixed value."});
    }
    let (name, change) = if found == "default-src" {
        let name = match need {
            "script" => "script-src",
            "style" => "style-src",
            "connect" => "connect-src",
            _ => "frame-src",
        };
        (name, "add")
    } else {
        (found, "replace")
    };
    let is_nonce = |source: &str| source.to_ascii_lowercase().starts_with("'nonce-");
    let mut kept: Vec<&str> = sources
        .iter()
        .filter(|source| !source.eq_ignore_ascii_case("'none'"))
        .map(|source| if is_nonce(source) { NONCE } else { *source })
        .collect();
    kept.push(app);
    let mut line =
        json!({"directive": name, "change": change, "line": format!("{name} {}", kept.join(" "))});
    if kept.contains(&NONCE) {
        line["note"] = json!(format!(
            "{NONCE} stands for the nonce the site's code makes for each page view: keep that \
             code, never write a fixed value."
        ));
    }
    line
}

/// Stands in a proposed policy line for the site's own nonce, which differs on every page view.
const NONCE: &str = "'nonce-PER_PAGE_NONCE'";

/// What the widget needs from a site's Content-Security-Policy: (need, directives tried in order).
const CSP_NEEDS: [(&str, &[&str]); 4] = [
    ("script", &["script-src-elem", "script-src", "default-src"]),
    ("style", &["style-src-elem", "style-src", "default-src"]),
    ("connect", &["connect-src", "default-src"]),
    ("frame", &["frame-src", "child-src", "default-src"]),
];

/// Read a live or preview page and check what the widget needs there.
async fn verify<H: Host + Sync>(host: &H, url: &str) -> Result<Value, String> {
    let settings = host
        .request("widget.settings.read", agent(), json!({}))
        .await?;
    let id = agent_id(&settings);
    let loader = settings["install"]["loader"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    let app = origin_of(&loader);
    let page = host
        .request("widget.site_check", json!({}), json!({"url": url}))
        .await?;
    let mut checks = Vec::new();
    let mut check = |name: &str, ok: bool, detail: String| {
        checks.push(json!({"check": name, "ok": ok, "detail": detail}));
    };
    let status = page["status"].as_u64().unwrap_or(0);
    check(
        "page",
        status == 200,
        match page["location"].as_str() {
            Some(location) if (300..400).contains(&status) => {
                format!("{status}: the page moves to {location}; verify that address instead")
            }
            _ => format!("status {status}"),
        },
    );
    let html = page["html"].as_str().unwrap_or("");
    let scripts: Vec<&str> = tags(html, "script")
        .into_iter()
        .filter(|tag| attribute(tag, "src").is_some_and(|src| src.contains("/web/embed/loader.js")))
        .collect();
    let tag_agent = scripts.iter().find_map(|tag| attribute(tag, "data-agent"));
    check(
        "loader_tag",
        !scripts.is_empty(),
        if !scripts.is_empty() {
            "loader script tag found".into()
        } else if page["truncated"] == true {
            format!(
                "no <script src=\"{loader}\"> in the first 512 KiB, the only part read: on a larger \
                 page the tag may be further down; check the page source before adding it again"
            )
        } else {
            format!("no <script src=\"{loader}\"> on the page")
        },
    );
    check(
        "agent_id",
        tag_agent.as_deref() == Some(id.as_str()),
        format!(
            "tag names {}; this agent is {id}",
            tag_agent.as_deref().unwrap_or("no agent")
        ),
    );
    let site = origin_of(url);
    let listed = settings["config"]["allowed_origins"]
        .as_array()
        .is_some_and(|sites| sites.iter().any(|s| s.as_str() == Some(site.as_str())));
    check(
        "allowed_site",
        listed && settings["config"]["enabled"] == true,
        format!(
            "{site} {}; widget {}",
            if listed {
                "is allowed"
            } else {
                "is not in the allowed sites"
            },
            if settings["config"]["enabled"] == true {
                "on"
            } else {
                "off"
            }
        ),
    );
    let plan = &settings["widget_plan"];
    check(
        "plan",
        plan["serves"] == true,
        if plan["serves"] == true {
            "the owner's plan serves the widget".into()
        } else {
            format!(
                "visitors see the chat as paused: the plan is {} {}",
                plan["plan"].as_str().unwrap_or("unknown"),
                plan["state"].as_str().unwrap_or("")
            )
            .trim_end()
            .to_owned()
        },
    );
    let mut policies: Vec<String> = page["content_security_policy"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|p| p.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    for meta in tags(html, "meta") {
        if attribute(meta, "http-equiv")
            .is_some_and(|v| v.eq_ignore_ascii_case("content-security-policy"))
        {
            policies.extend(attribute(meta, "content").map(|policy| decoded(&policy)));
        }
    }
    let nonces: Vec<String> = scripts
        .iter()
        .filter_map(|tag| attribute(tag, "nonce"))
        .collect();
    let mut blocked = Vec::new();
    let mut changes = Vec::new();
    for (need, names) in CSP_NEEDS {
        // Every policy must allow it: the browser applies each one.
        for (index, policy) in policies.iter().enumerate() {
            if let Some((found, sources)) = directive(policy, names) {
                let allowed = if need == "script" {
                    script_allowed(&sources, &app, &nonces)
                } else {
                    source_allows(&sources, &app)
                };
                if !allowed {
                    if !blocked.contains(&need) {
                        blocked.push(need);
                    }
                    let mut change = csp_change(need, found, &sources, &app);
                    change["policy"] = json!(index);
                    changes.push(change);
                }
            }
        }
    }
    check(
        "content_security_policy",
        blocked.is_empty(),
        if policies.is_empty() {
            "the page sets no Content-Security-Policy".into()
        } else if blocked.is_empty() {
            format!("the policy allows {app}")
        } else {
            format!("the policy blocks {app} for {}", blocked.join(", "))
        },
    );
    let ok = checks.iter().all(|c| c["ok"] == true);
    Ok(json!({
        "url": url,
        "ok": ok,
        "checks": checks,
        // Propose these to the user; change the site's policy only after their yes. Each names
        // the policy (index into `policies`), the directive and whether its line replaces that
        // directive, is added, or (`nonce`) the loader tag must carry the page's nonce instead.
        "policies": policies,
        "csp_changes": changes,
        "embed_code": settings["install"]["embed_code"],
    }))
}

/// Drive a future that never waits on anything but the host's synchronous answers.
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

    /// A write whose answer never came: its outcome is unknown.
    const LOST: &str = "connection lost";

    struct Fake {
        seen: Mutex<Vec<(String, Value, Value)>>,
        html: String,
        csp: Vec<String>,
        /// The owner's trial has ended, and the page answer was cut at the size limit.
        paused: bool,
        rules: Value,
        /// The connection breaks during a write.
        lost: bool,
    }

    impl Fake {
        fn new(html: &str, csp: &[&str]) -> Self {
            Self {
                seen: Mutex::new(Vec::new()),
                html: html.into(),
                csp: csp.iter().map(|c| (*c).to_owned()).collect(),
                paused: false,
                rules: json!([]),
                lost: false,
            }
        }
        fn settings(&self) -> Value {
            let plan = if self.paused {
                json!({"plan": "trial", "state": "ended", "serves": false})
            } else {
                json!({"plan": "included", "serves": true})
            };
            json!({"revision": 4, "config": {"enabled": true, "allowed_origins": ["https://site.example"]},
                "install": {"loader": "https://app.example/web/embed/loader.js",
                    "embed_code": "<script src=\"https://app.example/web/embed/loader.js\" data-agent=\"a1\" async></script>"},
                "widget_plan": plan})
        }
    }

    impl Host for Fake {
        fn request(
            &self,
            name: &str,
            params: Value,
            body: Value,
        ) -> impl Future<Output = Result<Value, String>> + Send {
            self.seen
                .lock()
                .unwrap()
                .push((name.into(), params, body.clone()));
            let answer = match name {
                "widget.settings.write"
                | "agents.chat_config.patch"
                | "agents.widget_triggers.write"
                    if self.lost =>
                {
                    Err(LOST.into())
                }
                "widget.settings.read" => Ok(self.settings()),
                "widget.settings.write" => {
                    Ok(json!({"revision": 5, "config": body["config"], "widget_plan": {}}))
                }
                "widget.site_check" => Ok(json!({"status": 200, "html": self.html,
                    "content_security_policy": self.csp, "truncated": self.paused})),
                "agents.widget_triggers.write" => {
                    Ok(json!({"revision": 2, "rules": body["rules"]}))
                }
                _ => Ok(json!({"revision": 1, "rules": self.rules})),
            };
            std::future::ready(answer)
        }
    }

    fn run(host: &Fake, tool: &str, arguments: Value) -> Result<Value, String> {
        let answer = block_on(call(
            host,
            Call {
                tool,
                arguments: &arguments,
                request_id: "r",
                now_ms: 0,
            },
        ));
        if let Err(error) = &answer {
            let own = error.starts_with("invalid_arguments: ");
            assert_eq!(own, error != LOST, "{error}");
        }
        answer
    }

    #[test]
    fn requests_always_name_the_current_agent() {
        let host = Fake::new("", &[]);
        run(&host, "widget_status", json!({})).unwrap();
        run(
            &host,
            "widget_settings_write",
            json!({"action": "add_site", "site": "shop.example", "expected_revision": 4}),
        )
        .unwrap();
        for (name, params, _) in host.seen.lock().unwrap().iter() {
            if name != "widget.site_check" {
                assert_eq!(params["agent_id"], CURRENT, "{name}");
            }
        }
    }

    #[test]
    fn a_site_is_added_with_its_www_name_and_removed_together() {
        let host = Fake::new("", &[]);
        let added = run(&host, "widget_settings_write",
            json!({"action": "add_site", "site": "https://www.Shop.example/page", "expected_revision": 4})).unwrap();
        assert_eq!(
            added["allowed_sites"],
            json!([
                "https://site.example",
                "https://shop.example",
                "https://www.shop.example"
            ])
        );
        let removed = run(
            &host,
            "widget_settings_write",
            json!({"action": "remove_site", "site": "site.example", "expected_revision": 4}),
        )
        .unwrap();
        assert_eq!(removed["allowed_sites"], json!([]));
        let preview = run(
            &host,
            "widget_settings_write",
            json!({"action": "add_preview", "site": "abc.site.pages.dev", "expected_revision": 4}),
        )
        .unwrap();
        assert_eq!(preview["sites"], json!(["https://abc.site.pages.dev"]));
    }

    #[test]
    fn writes_need_the_current_revision_and_https_sites() {
        let host = Fake::new("", &[]);
        assert!(run(
            &host,
            "widget_settings_write",
            json!({"action": "enable", "expected_revision": 3})
        )
        .is_err());
        assert!(run(&host, "widget_settings_write", json!({"action": "enable"})).is_err());
        assert!(run(
            &host,
            "widget_settings_write",
            json!({"action": "add_site", "site": "http://x.example", "expected_revision": 4})
        )
        .is_err());
    }

    /// `run` checks the start of every refusal; here each kind is refused once.
    #[test]
    fn a_refusal_says_why_and_a_lost_write_stays_unknown() {
        let mut host = Fake::new("", &[]);
        for arguments in [
            json!([]),
            json!({}),
            json!({"action": "other"}),
            json!({"action": "add_site", "expected_revision": 4}),
            json!({"action": "add_site", "site": "no address", "expected_revision": 4}),
            json!({"action": "look", "expected_revision": 1}),
            json!({"action": "look", "patch": {"header": {}}, "expected_revision": 1}),
            json!({"action": "look", "patch": {"theme": {"widget": {}}}}),
            json!({"action": "levels", "patch": {"what": {}}, "expected_revision": 1}),
            json!({"action": "triggers", "expected_revision": 1}),
            json!({"action": "triggers", "rules": []}),
        ] {
            assert!(
                run(&host, "widget_settings_write", arguments.clone()).is_err(),
                "{arguments}"
            );
        }
        assert!(run(&host, "other", json!({})).is_err());
        let written = |host: &Fake| {
            let seen = host.seen.lock().unwrap();
            seen.iter()
                .any(|(name, _, _)| name.ends_with(".write") || name.ends_with(".patch"))
        };
        assert!(!written(&host));
        host.lost = true;
        for arguments in [
            json!({"action": "enable", "expected_revision": 4}),
            json!({"action": "levels", "patch": {"who": {}}, "expected_revision": 1}),
            json!({"action": "triggers", "rules": [], "expected_revision": 1}),
        ] {
            let answer = run(&host, "widget_settings_write", arguments);
            assert_eq!(answer.unwrap_err(), LOST);
        }
        assert!(written(&host));
    }

    #[test]
    fn look_patches_reach_only_the_widget_layer() {
        assert!(look_patch_valid(
            &json!({"widget.window": {"widget": {"window": {"width": 400}}}})
        )
        .is_ok());
        assert!(look_patch_valid(
            &json!({"widget.launcher": {"common": {"launcher": {"label": "Ask"}}}})
        )
        .is_ok());
        assert!(look_patch_valid(&json!({"theme": {"widget": {}}})).is_ok());
        assert!(look_patch_valid(&json!({"theme": {"common": {}}})).is_err());
        assert!(look_patch_valid(&json!({"header": {"widget": {}}})).is_err());
        assert!(look_patch_valid(&json!({"widget.window": {"desktop": {}}})).is_err());
        assert!(
            look_patch_valid(&json!({"components": {"widget.window": {"widget": {}}}})).is_err()
        );
        assert!(look_patch_valid(&json!({"styles": {}})).is_err());
        assert!(look_patch_valid(&json!({})).is_err());
    }

    #[test]
    fn verify_finds_the_tag_and_a_blocking_policy() {
        let html = "<html><head><script src='https://app.example/web/embed/loader.js' data-agent=\"a1\" async></script></head></html>";
        let good = run(
            &Fake::new(html, &[]),
            "widget_verify",
            json!({"url": "https://site.example/"}),
        )
        .unwrap();
        assert_eq!(good["ok"], true, "{good}");
        let csp = "default-src 'self'; script-src 'self' https://*.example; frame-src 'self'";
        let blocked = run(
            &Fake::new(html, &[csp]),
            "widget_verify",
            json!({"url": "https://site.example/"}),
        )
        .unwrap();
        assert_eq!(blocked["ok"], false);
        assert_eq!(
            blocked["csp_changes"],
            json!([
                {"directive": "style-src", "change": "add", "policy": 0,
                    "line": "style-src 'self' https://app.example"},
                {"directive": "connect-src", "change": "add", "policy": 0,
                    "line": "connect-src 'self' https://app.example"},
                {"directive": "frame-src", "change": "replace", "policy": 0,
                    "line": "frame-src 'self' https://app.example"}
            ])
        );
        let other = run(
            &Fake::new("<p>none</p>", &[]),
            "widget_verify",
            json!({"url": "https://other.example/"}),
        )
        .unwrap();
        assert_eq!(other["checks"][1]["ok"], false);
        assert_eq!(other["checks"][3]["ok"], false);
    }

    fn lines(policy: &str) -> Value {
        let html =
            "<script src='https://app.example/web/embed/loader.js' data-agent='a1'></script>";
        let answer = run(
            &Fake::new(html, &[policy]),
            "widget_verify",
            json!({"url": "https://site.example/"}),
        )
        .unwrap();
        json!(answer["csp_changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| format!(
                "{} {}",
                c["change"].as_str().unwrap(),
                c["line"].as_str().unwrap()
            ))
            .collect::<Vec<_>>())
    }

    #[test]
    fn csp_lines_keep_the_sites_own_sources() {
        assert_eq!(
            lines("default-src 'self'"),
            json!([
                "add script-src 'self' https://app.example",
                "add style-src 'self' https://app.example",
                "add connect-src 'self' https://app.example",
                "add frame-src 'self' https://app.example"
            ])
        );
        assert_eq!(
            lines("frame-src 'none'"),
            json!(["replace frame-src https://app.example"])
        );
        assert_eq!(
            lines("script-src-elem 'self'; script-src 'self' https://app.example"),
            json!(["replace script-src-elem 'self' https://app.example"])
        );
    }

    /// The script changes and whether the whole policy check passed, for a loader tag with `extra`.
    fn strict(policy: &str, extra: &str) -> (bool, Value) {
        let html = format!(
            "<script src='https://app.example/web/embed/loader.js' data-agent='a1' {extra}></script>"
        );
        let answer = run(
            &Fake::new(&html, &[policy]),
            "widget_verify",
            json!({"url": "https://site.example/"}),
        )
        .unwrap();
        let passed = answer["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["check"] == "content_security_policy" && c["ok"] == true);
        (passed, answer["csp_changes"].clone())
    }

    #[test]
    fn a_strict_policy_needs_the_pages_nonce_on_the_loader_tag() {
        let policy = "script-src 'nonce-Ab1' 'strict-dynamic' https: https://app.example";
        for extra in ["", "nonce='ab1'", "nonce=''", "data-nonce='Ab1'"] {
            let (passed, changes) = strict(policy, extra);
            assert!(!passed, "{extra}");
            assert_eq!(changes[0]["change"], "nonce", "{extra}");
            assert!(changes[0]["line"].is_null(), "{extra}");
            assert!(!changes.to_string().contains("Ab1"), "{extra}");
        }
        assert_eq!(strict(policy, "nonce='Ab1'"), (true, json!([])));
        // The same under default-src, which scripts fall back to.
        let (_, changes) = strict("default-src 'nonce-Ab1' 'strict-dynamic'", "");
        assert_eq!(changes[0]["directive"], "default-src");
        assert_eq!(changes[0]["change"], "nonce");
        // Without 'strict-dynamic' an address still works, and so does the nonce.
        assert!(strict("script-src 'nonce-Ab1' https://app.example", "").0);
        assert!(strict("script-src 'nonce-Ab1'", "nonce=\"Ab1\"").0);
    }

    #[test]
    fn a_proposed_line_never_holds_a_real_nonce() {
        let (passed, changes) = strict("script-src 'self' 'nonce-Ab1'", "");
        assert!(!passed);
        assert_eq!(
            changes[0]["line"],
            "script-src 'self' 'nonce-PER_PAGE_NONCE' https://app.example"
        );
        assert!(changes[0]["note"].is_string());
    }

    #[test]
    fn a_meta_policy_written_with_entities_keeps_its_sources() {
        let html = "<meta http-equiv=\"Content-Security-Policy\" content=\"frame-src &#x27;self&#x27; &#39;none&#39;\">";
        let answer = run(
            &Fake::new(html, &[]),
            "widget_verify",
            json!({"url": "https://site.example/"}),
        )
        .unwrap();
        assert_eq!(
            answer["csp_changes"][0]["line"],
            "frame-src 'self' https://app.example"
        );
    }

    #[test]
    fn a_triggers_write_names_every_rule_it_removes() {
        let mut host = Fake::new("", &[]);
        host.rules = json!([{"id": "cart"}, {"id": "exit"}]);
        let save = |rules: Value, remove: Value, revision: u64| {
            host.seen.lock().unwrap().clear();
            let answer = run(
                &host,
                "widget_settings_write",
                json!({"action": "triggers", "rules": rules, "remove_rules": remove,
                    "expected_revision": revision}),
            );
            let wrote = host
                .seen
                .lock()
                .unwrap()
                .iter()
                .any(|(name, _, _)| name == "agents.widget_triggers.write");
            assert_eq!(wrote, answer.is_ok());
            answer
        };
        let refused = save(json!([{"id": "cart"}]), json!([]), 1).unwrap_err();
        assert!(
            refused.contains("exit") && !refused.contains("cart"),
            "{refused}"
        );
        // A renamed rule is a new one: the old id still has to be named.
        assert!(save(json!([{"id": "cart"}, {"id": "leave"}]), json!([]), 1).is_err());
        assert!(save(json!([{"id": "cart"}, {"id": "exit"}]), json!(["exit"]), 1).is_err());
        assert!(save(json!([{"id": "cart"}]), json!(["exit"]), 9).is_err());
        assert_eq!(
            save(json!([{"id": "cart"}]), json!(["exit"]), 1).unwrap()["rules"],
            1
        );
        let more = json!([{"id": "cart"}, {"id": "exit"}, {"id": "new"}]);
        assert_eq!(save(more, json!([]), 1).unwrap()["rules"], 3);
    }

    #[test]
    fn verify_names_a_paused_plan_and_a_page_read_in_part() {
        let mut host = Fake::new("<p>big</p>", &[]);
        host.paused = true;
        let answer = block_on(call(
            &host,
            Call {
                tool: "widget_verify",
                arguments: &json!({"url": "https://site.example/"}),
                request_id: "r",
                now_ms: 0,
            },
        ))
        .unwrap();
        assert_eq!(answer["ok"], false);
        let check = |name: &str| {
            answer["checks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["check"] == name)
                .cloned()
                .unwrap()
        };
        assert_eq!(check("plan")["ok"], false);
        assert!(check("plan")["detail"]
            .as_str()
            .unwrap()
            .contains("trial ended"));
        assert!(check("loader_tag")["detail"]
            .as_str()
            .unwrap()
            .contains("512 KiB"));
    }
}
